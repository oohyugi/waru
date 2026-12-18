//! Runs idb_companion directly (one per simulator) and talks gRPC to it over a Unix socket.
//! No Python idb client is needed: waru. ships idb_companion inside its app bundle.
use std::{
    collections::HashMap,
    future::Future,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tonic::{
    client::Grpc,
    codegen::http::uri::PathAndQuery,
    transport::{Channel, Endpoint},
};
use waru_core::{Cancellation, InspectError, Result};

/// Seconds without gRPC traffic before a companion exits on its own, so a crash of waru.
/// leaves no process behind for long. A companion that exited is started again on next use.
const IDLE_SHUTDOWN_SECS: &str = "300";

/// Where idb_companion is looked up, in order: WARU_IDB_COMPANION, the app bundle
/// (Contents/Resources/idb/idb_companion), next to the executable, then Homebrew.
pub fn locate() -> PathBuf {
    if let Some(path) = std::env::var_os("WARU_IDB_COMPANION") {
        return path.into();
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("../Resources/idb/idb_companion"));
        candidates.push(dir.join("idb/idb_companion"));
        candidates.push(dir.join("idb_companion"));
    }
    candidates.extend(
        [
            "/opt/homebrew/opt/idb-companion/libexec/idb_companion",
            "/opt/homebrew/bin/idb_companion",
            "/usr/local/opt/idb-companion/libexec/idb_companion",
            "/usr/local/bin/idb_companion",
        ]
        .map(PathBuf::from),
    );
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .unwrap_or_else(|| "idb_companion".into())
}

pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("waru-ios")
            .enable_all()
            .build()
            .expect("iOS gRPC runtime")
    })
}

/// Runs a future to completion from synchronous code, also from inside another runtime.
pub(crate) fn block_on<F>(future: F) -> F::Output
where
    F: Future + Send,
    F::Output: Send,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| s.spawn(|| runtime().block_on(future)).join().unwrap())
    } else {
        runtime().block_on(future)
    }
}

pub(crate) struct Companion {
    child: Mutex<Child>,
    socket: PathBuf,
    pub channel: Channel,
}
impl Companion {
    fn alive(&self) -> bool {
        matches!(self.child.lock().unwrap().try_wait(), Ok(None))
    }
}
impl Drop for Companion {
    fn drop(&mut self) {
        let mut child = self.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_file(self.socket.with_extension("pid"));
    }
}

static COMPANIONS: LazyLock<Mutex<HashMap<String, Arc<Companion>>>> =
    LazyLock::new(Mutex::default);

/// The running companion for `udid`, started on first use or after it exited.
pub(crate) fn get(path: &Path, udid: &str) -> Result<Arc<Companion>> {
    let mut companions = COMPANIONS.lock().unwrap();
    if let Some(c) = companions.get(udid)
        && c.alive()
    {
        return Ok(c.clone());
    }
    companions.remove(udid);
    let companion = Arc::new(spawn(path, udid)?);
    companions.insert(udid.into(), companion.clone());
    Ok(companion)
}

/// Stops the companion of one simulator, e.g. after a call failed or the simulator stopped.
pub(crate) fn stop(udid: &str) {
    let removed = COMPANIONS.lock().unwrap().remove(udid);
    drop(removed);
}

/// Stops every companion this process started.
pub fn stop_all() {
    let all = std::mem::take(&mut *COMPANIONS.lock().unwrap());
    drop(all);
}

fn process_alive(pid: i32) -> bool {
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0
}

/// Companions are named `<waru pid>-<udid prefix>.{sock,pid}`. Those left by a waru. process
/// that has exited (a crash, or a tool that never called `stop_all`) are stopped here.
fn reap_stale(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "pid") {
            continue;
        }
        let owner = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.split('-').next())
            .and_then(|s| s.parse::<i32>().ok());
        if owner.is_none_or(process_alive) {
            continue;
        }
        if let Some(pid) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
            && process_alive(pid)
            && Command::new("/bin/ps")
                .args(["-p", &pid.to_string(), "-o", "comm="])
                .output()
                .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("idb_companion"))
        {
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sock"));
    }
}

