//! Live input: one long-lived CompanionService/hid stream. DOWN updates carry drag positions.
use crate::{Geometry, companion, proto};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc;
use tonic::{client::Grpc, codegen::http::uri::PathAndQuery, transport::Channel};
use waru_core::{
    live::{Input, LiveState},
    *,
};
fn error(e: impl std::fmt::Display) -> InspectError {
    InspectError::new("ios_hid", e.to_string())
}
fn touch(x: i32, y: i32, down: bool, scale: f32) -> proto::HidEvent {
    proto::touch(x as f64 / scale as f64, y as f64 / scale as f64, down)
}
pub(crate) fn spawn(
    channel: Channel,
    geometry: Geometry,
    mut input: mpsc::Receiver<Input>,
    state: Arc<Mutex<LiveState>>,
    cancel: Cancellation,
) {
    companion::runtime().spawn(async move {
        let result: Result<()> = async {
            let mut client = Grpc::new(channel);
            client.ready().await.map_err(error)?;
            let (sender, receiver) = mpsc::channel::<proto::HidEvent>(256);
            let rpc = client.client_streaming(
                tonic::Request::new(tokio_stream::wrappers::ReceiverStream::new(receiver)),
                PathAndQuery::from_static("/idb.CompanionService/hid"),
                tonic_prost::ProstCodec::<proto::HidEvent, proto::HidResponse>::default(),
            );
            tokio::pin!(rpc);
            let mut held = None;
            let mut check = tokio::time::interval(Duration::from_millis(10));
            loop {
                tokio::select! {
                    response = &mut rpc => {
                        response.map_err(error)?;
                        return Err(error("iOS input stream ended"));
                    }
                    _ = check.tick() => if cancel.is_cancelled() { break },
                    message = input.recv() => {
                        if cancel.is_cancelled() { break }
                        match message {
                            Some(Input::Touch { x, y, down }) => {
                                sender.send(touch(x, y, down, geometry.scale)).await.map_err(error)?;
                                held = down.then_some((x, y));
                            }
                            Some(Input::Key(key)) if key == "GoHome" => {
                                for event in proto::button(proto::BUTTON_HOME) {
                                    sender.send(event).await.map_err(error)?;
                                }
                            }
                            Some(Input::Text(text)) => match proto::text(&text) {
                                Ok(events) => {
                                    for event in events {
                                        sender.send(event).await.map_err(error)?;
                                    }
                                }
                                Err(c) => {
                                    state.lock().unwrap().input_error = Some(format!(
                                        "Cannot type {c:?} on the iOS Simulator keyboard"
                                    ));
                                }
                            },
                            Some(Input::Key(_)) => {
                                state.lock().unwrap().input_error =
                                    Some("iOS has no system Back button".into());
                            }
                            None => break,
                        }
                    }
                }
            }
            if let Some((x, y)) = held {
                let _ = sender.send(touch(x, y, false, geometry.scale)).await;
            }
            drop(sender);
            let _ = tokio::time::timeout(Duration::from_secs(1), &mut rpc).await;
            Ok(())
        }
        .await;
        if let Err(e) = result
            && !cancel.is_cancelled()
        {
            state.lock().unwrap().error = Some(format!("iOS input connection failed: {e}"));
        }
    });
}
