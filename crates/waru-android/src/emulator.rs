//! Native Android Emulator gRPC adapter. Protocol subset follows AOSP's
//! android.emulation.control.EmulatorController (emu-35-4-release).
use crate::AdbInspector;
use std::{
    net::TcpListener,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tonic::{Request, client::Grpc, codegen::http::uri::PathAndQuery, transport::Channel};
use waru_core::{Cancellation, InspectError, Result};

#[derive(Clone, PartialEq, prost::Message)]
struct Empty {}
#[derive(Clone, PartialEq, prost::Message)]
struct Rotation {
    #[prost(int32, tag = "1")]
    rotation: i32,
}
#[derive(Clone, PartialEq, prost::Message)]
struct ImageFormat {
    #[prost(int32, tag = "1")]
    format: i32,
    #[prost(message, optional, tag = "2")]
    rotation: Option<Rotation>,
    #[prost(uint32, tag = "3")]
    width: u32,
    #[prost(uint32, tag = "4")]
    height: u32,
    #[prost(uint32, tag = "5")]
    display: u32,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Image {
    #[prost(message, optional, tag = "1")]
    format: Option<ImageFormat>,
    #[prost(bytes = "vec", tag = "4")]
    image: Vec<u8>,
    #[prost(uint32, tag = "5")]
    seq: u32,
    #[prost(uint64, tag = "6")]
    timestamp_us: u64,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Display {
    #[prost(uint32, tag = "1")]
    width: u32,
    #[prost(uint32, tag = "2")]
    height: u32,
    #[prost(uint32, tag = "5")]
    display: u32,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Displays {
    #[prost(message, repeated, tag = "1")]
    displays: Vec<Display>,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Touch {
    #[prost(int32, tag = "1")]
    x: i32,
    #[prost(int32, tag = "2")]
    y: i32,
    #[prost(int32, tag = "3")]
    identifier: i32,
    #[prost(int32, tag = "4")]
    pressure: i32,
}
#[derive(Clone, PartialEq, prost::Message)]
struct TouchEvent {
    #[prost(message, repeated, tag = "1")]
    touches: Vec<Touch>,
    #[prost(int32, tag = "2")]
    display: i32,
}
#[derive(Clone, PartialEq, prost::Message)]
struct KeyboardEvent {
    #[prost(int32, tag = "2")]
    event_type: i32,
    #[prost(string, tag = "4")]
    key: String,
    #[prost(string, tag = "5")]
    text: String,
}
pub use waru_core::live::{Input, LiveFrame, LiveHandle, LiveState};
fn grpc_error(e: impl std::fmt::Display) -> InspectError {
    InspectError::new("emulator_grpc", e.to_string())
}
async fn unary<Req, Resp>(
    client: &mut Grpc<Channel>,
    method: &'static str,
    body: Req,
    token: Option<&str>,
) -> Result<Resp>
where
    Req: prost::Message + Default + Send + Sync + 'static,
    Resp: prost::Message + Default + Send + Sync + 'static,
{
    client.ready().await.map_err(grpc_error)?;
    let mut request = Request::new(body);
    authorize(&mut request, token)?;
    request.set_timeout(Duration::from_secs(3));
    client
        .unary(
            request,
            PathAndQuery::from_static(method),
            tonic_prost::ProstCodec::<Req, Resp>::default(),
        )
        .await
        .map(|r| r.into_inner())
        .map_err(grpc_error)
}
impl AdbInspector {
    pub fn start_live(&self, serial: &str) -> Result<LiveHandle> {
        if !serial.starts_with("emulator-") {
            return Err(InspectError::new(
                "live_target",
                "Native live preview currently supports Android Emulator only",
            ));
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(grpc_error)?;
        let desired = listener.local_addr().map_err(grpc_error)?.port();
        drop(listener);
        let output = self.device_command(
            serial,
            &["emu", "grpc", &desired.to_string()],
            &Cancellation::default(),
            Instant::now() + Duration::from_secs(5),
            64 * 1024,
        )?;
        let port = parse_port(&output)?;
        let token = credentials(serial, port)?;
        let state = Arc::new(Mutex::new(LiveState::default()));
        let cancel = Cancellation::default();
        let (sender, receiver) = tokio::sync::mpsc::channel(128);
        let handle = LiveHandle::new(state.clone(), cancel.clone(), move |input| {
            sender.try_send(input).map_err(|_| {
                InspectError::new("input_queue", "Device input queue unavailable or full")
            })
        });
        thread::spawn(move || {
            let result = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .map_err(grpc_error)
                .and_then(|rt| rt.block_on(run_live(port, token, state.clone(), cancel, receiver)));
            if let Err(e) = result
                && let Ok(mut s) = state.lock()
            {
                s.error = Some(e.to_string());
            }
        });
        Ok(handle)
    }
}
fn parse_port(output: &[u8]) -> Result<u16> {
    for line in String::from_utf8_lossy(output).lines() {
        if let Some(json) = line.strip_prefix("OK: ")
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(json)
            && let Some(port) = value["port"].as_str().and_then(|s| s.parse::<u16>().ok())
            && port != 0
        {
            return Ok(port);
        }
    }
    Err(InspectError::new(
        "emulator_grpc",
        "Emulator did not expose a usable gRPC port; existing authentication is not bypassed",
    ))
}
fn authorize<T>(request: &mut Request<T>, token: Option<&str>) -> Result<()> {
    if let Some(token) = token {
        request.metadata_mut().insert(
            "authorization",
            format!("Bearer {token}")
                .parse()
                .map_err(|_| grpc_error("Invalid emulator credential metadata"))?,
        );
    }
    Ok(())
}
fn credentials(serial: &str, port: u16) -> Result<Option<String>> {
    let console = serial.strip_prefix("emulator-").unwrap_or("");
    let mut roots = vec![std::env::temp_dir().join("avd/running")];
    if let Some(home) = std::env::var_os("HOME") {
        roots
            .push(std::path::PathBuf::from(home).join("Library/Caches/TemporaryItems/avd/running"));
    }
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().extension().is_none_or(|e| e != "ini") {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            let values: std::collections::HashMap<_, _> = content
                .lines()
                .filter_map(|line| line.split_once('='))
                .map(|(k, v)| (k.trim(), v.trim()))
                .collect();
            if values.get("port.serial") == Some(&console)
                && values.get("grpc.port").and_then(|p| p.parse::<u16>().ok()) == Some(port)
            {
                return Ok(values
                    .get("grpc.token")
                    .filter(|t| !t.is_empty())
                    .map(|t| t.to_string()));
            }
        }
    }
    Ok(None)
}
async fn run_live(
    port: u16,
    token: Option<String>,
    state: Arc<Mutex<LiveState>>,
    cancel: Cancellation,
    mut input: tokio::sync::mpsc::Receiver<Input>,
) -> Result<()> {
    let channel = Channel::from_shared(format!("http://127.0.0.1:{port}"))
        .map_err(grpc_error)?
        .connect_timeout(Duration::from_secs(3))
        .connect()
        .await
        .map_err(grpc_error)?;
    let mut client = Grpc::new(channel.clone()).max_decoding_message_size(20 * 1024 * 1024);
    let displays: Displays = unary(
        &mut client,
        "/android.emulation.control.EmulatorController/getDisplayConfigurations",
        Empty {},
        token.as_deref(),
    )
    .await?;
    let native = displays
        .displays
        .iter()
        .find(|d| d.display == 0)
        .ok_or_else(|| grpc_error("No default emulator display"))?;
    let native_width = native.width;
    let native_height = native.height;
    if native_width == 0 || native_height == 0 {
        return Err(grpc_error("Empty native display size"));
    }
    client.ready().await.map_err(grpc_error)?;
    let format = ImageFormat {
        format: 2,
        rotation: None,
        width: 720,
        height: 1280,
        display: 0,
    };
    let mut request = Request::new(format);
    authorize(&mut request, token.as_deref())?;
    let mut feed = client
        .server_streaming(
            request,
            PathAndQuery::from_static(
                "/android.emulation.control.EmulatorController/streamScreenshot",
            ),
            tonic_prost::ProstCodec::<ImageFormat, Image>::default(),
        )
        .await
        .map_err(grpc_error)?
        .into_inner();
    let mut controls = Grpc::new(channel);
    let mut held: Option<(i32, i32)> = None;
    loop {
        if cancel.is_cancelled() {
            break;
        }
        tokio::select! {
            message=feed.message()=>{
                let Some(image)=message.map_err(grpc_error)? else{return Err(grpc_error("Emulator video stream ended"));};
                let Some(format)=image.format else{continue;};
                if format.width==0||format.height==0{continue;}
                let pixels=u64::from(format.width)*u64::from(format.height);
                if pixels>4_194_304||image.image.len()!=pixels as usize*3{return Err(grpc_error("Invalid emulator RGB frame dimensions"));}
                let mut bgra=Vec::with_capacity(pixels as usize*4);
                for rgb in image.image.as_chunks::<3>().0 {bgra.extend_from_slice(&[rgb[2],rgb[1],rgb[0],255]);}
                let frame=Arc::new(LiveFrame{width:format.width,height:format.height,native_width,native_height,rotation:format.rotation.map(|r|r.rotation).unwrap_or(0),sequence:image.seq,timestamp_us:image.timestamp_us,received_at:Instant::now(),bgra});
                let mut shared=state.lock().map_err(grpc_error)?;shared.frames_received+=1;shared.frame=Some(frame);
            }
            command=input.recv()=>{
                let Some(command)=command else{break;};
                let result:Result<Empty>=match command {
                    Input::Touch{x,y,down}=>{
                        held=down.then_some((x,y));
                        unary(&mut controls,"/android.emulation.control.EmulatorController/sendTouch",TouchEvent{touches:vec![Touch{x,y,identifier:0,pressure:if down{1024}else{0}}],display:0},token.as_deref()).await
                    }
                    Input::Key(key)=>unary(&mut controls,"/android.emulation.control.EmulatorController/sendKey",KeyboardEvent{event_type:2,key,text:String::new()},token.as_deref()).await,
                    Input::Text(text)=>unary(&mut controls,"/android.emulation.control.EmulatorController/sendKey",KeyboardEvent{event_type:2,key:String::new(),text},token.as_deref()).await,
                };
                if let Err(e)=result {state.lock().map_err(grpc_error)?.input_error=Some(e.to_string());}
            }
            _=tokio::time::sleep(Duration::from_millis(40))=>{}
        }
    }
    if let Some((x, y)) = held {
        let _: Result<Empty> = unary(
            &mut controls,
            "/android.emulation.control.EmulatorController/sendTouch",
            TouchEvent {
                touches: vec![Touch {
                    x,
                    y,
                    identifier: 0,
                    pressure: 0,
                }],
                display: 0,
            },
            token.as_deref(),
        )
        .await;
    }
    Ok(())
}

pub fn probe_live(driver: &AdbInspector, serial: &str) -> Result<()> {
    let handle = driver.start_live(serial)?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(10) {
        if let Some(frame) = handle.latest() {
            println!(
                "Native emulator gRPC: {} × {}, rotation {}, seq {}, native {} × {}, first frame {:.2}s",
                frame.width,
                frame.height,
                frame.rotation,
                frame.sequence,
                frame.native_width,
                frame.native_height,
                started.elapsed().as_secs_f32()
            );
            // Optional soak for diagnostics: keep streaming and report throughput.
            let hold = std::env::var("WARU_PROBE_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            if hold > 0 {
                let before = handle.state.lock().map_err(grpc_error)?.frames_received;
                thread::sleep(Duration::from_secs(hold));
                let state = handle.state.lock().map_err(grpc_error)?;
                if let Some(error) = &state.error {
                    handle.stop();
                    return Err(grpc_error(error.clone()));
                }
                println!(
                    "Held {hold}s: {} frames ({:.1} fps)",
                    state.frames_received - before,
                    (state.frames_received - before) as f64 / hold as f64
                );
            }
            handle.stop();
            return Ok(());
        }
        if let Some(error) = handle.state.lock().map_err(grpc_error)?.error.clone() {
            handle.stop();
            return Err(grpc_error(error));
        }
        thread::sleep(Duration::from_millis(30));
    }
    handle.stop();
    Err(grpc_error("Timed out waiting for native emulator frame"))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn frame(sequence: u32, paint: impl Fn(usize, usize) -> u8) -> LiveFrame {
        let (w, h) = (100, 200);
        let mut bgra = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let v = paint(x, y);
                bgra.extend_from_slice(&[v, v, v, 255]);
            }
        }
        LiveFrame {
            width: w as u32,
            height: h as u32,
            native_width: w as u32,
            native_height: h as u32,
            rotation: 0,
            sequence,
            timestamp_us: u64::from(sequence),
            received_at: Instant::now(),
            bgra,
        }
    }
    #[test]
    fn same_screen_ignores_status_bar_and_tiny_changes() {
        let base = frame(1, |_, _| 200);
        // Clock change in the status bar (top 6%).
        assert!(base.same_screen(&frame(2, |_, y| if y < 10 { 0 } else { 200 })));
        // Caret-sized change: 2 × 20 px.
        assert!(base.same_screen(&frame(3, |x, y| {
            if (50..52).contains(&x) && (100..120).contains(&y) {
                0
            } else {
                200
            }
        })));
        // Compression-level noise below the channel tolerance.
        assert!(base.same_screen(&frame(4, |x, _| 200 - (x % 10) as u8)));
    }
    #[test]
    fn same_screen_rejects_navigation_and_geometry_changes() {
        let base = frame(1, |_, _| 200);
        // A new screen or a dialog covering part of the content.
        assert!(!base.same_screen(&frame(2, |_, y| if y > 80 { 30 } else { 200 })));
        assert!(!base.same_screen(&frame(3, |x, y| {
            if (20..80).contains(&x) && (60..140).contains(&y) {
                30
            } else {
                200
            }
        })));
        let mut rotated = frame(4, |_, _| 200);
        rotated.rotation = 1;
        assert!(!base.same_screen(&rotated));
    }
    #[test]
    fn reads_console_endpoint_without_accepting_unknown_output() {
        assert_eq!(
            parse_port(b"OK: { \"port\": \"8554\" }\r\nOK\r\n").unwrap(),
            8554
        );
        assert!(parse_port(b"KO: requires authentication").is_err());
    }
}