fn spawn(path: &Path, udid: &str) -> Result<Companion> {
    let dir = std::env::temp_dir().join("waru-idb");
    std::fs::create_dir_all(&dir).map_err(|e| InspectError::new("idb", e.to_string()))?;
    reap_stale(&dir);
    // Unix socket paths are limited to ~104 bytes, so keep the name short.
    let socket = dir.join(format!("{}-{}.sock", std::process::id(), &udid[..8]));
    let log = dir.join(format!("{udid}.log"));
    let _ = std::fs::remove_file(&socket);
    let log_file =
        std::fs::File::create(&log).map_err(|e| InspectError::new("idb", e.to_string()))?;
    let mut child = Command::new(path)
        .args(["--udid", udid, "--grpc-domain-sock"])
        .arg(&socket)
        .args([
            "--terminate-offline",
            "1",
            "--idle-shutdown-time",
            IDLE_SHUTDOWN_SECS,
            "--log-level",
            "info",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(log_file)
        .spawn()
        .map_err(|e| {
            InspectError::new(
                "idb",
                format!(
                    "Cannot start idb_companion at {}: {e}. Reinstall waru. or set WARU_IDB_COMPANION.",
                    path.display()
                ),
            )
        })?;
    let _ = std::fs::write(socket.with_extension("pid"), child.id().to_string());
    // The companion reports {"grpc_path": ...} on its first stdout line once it is listening.
    let stdout = child.stdout.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = sender.send(line);
    });
    let fail = |child: &mut Child, message: String| {
        let _ = child.kill();
        let _ = child.wait();
        let tail = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .rev()
            .take(5)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        InspectError::new("idb", format!("{message}\n{tail}").trim().to_string())
    };
    let line = match receiver.recv_timeout(Duration::from_secs(30)) {
        Ok(line) if line.contains("grpc_path") => line,
        Ok(_) => return Err(fail(&mut child, "idb_companion exited before it was ready".into())),
        Err(_) => return Err(fail(&mut child, "idb_companion did not start within 30 seconds".into())),
    };
    let reported = serde_json::from_str::<serde_json::Value>(&line)
        .ok()
        .and_then(|v| v["grpc_path"].as_str().map(PathBuf::from))
        .unwrap_or_else(|| socket.clone());
    let channel = block_on(connect(reported.clone()));
    match channel {
        Ok(channel) => Ok(Companion {
            child: Mutex::new(child),
            socket: reported,
            channel,
        }),
        Err(e) => Err(fail(&mut child, format!("Cannot connect to idb_companion: {e}"))),
    }
}

async fn connect(socket: PathBuf) -> std::result::Result<Channel, tonic::transport::Error> {
    // The URI is required by tonic but unused: the connector always dials the Unix socket.
    Endpoint::from_static("http://[::]:50051")
        .connect_timeout(Duration::from_secs(5))
        .connect_with_connector(tower::service_fn(move |_| {
            let socket = socket.clone();
            async move {
                tokio::net::UnixStream::connect(socket)
                    .await
                    .map(hyper_util::rt::TokioIo::new)
            }
        }))
        .await
}

pub(crate) fn status_error(code: &'static str, status: tonic::Status) -> InspectError {
    let message = if status.message().is_empty() {
        format!("{:?}", status.code())
    } else {
        status.message().to_string()
    };
    InspectError::new(code, message)
}

/// Waits for `future`, giving up at `deadline` or when `cancel` fires.
pub(crate) async fn bounded<T>(
    future: impl Future<Output = Result<T>>,
    cancel: &Cancellation,
    deadline: Instant,
    what: &str,
) -> Result<T> {
    let watch = async {
        loop {
            if cancel.is_cancelled() {
                return InspectError::new("cancelled", format!("{what} cancelled"));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let timeout = tokio::time::sleep_until(deadline.into());
    tokio::select! {
        result = future => result,
        error = watch => Err(error),
        _ = timeout => Err(InspectError::new("timeout", format!("{what} timed out"))),
    }
}

/// One unary call to CompanionService.
pub(crate) async fn unary<Req, Res>(
    channel: Channel,
    method: &'static str,
    request: Req,
) -> Result<Res>
where
    Req: prost::Message + Send + Sync + 'static,
    Res: prost::Message + Default + Send + Sync + 'static,
{
    let mut client = Grpc::new(channel);
    client
        .ready()
        .await
        .map_err(|e| InspectError::new("idb", e.to_string()))?;
    client
        .unary(
            tonic::Request::new(request),
            PathAndQuery::from_static(method),
            tonic_prost::ProstCodec::<Req, Res>::default(),
        )
        .await
        .map(tonic::Response::into_inner)
        .map_err(|s| {
            let code = if s.code() == tonic::Code::Unavailable {
                "idb_offline"
            } else {
                "idb"
            };
            status_error(code, s)
        })
}
