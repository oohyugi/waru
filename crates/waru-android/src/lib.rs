pub mod automation;
pub mod avd;
pub mod emulator;
mod helper;
mod hierarchy;
mod process;
pub mod recording;
pub use hierarchy::{parse_bounds, parse_hierarchy};
use std::{
    ffi::OsString,
    io::Cursor,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use waru_core::*;

#[derive(Clone)]
pub struct AdbInspector {
    pub executable: PathBuf,
    /// Persistent hierarchy helpers, shared by clones of this inspector.
    helpers: Arc<helper::Helpers>,
}
impl AdbInspector {
    pub fn discover() -> Self {
        let explicit = std::env::var_os("WARU_ADB").map(PathBuf::from);
        let sdk = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|p| PathBuf::from(p).join("platform-tools/adb"))
            .find(|p| p.is_file());
        let mac = std::env::var_os("HOME")
            .map(|p| PathBuf::from(p).join("Library/Android/sdk/platform-tools/adb"))
            .filter(|p| p.is_file());
        Self {
            executable: explicit
                .or(sdk)
                .or(mac)
                .unwrap_or_else(|| PathBuf::from("adb")),
            helpers: Arc::default(),
        }
    }
    pub fn emulator_name(&self, serial: &str, cancel: &Cancellation) -> Result<String> {
        if !serial.starts_with("emulator-") {
            return Err(InspectError::new(
                "device",
                "Target is not an Android emulator",
            ));
        }
        let bytes = self.device_command(
            serial,
            &["emu", "avd", "name"],
            cancel,
            Instant::now() + Duration::from_secs(5),
            4096,
        )?;
        String::from_utf8_lossy(&bytes)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && *line != "OK" && !line.starts_with("KO:"))
            .map(str::to_string)
            .ok_or_else(|| InspectError::new("device", "Emulator name is unavailable"))
    }
    pub fn shutdown_emulator(&self, serial: &str, cancel: &Cancellation) -> Result<()> {
        if !serial
            .strip_prefix("emulator-")
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
        {
            return Err(InspectError::new(
                "device",
                "Only Android emulators can be stopped",
            ));
        }
        self.device_command(
            serial,
            &["emu", "kill"],
            cancel,
            Instant::now() + Duration::from_secs(5),
            4096,
        )?;
        let deadline = Instant::now() + Duration::from_secs(25);
        while Instant::now() < deadline {
            if !self
                .list_devices(cancel)?
                .iter()
                .any(|d| d.serial == serial)
            {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(InspectError::new(
            "timeout",
            "Android emulator did not stop; target switch cancelled",
        ))
    }
    fn run(
        &self,
        args: Vec<OsString>,
        cancel: &Cancellation,
        deadline: Instant,
        limit: usize,
    ) -> Result<Vec<u8>> {
        process::run(&self.executable, &args, cancel, deadline, limit)
    }
    fn device_command(
        &self,
        serial: &str,
        args: &[&str],
        cancel: &Cancellation,
        deadline: Instant,
        limit: usize,
    ) -> Result<Vec<u8>> {
        let mut argv = vec!["-s".into(), serial.into()];
        argv.extend(args.iter().map(OsString::from));
        self.run(argv, cancel, deadline, limit).map_err(|error| {
            let operation = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
            InspectError::new(error.code, format!("{operation}: {}", error.message))
        })
    }
    /// Dumps through the persistent helper. Starting it runs on its own thread with
    /// its own time limit, so a caller that gives up (screen changed, deadline) never
    /// throws away a connection that is almost ready.
    fn helper_hierarchy(
        &self,
        serial: &str,
        cancel: &Cancellation,
        overall: Instant,
    ) -> Result<Vec<u8>> {
        let shared = self.helpers.slot(serial);
        let mut restarted = false;
        loop {
            let mut slot = helper::lock(&shared, cancel, overall)?;
            if let Some(error) = slot.backing_off() {
                return Err(error);
            }
            match &mut *slot {
                helper::Slot::Idle => {
                    *slot = helper::Slot::Starting;
                    drop(slot);
                    self.start_helper_async(serial, shared.clone());
                }
                helper::Slot::Starting | helper::Slot::Unavailable { .. } => {
                    drop(slot);
                    if cancel.is_cancelled() {
                        return Err(InspectError::new("cancelled", "Operation cancelled"));
                    }
                    if Instant::now() >= overall {
                        return Err(InspectError::new("timeout", "Helper still starting"));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                helper::Slot::Ready(session) => match session.dump(cancel, overall) {
                    Ok(xml) => return Ok(xml),
                    // The session stays: a late reply is discarded by the next request,
                    // and the helper exits by itself if a dump really hangs.
                    Err(e) if matches!(e.code, "cancelled" | "timeout" | "hierarchy") => {
                        return Err(e);
                    }
                    Err(e) => {
                        // Dropping the session closes waru's adb client; the helper exits.
                        // It may simply have exited after its idle timeout: one restart.
                        *slot = helper::Slot::Idle;
                        if e.code != "helper_gone" || restarted {
                            return Err(e);
                        }
                        restarted = true;
                    }
                },
            }
        }
    }
    fn start_helper_async(&self, serial: &str, shared: Arc<std::sync::Mutex<helper::Slot>>) {
        let this = self.clone();
        let serial = serial.to_owned();
        std::thread::spawn(move || {
            let started = Instant::now();
            let result = this.start_helper(&serial, started + helper::START_TIMEOUT);
            let mut slot = shared.lock().unwrap_or_else(|e| e.into_inner());
            match result {
                Ok(session) => {
                    eprintln!(
                        "[waru] hierarchy helper connected in {:.1}s",
                        started.elapsed().as_secs_f32()
                    );
                    *slot = helper::Slot::Ready(session);
                }
                Err(e) => {
                    eprintln!("[waru] hierarchy helper did not start: {e}");
                    slot.mark_unavailable(&e);
                }
            }
        });
    }
    /// Apps the device's launcher shows, as `(package, label)` sorted by label.
    /// Runs the helper once in `apps` mode, so it works while the hierarchy helper
    /// holds the UiAutomation connection.
    pub fn launchable_apps(&self, serial: &str) -> Result<Vec<(String, String)>> {
        let deadline = Instant::now() + Duration::from_secs(20);
        self.install_helper(serial, deadline)?;
        let out = self.device_command(
            serial,
            &[
                "shell",
                &format!(
                    "CLASSPATH={} app_process /system/bin {} apps",
                    helper::device_path(),
                    helper::MAIN_CLASS
                ),
            ],
            &Cancellation::default(),
            deadline,
            1024 * 1024,
        )?;
        parse_apps(&String::from_utf8_lossy(&out))
    }
    /// Installs the helper jar if this exact build is not on the device yet, then
    /// starts it.
    fn start_helper(&self, serial: &str, start_deadline: Instant) -> Result<helper::Session> {
        self.install_helper(serial, start_deadline)?;
        helper::Session::spawn(
            helper::launch_command(&self.executable, serial),
            start_deadline,
        )
    }
    /// Installs (or reinstalls, keeping its data) an `.apk` on `serial`.
    pub fn install_apk(
        &self,
        serial: &str,
        apk: &std::path::Path,
        cancel: &Cancellation,
    ) -> Result<()> {
        if !apk.is_file()
            || apk
                .extension()
                .is_none_or(|e| !e.eq_ignore_ascii_case("apk"))
        {
            return Err(InspectError::new(
                "install",
                format!("{} is not an .apk file", apk.display()),
            ));
        }
        let out = self.device_command(
            serial,
            &["install", "-r", &apk.to_string_lossy()],
            cancel,
            Instant::now() + Duration::from_secs(300),
            64 * 1024,
        )?;
        let text = String::from_utf8_lossy(&out);
        if text.contains("Success") {
            Ok(())
        } else {
            Err(InspectError::new(
                "install",
                format!("adb install {}: {}", apk.display(), text.trim()),
            ))
        }
    }
    fn install_helper(&self, serial: &str, start_deadline: Instant) -> Result<()> {
        let none = Cancellation::default();
        let path = helper::device_path();
        let present = self.device_command(
            serial,
            &["shell", &format!("test -f {path} && echo present || true")],
            &none,
            start_deadline,
            1024,
        )?;
        if !present.starts_with(b"present") {
            let local = helper::host_copy()?;
            let part = format!("{path}.part");
            let pushed = self
                .device_command(
                    serial,
                    &["push", &local.to_string_lossy(), &part],
                    &none,
                    start_deadline,
                    64 * 1024,
                )
                .and_then(|_| {
                    self.device_command(
                        serial,
                        &["shell", &format!("mv {part} {path}")],
                        &none,
                        start_deadline,
                        1024,
                    )
                });
            let _ = std::fs::remove_file(&local);
            pushed?;
        }
        Ok(())
    }
    /// One-shot `uiautomator dump`: a new app_process and UiAutomation connection
    /// per call. Used when the helper cannot be installed or connected.
    fn dump_hierarchy(
        &self,
        serial: &str,
        cancel: &Cancellation,
        overall: Instant,
    ) -> Result<Hierarchy> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let path = format!(
            "/data/local/tmp/waru-{}-{}.xml",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let pid_file = format!("{path}.pid");
        let result = (|| {
            // The shell records its PID and then becomes uiautomator, so a stuck dump
            // can be stopped without touching other uiautomator users (app_process
            // renames itself, so its command line cannot be matched).
            let dump = format!("echo $$ > {pid_file}; exec uiautomator dump {path}");
            if let Err(error) = self.device_command(
                serial,
                &["shell", &dump],
                cancel,
                deadline(overall, 20),
                64 * 1024,
            ) {
                // Stopping adb on the host leaves the dump running on the device,
                // where it keeps loading system_server. Only an interrupted dump is
                // killed: after a normal failure its PID may already be reused.
                if matches!(error.code, "timeout" | "cancelled") {
                    let _ = self.device_command(
                        serial,
                        &["shell", &format!("kill $(cat {pid_file}) 2>/dev/null")],
                        &Cancellation::default(),
                        Instant::now() + Duration::from_secs(2),
                        64 * 1024,
                    );
                }
                return Err(error);
            }
            let xml = self.device_command(
                serial,
                &["exec-out", "cat", &path],
                cancel,
                deadline(overall, 5),
                16 * 1024 * 1024,
            )?;
            parse_hierarchy(&xml)
        })();
        // Cleanup is independent of user cancellation and has a small, bounded grace period.
        let _ = self.device_command(
            serial,
            &["shell", "rm", "-f", &path, &pid_file],
            &Cancellation::default(),
            Instant::now() + Duration::from_secs(2),
            64 * 1024,
        );
        result
    }
}
fn deadline(overall: Instant, seconds: u64) -> Instant {
    overall.min(Instant::now() + Duration::from_secs(seconds))
}
/// Parses the helper's `apps` reply: `OK <bytes>` then `package<TAB>label` lines.
fn parse_apps(output: &str) -> Result<Vec<(String, String)>> {
    let mut lines = output.lines();
    match lines.next() {
        Some(first) if first.starts_with("OK ") => {}
        other => {
            return Err(InspectError::new(
                "apps",
                format!("Cannot list apps: {}", other.unwrap_or("no reply")),
            ));
        }
    }
    let mut apps: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once('\t'))
        .map(|(p, l)| (p.trim().to_string(), l.trim().to_string()))
        .filter(|(p, _)| !p.is_empty())
        .collect();
    apps.sort_by_key(|(p, l)| (l.to_lowercase(), p.clone()));
    Ok(apps)
}

pub fn parse_devices(output: &str) -> Vec<Device> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let serial = fields.next()?;
            let state = fields.next()?;
            if line.starts_with("List ") || line.starts_with('*') {
                return None;
            }
            let model = fields
                .find_map(|s| s.strip_prefix("model:"))
                .unwrap_or(serial)
                .replace('_', " ");
            Some(Device {
                serial: serial.into(),
                model,
                state: match state {
                    "device" => ConnectionState::Ready,
                    "offline" => ConnectionState::Offline,
                    "unauthorized" => ConnectionState::Unauthorized,
                    s => ConnectionState::Other(s.into()),
                },
            })
        })
        .collect()
}
impl DeviceInspector for AdbInspector {
    fn list_devices(&self, cancel: &Cancellation) -> Result<Vec<Device>> {
        let bytes = self.run(
            vec!["devices".into(), "-l".into()],
            cancel,
            Instant::now() + Duration::from_secs(5),
            1024 * 1024,
        )?;
        Ok(parse_devices(&String::from_utf8_lossy(&bytes)))
    }
    fn screenshot(
        &self,
        serial: &str,
        cancel: &Cancellation,
        overall: Instant,
    ) -> Result<Screenshot> {
        let png = self.device_command(
            serial,
            &["exec-out", "screencap", "-p"],
            cancel,
            deadline(overall, 10),
            32 * 1024 * 1024,
        )?;
        decode_png(&png)
    }
    fn hierarchy(
        &self,
        serial: &str,
        cancel: &Cancellation,
        overall: Instant,
    ) -> Result<Hierarchy> {
        if helper::enabled() {
            match self.helper_hierarchy(serial, cancel, overall) {
                Ok(xml) => return parse_hierarchy(&xml),
                // Cancelled, out of time, or the screen had no root: the one-shot dump
                // would fare no better.
                Err(e) if matches!(e.code, "cancelled" | "timeout" | "hierarchy") => {
                    return Err(e);
                }
                Err(e) if e.code == "helper_backoff" => {}
                Err(e) => {
                    eprintln!("[waru] hierarchy helper unavailable, using uiautomator dump: {e}")
                }
            }
        }
        self.dump_hierarchy(serial, cancel, overall)
    }
}
pub fn decode_png(png: &[u8]) -> Result<Screenshot> {
    let fail = |_| {
        InspectError::new(
            "screenshot",
            "Invalid PNG or image allocation limit exceeded",
        )
    };
    let (width, height) =
        image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png)
            .into_dimensions()
            .map_err(fail)?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 16_777_216 {
        return Err(InspectError::new(
            "screenshot_limit",
            "Screenshot exceeds 16 megapixels",
        ));
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(fail)?.to_rgba8();
    Ok(Screenshot {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
}

pub fn fixture() -> Result<(Screenshot, Hierarchy)> {
    let hierarchy = parse_hierarchy(include_bytes!("../../../fixtures/android/demo.xml"))?;
    let mut image = image::RgbaImage::from_pixel(360, 720, image::Rgba([245, 247, 250, 255]));
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        if y < 110 {
            *pixel = image::Rgba([25, 42, 47, 255]);
        }
        if (24..336).contains(&x) && (140..235).contains(&y) {
            *pixel = image::Rgba([218, 232, 223, 255]);
        }
        if (24..174).contains(&x) && (275..325).contains(&y) {
            *pixel = image::Rgba([51, 112, 86, 255]);
        }
        if (186..336).contains(&x) && (275..325).contains(&y) {
            *pixel = image::Rgba([223, 228, 232, 255]);
        }
        if (24..336).contains(&x) && ((365..445).contains(&y) || (465..545).contains(&y)) {
            *pixel = image::Rgba([255, 255, 255, 255]);
        }
    }
    Ok((
        Screenshot {
            width: 360,
            height: 720,
            rgba: image.into_raw(),
        },
        hierarchy,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn apps_reply_is_sorted_by_label() {
        let apps = parse_apps(
            "OK 40\nid.app\t[Profile] Sample\ncom.android.settings\tSettings\ncom.a\tchrome\n",
        )
        .unwrap();
        assert_eq!(
            apps.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(),
            ["[Profile] Sample", "chrome", "Settings"]
        );
        assert!(parse_apps("ERR boom\n").is_err());
    }
    #[test]
    fn device_states_and_model() {
        let d = parse_devices(
            "List of devices attached\nemulator-5554 device product:sdk model:Pixel_9\na unauthorized\nb offline\n",
        );
        assert_eq!(d.len(), 3);
        assert_eq!(d[0].model, "Pixel 9");
        assert_eq!(d[1].state, ConnectionState::Unauthorized);
    }
    /// An adb stand-in: `shell -T` acts as the helper after `start` seconds (or fails),
    /// every other command succeeds. Each helper start is appended to `starts`.
    fn fake_adb(name: &str, start: &str, ready: &str) -> (AdbInspector, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("waru-fake-adb-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let starts = dir.join("starts");
        let _ = std::fs::remove_file(&starts);
        let script = dir.join("adb");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nif [ \"$4\" = -T ]; then echo x >> '{}'; sleep {start}; echo '{ready}'; \
                 while read r; do printf 'OK 25\\n<hierarchy rotation=\"0\"/>'; done; fi\nexit 0\n",
                starts.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut adb = AdbInspector::discover();
        adb.executable = script;
        (adb, starts)
    }
    #[test]
    fn slow_helper_start_survives_caller_timeout() {
        let (adb, starts) = fake_adb("slow", "0.4", "READY 1 36");
        let none = Cancellation::default();
        let short = Instant::now() + Duration::from_millis(100);
        assert_eq!(
            adb.helper_hierarchy("x", &none, short).unwrap_err().code,
            "timeout"
        );
        let xml = adb
            .helper_hierarchy("x", &none, Instant::now() + Duration::from_secs(3))
            .unwrap();
        assert_eq!(parse_hierarchy(&xml).unwrap().rotation, Some(0));
        adb.helper_hierarchy("x", &none, Instant::now() + Duration::from_secs(3))
            .unwrap();
        assert_eq!(std::fs::read_to_string(&starts).unwrap().lines().count(), 1);
        let _ = std::fs::remove_dir_all(starts.parent().unwrap());
    }
    #[test]
    fn failed_helper_start_backs_off() {
        let (adb, starts) = fake_adb("fail", "0", "ERR connect: already registered");
        let none = Cancellation::default();
        let soon = || Instant::now() + Duration::from_secs(3);
        assert_eq!(
            adb.helper_hierarchy("x", &none, soon()).unwrap_err().code,
            "helper_backoff"
        );
        assert_eq!(
            adb.helper_hierarchy("x", &none, soon()).unwrap_err().code,
            "helper_backoff"
        );
        assert_eq!(std::fs::read_to_string(&starts).unwrap().lines().count(), 1);
        let _ = std::fs::remove_dir_all(starts.parent().unwrap());
    }
    #[test]
    fn helper_start_timeout_does_not_fall_back() {
        let mut slot = helper::Slot::default();
        slot.mark_unavailable(&InspectError::new("timeout", "slow"));
        assert_eq!(slot.backing_off().unwrap().code, "timeout");
        slot.mark_unavailable(&InspectError::new("helper_start", "rejected"));
        assert_eq!(slot.backing_off().unwrap().code, "helper_backoff");
    }
    #[test]
    fn invalid_png_rejected() {
        assert!(decode_png(b"not png").is_err());
    }
}
