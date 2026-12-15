//! Persistent on-device hierarchy helper.
//!
//! `uiautomator dump` starts a fresh `app_process`, connects UiAutomation and waits
//! for the UI to be idle on every call (2–5 s on the test emulator, far longer while
//! the screen animates). The helper in `helper/src` keeps one UiAutomation
//! connection open and answers `dump` requests over the stdin/stdout of a single
//! `adb shell -T` session, returning the same XML in tens to hundreds of
//! milliseconds.
//!
//! Lifetime: the helper exits on stdin EOF (this session is dropped or waru exits),
//! after 60 s without requests, or when a dump hangs for 15 s. Only the adb client
//! that waru itself spawned is ever killed; nothing is matched or killed on the
//! device.
use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    os::fd::AsRawFd,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};
use waru_core::{Cancellation, InspectError, Result};

/// Dex jar built by `helper/build.sh`; embedded so cargo builds need no Android SDK.
const JAR: &[u8] = include_bytes!("../helper/waru-helper.jar");
pub(crate) const MAIN_CLASS: &str = "dev.waru.helper.Main";
/// After the helper cannot be installed or connected, `uiautomator dump` is used
/// for this long before the helper is tried again.
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// After a start that timed out, the helper is tried again after this pause.
const COOLDOWN: Duration = Duration::from_secs(5);
/// Pushing the jar, starting app_process and connecting UiAutomation: 2–5 s measured.
pub(crate) const START_TIMEOUT: Duration = Duration::from_secs(15);
const XML_LIMIT: usize = 16 * 1024 * 1024;

/// `WARU_HIERARCHY=dump` forces the per-call `uiautomator dump` path (for A/B measurement).
pub(crate) fn enabled() -> bool {
    std::env::var("WARU_HIERARCHY").map_or(true, |v| v != "dump")
}
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}
/// Content-addressed, so a changed helper is never confused with an old copy.
pub(crate) fn device_path() -> String {
    format!("/data/local/tmp/waru-helper-{:016x}.jar", fnv1a(JAR))
}
/// Host copy of the jar for `adb push`; unique per process to avoid racing writers.
pub(crate) fn host_copy() -> Result<std::path::PathBuf> {
    let path = std::env::temp_dir().join(format!(
        "waru-helper-{:016x}-{}.jar",
        fnv1a(JAR),
        std::process::id()
    ));
    std::fs::write(&path, JAR)
        .map_err(|e| InspectError::new("helper_install", format!("Cannot stage helper: {e}")))?;
    Ok(path)
}
pub(crate) fn launch_command(adb: &std::path::Path, serial: &str) -> Command {
    let mut command = Command::new(adb);
    command.args([
        "-s",
        serial,
        "shell",
        "-T",
        &format!(
            "CLASSPATH={} exec app_process /system/bin {MAIN_CLASS}",
            device_path()
        ),
    ]);
    command
}

fn gone(message: impl Into<String>) -> InspectError {
    InspectError::new("helper_gone", message)
}

