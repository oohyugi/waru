use crate::{Cancellation, InspectError, Result};
use std::{
    ffi::OsString,
    io::{ErrorKind, Read},
    os::fd::AsRawFd,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub fn run(
    executable: &Path,
    args: &[OsString],
    cancel: &Cancellation,
    deadline: Instant,
    limit: usize,
) -> Result<Vec<u8>> {
    if cancel.is_cancelled() {
        return Err(InspectError::new("cancelled", "Operation cancelled"));
    }
    if Instant::now() >= deadline {
        return Err(InspectError::new("timeout", "Command deadline exceeded"));
    }
    let mut child = Command::new(executable)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            InspectError::new(
                "spawn",
                format!("Cannot start {}: {e}", executable.display()),
            )
        })?;
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let nonblocking = |fd| {
        // Owned pipe descriptors remain valid throughout this operation.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            Err(InspectError::new("pipe", "Cannot configure command pipe"))
        } else {
            Ok(())
        }
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let result = (|| {
        nonblocking(stdout.as_raw_fd())?;
        nonblocking(stderr.as_raw_fd())?;
        loop {
            if cancel.is_cancelled() {
                return Err(InspectError::new("cancelled", "Operation cancelled"));
            }
            if Instant::now() >= deadline {
                return Err(InspectError::new("timeout", "Command deadline exceeded"));
            }
            drain(&mut stdout, &mut out, limit)?;
            drain(&mut stderr, &mut err, 64 * 1024)?;
            if let Some(status) = child
                .try_wait()
                .map_err(|e| InspectError::new("process", e.to_string()))?
            {
                drain(&mut stdout, &mut out, limit)?;
                drain(&mut stderr, &mut err, 64 * 1024)?;
                if status.success() {
                    return Ok(out);
                }
                // Device output may contain user data; surface status only, never raw stderr.
                return Err(InspectError::new(
                    "command",
                    format!(
                        "Command exited with {}. Check target connection and tool configuration.",
                        status
                    ),
                ));
            }
            thread::sleep(Duration::from_millis(15));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
fn drain(reader: &mut impl Read, output: &mut Vec<u8>, limit: usize) -> Result<()> {
    let mut buffer = [0; 8192];
    // A finite read budget also lets deadline/cancellation run for continuously writing processes.
    for _ in 0..64 {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                if output.len() + n > limit {
                    return Err(InspectError::new(
                        "output_limit",
                        "Command output exceeded configured limit",
                    ));
                }
                output.extend_from_slice(&buffer[..n]);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(InspectError::new("pipe", e.to_string())),
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timeout_kills_and_reaps_process() {
        let result = run(
            Path::new("/bin/sleep"),
            &["2".into()],
            &Cancellation::default(),
            Instant::now() + Duration::from_millis(40),
            1024,
        );
        assert_eq!(result.unwrap_err().code, "timeout");
    }
    #[test]
    fn output_limit_and_cancel() {
        let cancel = Cancellation::default();
        cancel.cancel();
        assert_eq!(
            run(
                Path::new("/bin/echo"),
                &[],
                &cancel,
                Instant::now() + Duration::from_secs(1),
                1
            )
            .unwrap_err()
            .code,
            "cancelled"
        );
        assert_eq!(
            run(
                Path::new("/bin/echo"),
                &["abc".into()],
                &Cancellation::default(),
                Instant::now() + Duration::from_secs(1),
                1
            )
            .unwrap_err()
            .code,
            "output_limit"
        );
    }
}
