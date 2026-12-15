//! Wire subset of idb.proto: CompanionService/hid. DOWN updates carry drag positions.
use crate::{Geometry, IosDriver, IosInspector};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc;
use tonic::{client::Grpc, codegen::http::uri::PathAndQuery, transport::Endpoint};
use waru_core::{
    live::{Input, LiveState},
    replay::AppDriver,
    *,
};
#[derive(Clone, PartialEq, prost::Message)]
struct Point {
    #[prost(double, tag = "1")]
    x: f64,
    #[prost(double, tag = "2")]
    y: f64,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Touch {
    #[prost(message, optional, tag = "1")]
    point: Option<Point>,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Button {
    #[prost(int32, tag = "1")]
    button: i32,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Action {
    #[prost(oneof = "action::Kind", tags = "1,2")]
    kind: Option<action::Kind>,
}
mod action {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "1")]
        Touch(super::Touch),
        #[prost(message, tag = "2")]
        Button(super::Button),
    }
}
#[derive(Clone, PartialEq, prost::Message)]
struct Press {
    #[prost(message, optional, tag = "1")]
    action: Option<Action>,
    #[prost(int32, tag = "2")]
    direction: i32,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Event {
    #[prost(message, optional, tag = "1")]
    press: Option<Press>,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Reply {}
fn event(kind: action::Kind, down: bool) -> Event {
    Event {
        press: Some(Press {
            action: Some(Action { kind: Some(kind) }),
            direction: if down { 0 } else { 1 },
        }),
    }
}
fn touch(x: i32, y: i32, down: bool, scale: f32) -> Event {
    event(
        action::Kind::Touch(Touch {
            point: Some(Point {
                x: x as f64 / scale as f64,
                y: y as f64 / scale as f64,
            }),
        }),
        down,
    )
}
fn error(e: impl std::fmt::Display) -> InspectError {
    InspectError::new("ios_hid", e.to_string())
}
pub(crate) fn spawn(
    inspector: IosInspector,
    serial: String,
    geometry: Geometry,
    socket: PathBuf,
    mut input: mpsc::Receiver<Input>,
    state: Arc<Mutex<LiveState>>,
    cancel: Cancellation,
) {
    std::thread::spawn(move || {
        let result=tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(error).and_then(|rt|rt.block_on(async {
   let channel=Endpoint::try_from("http://[::]:50051").map_err(error)?.connect_timeout(Duration::from_secs(5)).connect_with_connector(tower::service_fn(move |_|{let socket=socket.clone();async move {tokio::net::UnixStream::connect(socket).await.map(hyper_util::rt::TokioIo::new)}})).await.map_err(error)?;
   let mut client=Grpc::new(channel);client.ready().await.map_err(error)?;
   let (sender,receiver)=mpsc::channel::<Event>(128);
   let rpc=client.client_streaming(tonic::Request::new(tokio_stream::wrappers::ReceiverStream::new(receiver)),PathAndQuery::from_static("/idb.CompanionService/hid"),tonic_prost::ProstCodec::<Event,Reply>::default());
   tokio::pin!(rpc);let mut held=None;let mut check=tokio::time::interval(Duration::from_millis(10));
   loop {tokio::select!{
    response=&mut rpc=>{response.map_err(error)?;return Err(error("iOS input stream ended"));},
    _=check.tick()=>{if cancel.is_cancelled(){break;}},
    message=input.recv()=>{
     if cancel.is_cancelled(){break;}
     match message{
      Some(Input::Touch{x,y,down})=>{sender.send(touch(x,y,down,geometry.scale)).await.map_err(error)?;held=down.then_some((x,y));},
      Some(Input::Key(key)) if key=="GoHome"=>{for down in [true,false]{sender.send(event(action::Kind::Button(Button{button:1}),down)).await.map_err(error)?;}},
      Some(Input::Text(text))=>{
       let driver=IosDriver{inspector:inspector.clone(),serial:serial.clone()};let token=cancel.clone();
       let result=tokio::task::spawn_blocking(move||driver.type_text(&text,&token)).await.map_err(error)?;
       if let Err(e)=result{state.lock().unwrap().input_error=Some(e.to_string());}
      },
      Some(Input::Key(_))=>state.lock().unwrap().input_error=Some("iOS has no system Back button".into()),
      None=>break,
     }
    }
   }}
   if let Some((x,y))=held{let _=sender.send(touch(x,y,false,geometry.scale)).await;}
   drop(sender);let _=tokio::time::timeout(Duration::from_secs(1),&mut rpc).await;Ok(())
  }));
        if let Err(e) = result
            && !cancel.is_cancelled()
        {
            state.lock().unwrap().error = Some(format!("iOS input connection failed: {e}"));
        }
    });
}