/// One running helper: the adb client waru spawned and its framed stdout.
pub(crate) struct Session {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    buffer: Vec<u8>,
    /// Replies still owed for requests whose caller gave up (cancelled); they are
    /// read and discarded before the next request so the stream stays in step.
    stale: usize,
}
impl Session {
    pub fn spawn(mut command: Command, deadline: Instant) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| InspectError::new("spawn", format!("Cannot start helper: {e}")))?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let fd = stdout.as_raw_fd();
        // The pipe is owned by `stdout` for the lifetime of the session.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        let mut session = Self {
            child,
            stdin,
            stdout,
            buffer: Vec::new(),
            stale: 0,
        };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(InspectError::new("pipe", "Cannot configure helper pipe"));
        }
        let line = loop {
            if let Some(line) = session.take_line()? {
                break line;
            }
            session.fill(&Cancellation::default(), deadline)?;
        };
        if line.starts_with("READY ") {
            Ok(session)
        } else {
            let reason = line.strip_prefix("ERR ").unwrap_or(&line);
            Err(InspectError::new(
                "helper_start",
                format!("Helper did not start: {reason}"),
            ))
        }
    }
    /// Requests one dump. On cancellation or timeout the reply is still owed: it is
    /// read and discarded by the next call, so the session survives a slow (cold)
    /// dump. Any other error means the session must be dropped.
    pub fn dump(&mut self, cancel: &Cancellation, deadline: Instant) -> Result<Vec<u8>> {
        while self.stale > 0 {
            // Partial frames stay buffered, so an interrupted drain resumes later.
            match self.reply(cancel, deadline) {
                Ok(_) => {}
                Err(e) if e.code == "hierarchy" => {}
                Err(e) => return Err(e),
            }
            self.stale -= 1;
        }
        if cancel.is_cancelled() {
            return Err(InspectError::new("cancelled", "Operation cancelled"));
        }
        self.stdin
            .write_all(b"dump\n")
            .and_then(|_| self.stdin.flush())
            .map_err(|e| gone(format!("Helper closed: {e}")))?;
        let result = self.reply(cancel, deadline);
        if matches!(&result, Err(e) if matches!(e.code, "cancelled" | "timeout")) {
            self.stale += 1;
        }
        result
    }
    /// Reads one framed reply. Partial frames stay buffered, so a cancelled read
    /// can be resumed by a later call.
    fn reply(&mut self, cancel: &Cancellation, deadline: Instant) -> Result<Vec<u8>> {
        loop {
            if let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
                let header = String::from_utf8_lossy(&self.buffer[..end]).into_owned();
                if let Some(size) = header.strip_prefix("OK ") {
                    let size: usize = size
                        .trim()
                        .parse()
                        .map_err(|_| gone("Malformed helper reply"))?;
                    if size > XML_LIMIT {
                        return Err(gone("Hierarchy exceeds 16 MiB"));
                    }
                    if self.buffer.len() > end + size {
                        let xml = self.buffer[end + 1..end + 1 + size].to_vec();
                        self.buffer.drain(..end + 1 + size);
                        return Ok(xml);
                    }
                } else {
                    self.buffer.drain(..=end);
                    return Err(match header.strip_prefix("ERR ") {
                        // The helper itself is fine; the screen had no dumpable root.
                        Some(reason) => InspectError::new("hierarchy", format!("Helper: {reason}")),
                        None => gone("Malformed helper reply"),
                    });
                }
            }
            self.fill(cancel, deadline)?;
        }
    }
    fn take_line(&mut self) -> Result<Option<String>> {
        let Some(end) = self.buffer.iter().position(|b| *b == b'\n') else {
            if self.buffer.len() > 4096 {
                return Err(gone("Malformed helper reply"));
            }
            return Ok(None);
        };
        let line = String::from_utf8_lossy(&self.buffer[..end]).into_owned();
        self.buffer.drain(..=end);
        Ok(Some(line))
    }
    fn fill(&mut self, cancel: &Cancellation, deadline: Instant) -> Result<()> {
        loop {
            if cancel.is_cancelled() {
                return Err(InspectError::new("cancelled", "Operation cancelled"));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(InspectError::new("timeout", "Helper deadline exceeded"));
            }
            let mut fd = libc::pollfd {
                fd: self.stdout.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let wait = (deadline - now).min(Duration::from_millis(20)).as_millis() as i32;
            // Waits for output without busy-looping; short so cancellation stays prompt.
            if unsafe { libc::poll(&mut fd, 1, wait.max(1)) } <= 0 {
                continue;
            }
            let mut chunk = [0; 64 * 1024];
            match self.stdout.read(&mut chunk) {
                Ok(0) => return Err(gone("Helper exited")),
                Ok(n) => {
                    if self.buffer.len() + n > XML_LIMIT + 4096 {
                        return Err(gone("Hierarchy exceeds 16 MiB"));
                    }
                    self.buffer.extend_from_slice(&chunk[..n]);
                    return Ok(());
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                Err(e) => return Err(gone(e.to_string())),
            }
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // Closing adb closes the helper's stdin; it then disconnects and exits.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Default)]
pub(crate) enum Slot {
    #[default]
    Idle,
    /// A thread is installing and connecting the helper.
    Starting,
    Ready(Session),
    /// Not tried again until the instant. `fallback` is set when the helper cannot
    /// work on this device (rejected connection, install failure): `uiautomator
    /// dump` is used meanwhile. A start that only ran out of time means the device
    /// is overloaded, where the one-shot dump would add even more load.
    Unavailable {
        until: Instant,
        fallback: bool,
    },
}
impl Slot {
    pub fn mark_unavailable(&mut self, error: &InspectError) {
        let fallback = error.code != "timeout";
        *self = Slot::Unavailable {
            until: Instant::now() + if fallback { RETRY_AFTER } else { COOLDOWN },
            fallback,
        };
    }
    /// The error to return while a recent failure says not to try the helper.
    pub fn backing_off(&mut self) -> Option<InspectError> {
        match *self {
            Slot::Unavailable { until, fallback } if Instant::now() < until => Some(if fallback {
                InspectError::new("helper_backoff", "Helper unavailable")
            } else {
                InspectError::new("timeout", "Helper start timed out; device busy")
            }),
            Slot::Unavailable { .. } => {
                *self = Slot::Idle;
                None
            }
            _ => None,
        }
    }
}
/// One helper slot per device serial; a slot is locked for a whole request so
/// concurrent callers never start a second UiAutomation connection.
#[derive(Default)]
pub(crate) struct Helpers(Mutex<HashMap<String, Arc<Mutex<Slot>>>>);
impl Helpers {
    pub fn slot(&self, serial: &str) -> Arc<Mutex<Slot>> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(serial.to_owned())
            .or_default()
            .clone()
    }
}
pub(crate) fn lock<'a>(
    slot: &'a Mutex<Slot>,
    cancel: &Cancellation,
    deadline: Instant,
) -> Result<MutexGuard<'a, Slot>> {
    loop {
        match slot.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        if cancel.is_cancelled() {
            return Err(InspectError::new("cancelled", "Operation cancelled"));
        }
        if Instant::now() >= deadline {
            return Err(InspectError::new("timeout", "Helper busy"));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fake(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }
    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }
    const ECHO: &str = r#"echo "READY 1 36"; while read r; do printf 'OK 4\n<a/>'; done"#;
    #[test]
    fn frames_replies_and_errors() {
        let mut s = Session::spawn(fake(ECHO), soon()).unwrap();
        for _ in 0..3 {
            assert_eq!(s.dump(&Cancellation::default(), soon()).unwrap(), b"<a/>");
        }
        let mut s = Session::spawn(
            fake(r#"echo "READY 1 36"; read r; echo "ERR null root node"; read r; exit 0"#),
            soon(),
        )
        .unwrap();
        assert_eq!(
            s.dump(&Cancellation::default(), soon()).unwrap_err().code,
            "hierarchy"
        );
        assert_eq!(
            s.dump(&Cancellation::default(), soon()).unwrap_err().code,
            "helper_gone"
        );
    }
    #[test]
    fn start_failure_is_reported() {
        let error = Session::spawn(fake(r#"echo "ERR connect: already registered""#), soon())
            .err()
            .unwrap();
        assert_eq!(error.code, "helper_start");
        assert!(error.message.contains("already registered"));
        assert_eq!(
            Session::spawn(fake("exit 0"), soon()).err().unwrap().code,
            "helper_gone"
        );
    }
    #[test]
    fn cancelled_reply_is_discarded_before_next_request() {
        // Each reply carries its request number, delayed so the first call is cancelled.
        let mut s = Session::spawn(
            fake(
                r#"echo "READY 1 36"; n=0; while read r; do n=$((n+1)); sleep 0.2; printf 'OK 1\n%s' $n; done"#,
            ),
            soon(),
        )
        .unwrap();
        let cancel = Cancellation::default();
        let canceller = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            canceller.cancel();
        });
        assert_eq!(s.dump(&cancel, soon()).unwrap_err().code, "cancelled");
        assert_eq!(s.dump(&Cancellation::default(), soon()).unwrap(), b"2");
    }
    #[test]
    fn timeout_is_bounded() {
        let mut s = Session::spawn(fake(r#"echo "READY 1 36"; sleep 5"#), soon()).unwrap();
        let started = Instant::now();
        let error = s
            .dump(
                &Cancellation::default(),
                Instant::now() + Duration::from_millis(100),
            )
            .unwrap_err();
        assert_eq!(error.code, "timeout");
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    #[test]
    fn slow_reply_after_timeout_keeps_stream_in_step() {
        let mut s = Session::spawn(
            fake(
                r#"echo "READY 1 36"; n=0; while read r; do n=$((n+1)); [ $n = 1 ] && sleep 0.3; printf 'OK 1\n%s' $n; done"#,
            ),
            soon(),
        )
        .unwrap();
        let short = Instant::now() + Duration::from_millis(50);
        assert_eq!(
            s.dump(&Cancellation::default(), short).unwrap_err().code,
            "timeout"
        );
        assert_eq!(s.dump(&Cancellation::default(), soon()).unwrap(), b"2");
    }
    #[test]
    fn device_path_is_content_addressed() {
        assert!(device_path().starts_with("/data/local/tmp/waru-helper-"));
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
    }
}
