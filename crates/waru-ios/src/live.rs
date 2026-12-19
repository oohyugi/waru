use crate::{IosInspector, companion, proto};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tonic::{client::Grpc, codegen::http::uri::PathAndQuery};
use waru_core::{
    live::{LiveFrame, LiveHandle, LiveState},
    *,
};
const FRAME_SCALE: f64 = 0.5;
impl IosInspector {
    pub fn start_live(&self, serial: &str) -> Result<LiveHandle> {
        let geometry = self.geometry(
            serial,
            &Cancellation::default(),
            Instant::now() + Duration::from_secs(20),
        )?;
        let channel = self.channel(serial)?;
        let width = (geometry.width as f64 * FRAME_SCALE).round() as u32;
        let height = (geometry.height as f64 * FRAME_SCALE).round() as u32;
        let row_bytes = width as usize * 4;
        if row_bytes == 0 || height == 0 || row_bytes * height as usize > 32 * 1024 * 1024 {
            return Err(InspectError::new("stream", "Invalid iOS video frame size"));
        }
        let state = Arc::new(Mutex::new(LiveState::default()));
        let cancel = Cancellation::default();
        let (sender, receiver) = tokio::sync::mpsc::channel(128);
        let handle = LiveHandle::new(state.clone(), cancel.clone(), move |input| {
            sender.try_send(input).map_err(|_| {
                InspectError::new("input_queue", "iOS input queue unavailable or full")
            })
        });
        crate::hid::spawn(
            channel.clone(),
            geometry,
            receiver,
            state.clone(),
            cancel.clone(),
        );
        companion::runtime().spawn(async move {
            let started = Instant::now();
            let mut sequence = 0u32;
            let (control, requests) = tokio::sync::mpsc::channel::<proto::VideoStreamRequest>(4);
            let result: Result<()> = async {
                control
                    .send(proto::VideoStreamRequest {
                        control: Some(proto::video_stream_request::Control::Start(
                            proto::VideoStart {
                                file_path: String::new(),
                                fps: 30,
                                format: proto::VIDEO_RBGA,
                                compression_quality: 0.2,
                                scale_factor: FRAME_SCALE,
                            },
                        )),
                    })
                    .await
                    .map_err(|e| InspectError::new("stream", e.to_string()))?;
                let mut client = Grpc::new(channel);
                client
                    .ready()
                    .await
                    .map_err(|e| InspectError::new("stream", e.to_string()))?;
                let mut stream = client
                    .streaming(
                        tonic::Request::new(tokio_stream::wrappers::ReceiverStream::new(requests)),
                        PathAndQuery::from_static("/idb.CompanionService/video_stream"),
                        tonic_prost::ProstCodec::<
                            proto::VideoStreamRequest,
                            proto::VideoStreamResponse,
                        >::default(),
                    )
                    .await
                    .map_err(|s| companion::status_error("stream", s))?
                    .into_inner();
                let mut bytes = Vec::new();
                // The companion sends the pixel buffer as is, so each row may end in padding.
                // The row length is learnt from the first payload; until then rows are taken
                // as packed.
                let mut stride = None;
                let mut check = tokio::time::interval(Duration::from_millis(20));
                let mut last_frame = Instant::now();
                loop {
                    tokio::select! {
                        _ = check.tick() => {
                            if cancel.is_cancelled() {
                                return Ok(());
                            }
                            if last_frame.elapsed() > Duration::from_secs(30) {
                                return Err(InspectError::new(
                                    "stream",
                                    "No iOS video frame received for 30 seconds",
                                ));
                            }
                        }
                        message = stream.message() => {
                            let Some(message) = message.map_err(|s| companion::status_error("stream", s))? else {
                                return Err(InspectError::new("stream", "iOS video stream ended"));
                            };
                            let Some(proto::video_stream_response::Output::Payload(proto::Payload {
                                source: Some(proto::payload::Source::Data(data)),
                            })) = message.output else {
                                continue;
                            };
                            let stride =
                                *stride.get_or_insert_with(|| row_stride(data.len(), row_bytes, height));
                            bytes.extend_from_slice(&data);
                            let Some(padded) = take_newest_frame(&mut bytes, stride * height as usize)
                            else {
                                continue;
                            };
                            let mut rgba = unpad_rows(&padded, row_bytes, stride);
                            for p in rgba.as_chunks_mut::<4>().0 {
                                p.swap(0, 2);
                            }
                            sequence = sequence.wrapping_add(1);
                            last_frame = Instant::now();
                            let frame = Arc::new(LiveFrame {
                                width,
                                height,
                                native_width: geometry.width,
                                native_height: geometry.height,
                                rotation: if ((width as f32 / height as f32)
                                    - (geometry.width as f32 / geometry.height as f32))
                                    .abs()
                                    < 0.02
                                {
                                    0
                                } else {
                                    1
                                },
                                sequence,
                                timestamp_us: started.elapsed().as_micros() as u64,
                                received_at: Instant::now(),
                                bgra: rgba,
                            });
                            let mut s = state.lock().unwrap();
                            s.frame = Some(frame);
                            s.frames_received += 1;
                        }
                    }
                }
            }
            .await;
            let _ = control
                .send(proto::VideoStreamRequest {
                    control: Some(proto::video_stream_request::Control::Stop(proto::VideoStop {})),
                })
                .await;
            drop(control);
            if let Err(e) = result {
                if !cancel.is_cancelled() {
                    state.lock().unwrap().error = Some(e.to_string());
                }
                cancel.cancel();
            }
        });
        Ok(handle)
    }
}
/// Bytes per row of a frame whose first payload was `first_payload` bytes long: the payload
/// holds whole frames of `height` rows, each at least `row_bytes` long. Anything else is
/// taken as packed rows.
fn row_stride(first_payload: usize, row_bytes: usize, height: u32) -> usize {
    let height = height as usize;
    (1..=4)
        .filter(|frames| first_payload.is_multiple_of(frames * height))
        .map(|frames| first_payload / (frames * height))
        .find(|stride| (row_bytes..row_bytes + 256).contains(stride))
        .unwrap_or(row_bytes)
}
/// Drops the padding at the end of each `stride`-long row.
fn unpad_rows(frame: &[u8], row_bytes: usize, stride: usize) -> Vec<u8> {
    if stride == row_bytes {
        return frame.to_vec();
    }
    frame
        .chunks_exact(stride)
        .flat_map(|row| &row[..row_bytes])
        .copied()
        .collect()
}
fn take_newest_frame(bytes: &mut Vec<u8>, frame_size: usize) -> Option<Vec<u8>> {
    let complete_frames = bytes.len() / frame_size;
    if complete_frames == 0 {
        return None;
    }
    let newest_start = (complete_frames - 1) * frame_size;
    let newest = bytes[newest_start..newest_start + frame_size].to_vec();
    bytes.drain(..complete_frames * frame_size);
    Some(newest)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_and_consecutive_raw_frames() {
        let mut b = vec![1, 2, 3];
        assert!(take_newest_frame(&mut b, 4).is_none());
        b.extend([4, 5, 6, 7, 8, 9]);
        assert_eq!(take_newest_frame(&mut b, 4).unwrap(), [5, 6, 7, 8]);
        assert_eq!(b, [9]);
        b.extend([10, 11, 12]);
        assert_eq!(take_newest_frame(&mut b, 4).unwrap(), [9, 10, 11, 12]);
        assert!(b.is_empty());
    }
    #[test]
    fn padded_rows_are_learnt_and_dropped() {
        // A 660-pixel row is 2640 bytes; the companion pads it to 2688.
        assert_eq!(row_stride(2688 * 1434, 2640, 1434), 2688);
        assert_eq!(row_stride(2 * 2688 * 1434, 2640, 1434), 2688);
        assert_eq!(row_stride(2640 * 1434, 2640, 1434), 2640);
        // A partial payload says nothing about the rows.
        assert_eq!(row_stride(1000, 2640, 1434), 2640);
        let frame = [1, 2, 3, 4, 0, 0, 5, 6, 7, 8, 0, 0];
        assert_eq!(unpad_rows(&frame, 4, 6), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(unpad_rows(&frame[..8], 4, 4), frame[..8]);
    }
}
