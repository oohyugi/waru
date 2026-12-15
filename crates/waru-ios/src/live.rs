use crate::{IosInspector, udid};
use std::{
    io::{ErrorKind, Read},
    os::fd::AsRawFd,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use waru_core::{
    live::{LiveFrame, LiveHandle, LiveState},
    *,
};
impl IosInspector {
    pub fn start_live(&self, serial: &str) -> Result<LiveHandle> {
        let geometry = self.geometry(
            serial,
            &Cancellation::default(),
            Instant::now() + Duration::from_secs(20),
        )?;
        let socket = self.companion_socket(serial)?;
        let mut child = Command::new(&self.idb)
            .args([
                "video-stream",
                "--format",
                "mjpeg",
                "--fps",
                "30",
                "--scale-factor",
                "0.5",
                "--udid",
                udid(serial)?,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                InspectError::new("stream", format!("Cannot start idb video stream: {e}"))
            })?;
        let mut pipe = child.stdout.take().unwrap();
        let fd = pipe.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(InspectError::new("stream", "Cannot configure video pipe"));
        }
        let child = Arc::new(Mutex::new(child));
        let stop_child = child.clone();
        let state = Arc::new(Mutex::new(LiveState::default()));
        let cancel = Cancellation::default();
        let (sender, receiver) = tokio::sync::mpsc::channel(128);
        let handle = LiveHandle::new(state.clone(), cancel.clone(), move |input| {
            sender.try_send(input).map_err(|_| {
                InspectError::new("input_queue", "iOS input queue unavailable or full")
            })
        })
        .with_stop_action(move || {
            let mut child = stop_child.lock().unwrap();
            let _ = child.kill();
            let _ = child.wait();
        });
        crate::hid::spawn(
            self.clone(),
            serial.into(),
            geometry,
            socket,
            receiver,
            state.clone(),
            cancel.clone(),
        );
        thread::spawn(move || {
            let started = Instant::now();
            let mut last_frame = Instant::now();
            let mut bytes = Vec::new();
            let mut buffer = [0u8; 65536];
            let mut sequence = 0u32;
            let result: Result<()> = (|| {
                while !cancel.is_cancelled() {
                    let mut received = false;
                    for _ in 0..256 {
                        match pipe.read(&mut buffer) {
                            Ok(0) => {
                                return Err(InspectError::new("stream", "idb video stream ended"));
                            }
                            Ok(n) => {
                                bytes.extend_from_slice(&buffer[..n]);
                                received = true;
                            }
                            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                            Err(e) => return Err(InspectError::new("stream", e.to_string())),
                        }
                    }
                    let mut newest = None;
                    while let Some(jpeg) = take_jpeg(&mut bytes)? {
                        newest = Some(jpeg);
                    }
                    if let Some(jpeg) = newest {
                        let mut rgba =
                            image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
                                .map_err(|e| InspectError::new("stream", e.to_string()))?
                                .into_rgba8();
                        let (width, height) = rgba.dimensions();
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
                            bgra: rgba.into_raw(),
                        });
                        let mut s = state.lock().unwrap();
                        s.frame = Some(frame);
                        s.frames_received += 1;
                    }
                    if last_frame.elapsed() > Duration::from_secs(30) {
                        return Err(InspectError::new(
                            "stream",
                            "No iOS video frame received for 30 seconds",
                        ));
                    }
                    if let Some(status) = child
                        .lock()
                        .unwrap()
                        .try_wait()
                        .map_err(|e| InspectError::new("stream", e.to_string()))?
                    {
                        return Err(InspectError::new(
                            "stream",
                            format!("idb video stream exited: {status}"),
                        ));
                    }
                    if !received {
                        thread::sleep(Duration::from_millis(1));
                    }
                }
                Ok(())
            })();
            {
                let mut child = child.lock().unwrap();
                let _ = child.kill();
                let _ = child.wait();
            }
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
fn take_jpeg(bytes: &mut Vec<u8>) -> Result<Option<Vec<u8>>> {
    if bytes.len() > 32 * 1024 * 1024 {
        return Err(InspectError::new(
            "stream",
            "iOS video frame exceeds size limit",
        ));
    }
    let Some(start) = bytes.windows(2).position(|b| b == [0xff, 0xd8]) else {
        if bytes.len() > 1 {
            bytes.drain(..bytes.len() - 1);
        }
        return Ok(None);
    };
    if start > 0 {
        bytes.drain(..start);
    }
    let Some(end) = bytes.windows(2).position(|b| b == [0xff, 0xd9]) else {
        return Ok(None);
    };
    Ok(Some(bytes.drain(..end + 2).collect()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_and_consecutive_frames() {
        let mut b = vec![0, 0xff];
        assert!(take_jpeg(&mut b).unwrap().is_none());
        b.extend([0xd8, 4, 0xff, 0xd9, 0xff, 0xd8, 5]);
        assert_eq!(
            take_jpeg(&mut b).unwrap().unwrap(),
            vec![255, 216, 4, 255, 217]
        );
        assert!(take_jpeg(&mut b).unwrap().is_none());
        b.extend([255, 217]);
        assert_eq!(
            take_jpeg(&mut b).unwrap().unwrap(),
            vec![255, 216, 5, 255, 217]
        );
    }
}
