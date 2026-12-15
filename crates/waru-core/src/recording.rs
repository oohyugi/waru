//! Evidence recording uses a host clock at 15 fps, duplicating unchanged frames.
//! Live preview itself uses emulator RGB frames and does not depend on FFmpeg.
use crate::live::LiveHandle;
use crate::{Cancellation, InspectError, Result};
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub struct VideoRecorder {
    pub started: Instant,
    cancel: Cancellation,
    worker: Option<JoinHandle<Result<VideoStats>>>,
}
#[derive(Debug)]
pub struct VideoStats {
    pub frames: u64,
    pub duration_ms: u64,
    pub error: Option<String>,
}
impl VideoRecorder {
    pub fn start(live: LiveHandle, directory: &Path) -> Result<Self> {
        let first = live.latest().ok_or_else(|| {
            InspectError::new("recording", "Wait for a live video frame before recording")
        })?;
        fs::create_dir_all(directory).map_err(io_error)?;
        let encoder = std::env::var_os("WARU_FFMPEG")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let homebrew = PathBuf::from("/opt/homebrew/bin/ffmpeg");
                if homebrew.is_file() {
                    homebrew
                } else {
                    PathBuf::from("ffmpeg")
                }
            });
        let size = format!("{}x{}", first.width, first.height);
        let stderr = File::create(directory.join("video-encoder.log")).map_err(io_error)?;
        let mut child = Command::new(encoder)
            .args([
                "-hide_banner",
                "-loglevel",
                "warning",
                "-nostdin",
                "-n",
                "-f",
                "rawvideo",
                "-pixel_format",
                "bgra",
                "-video_size",
                &size,
                "-framerate",
                "15",
                "-i",
                "pipe:0",
                "-an",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "22",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ])
            .arg(directory.join("evidence.mp4"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr))
            .spawn()
            .map_err(|e| {
                InspectError::new("ffmpeg", format!("Cannot start evidence encoder: {e}"))
            })?;
        let mut pipe = child.stdin.take().unwrap();
        let fd = pipe.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(InspectError::new("ffmpeg", "Cannot configure encoder pipe"));
        }
        let started = Instant::now();
        let cancel = Cancellation::default();
        let worker_cancel = cancel.clone();
        let worker = thread::spawn(move || {
            let mut frames = 0;
            let mut error = None;
            let mut next = started;
            loop {
                if worker_cancel.is_cancelled() {
                    break;
                }
                let state = live
                    .state
                    .lock()
                    .map_err(|_| InspectError::new("recording", "Live state unavailable"))?;
                if let Some(e) = &state.error {
                    error = Some(format!("Video stream failed: {e}"));
                    break;
                }
                let frame = state.frame.clone();
                drop(state);
                let Some(frame) = frame else {
                    error = Some("Live frame unavailable".into());
                    break;
                };
                if frame.width != first.width
                    || frame.height != first.height
                    || frame.rotation != first.rotation
                {
                    error = Some(
                        "Display geometry changed during recording; session video ended".into(),
                    );
                    break;
                }
                if let Err(e) = write_frame(&mut pipe, &frame.bgra, &worker_cancel) {
                    if !worker_cancel.is_cancelled() {
                        error = Some(e.to_string());
                    }
                    break;
                }
                frames += 1;
                next += Duration::from_nanos(1_000_000_000 / 15);
                if let Some(delay) = next.checked_duration_since(Instant::now()) {
                    thread::sleep(delay);
                } else if started.elapsed() > Duration::from_secs(2)
                    && Instant::now().duration_since(next) > Duration::from_secs(2)
                {
                    error = Some("Evidence encoder cannot keep up with the recording clock".into());
                    break;
                }
            }
            drop(pipe);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(status) = child.try_wait().map_err(io_error)? {
                    if !status.success() {
                        error.get_or_insert_with(|| {
                            "Evidence encoder exited unsuccessfully; see video-encoder.log".into()
                        });
                    }
                    break;
                }
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    error = Some("Evidence encoder finalization timed out".into());
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Ok(VideoStats {
                frames,
                duration_ms: frames * 1000 / 15,
                error,
            })
        });
        Ok(Self {
            started,
            cancel,
            worker: Some(worker),
        })
    }
    pub fn finish(mut self) -> Result<VideoStats> {
        self.cancel.cancel();
        self.worker
            .take()
            .unwrap()
            .join()
            .map_err(|_| InspectError::new("recording", "Evidence encoder worker panicked"))?
    }
}
impl Drop for VideoRecorder {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
/// Wakes as soon as the encoder drains its pipe; a fixed sleep per 64 KiB
/// chunk is far too slow for multi-megabyte raw frames at 15 fps.
fn wait_writable(fd: std::os::fd::RawFd) {
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLOUT,
        revents: 0,
    };
    unsafe { libc::poll(&mut poll, 1, 10) };
}
fn io_error(e: std::io::Error) -> InspectError {
    InspectError::new("recording_io", e.to_string())
}
fn write_frame(
    pipe: &mut (impl Write + AsRawFd),
    data: &[u8],
    cancel: &Cancellation,
) -> Result<()> {
    let mut offset = 0;
    let deadline = Instant::now() + Duration::from_secs(2);
    while offset < data.len() {
        // Complete an in-flight frame on stop so the encoder never receives a partial frame.
        if Instant::now() > deadline {
            return Err(InspectError::new("recording", "Encoder pipe stalled"));
        }
        match pipe.write(&data[offset..]) {
            Ok(0) => return Err(InspectError::new("recording", "Encoder closed its input")),
            Ok(n) => offset += n,
            Err(e) if e.kind() == ErrorKind::WouldBlock => wait_writable(pipe.as_raw_fd()),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(io_error(e)),
        }
        if offset == 0 && cancel.is_cancelled() {
            return Err(InspectError::new("cancelled", "Recording stopped"));
        }
    }
    Ok(())
}
