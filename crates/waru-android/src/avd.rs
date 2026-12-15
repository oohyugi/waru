//! SDK-backed AVD management. Only processes launched here are owned by Waru.
use crate::AdbInspector;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::Write,
    net::TcpListener,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use waru_core::{Cancellation, DeviceInspector, InspectError, Result};

fn error(e: impl std::fmt::Display) -> InspectError {
    InspectError::new("emulator_manager", e.to_string())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub system_image: String,
    pub width: u32,
    pub height: u32,
    pub density: u32,
    pub ram_mb: u32,
    pub cores: u32,
    pub heap_mb: u32,
    pub disk_gb: u32,
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            name: "my_phone".into(),
            system_image: format!(
                "system-images;android-36;google_apis_playstore;{}",
                host_abi()
            ),
            width: 720,
            height: 1280,
            density: 320,
            ram_mb: 3072,
            cores: 4,
            heap_mb: 384,
            disk_gb: 6,
        }
    }
}
pub fn host_abi() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64-v8a"
    } else {
        "x86_64"
    }
}
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn valid_avd_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}
fn image_parts(image: &str) -> Result<Vec<&str>> {
    let parts: Vec<_> = image.split(';').collect();
    if parts.len() != 4
        || parts[0] != "system-images"
        || !parts[1].starts_with("android-")
        || !parts.iter().all(|p| valid_name(p))
        || parts[1][8..].parse::<u32>().is_err()
        || parts[3] != host_abi()
    {
        return Err(error(format!(
            "Choose an Android system image for {}",
            host_abi()
        )));
    }
    Ok(parts)
}
impl Profile {
    pub fn avd_name(&self) -> String {
        format!("waru_{}", self.name)
    }
    pub fn validate(&self) -> Result<()> {
        if !valid_name(&self.name) {
            return Err(error("Name: use 1–64 letters, numbers, _ or -"));
        }
        image_parts(&self.system_image)?;
        for (label, value, min, max) in [
            ("Width", self.width, 320, 3840),
            ("Height", self.height, 320, 3840),
            ("Density", self.density, 120, 640),
            ("RAM (MB)", self.ram_mb, 1024, 32768),
            ("CPU cores", self.cores, 1, 16),
            ("Heap (MB)", self.heap_mb, 128, 2048),
            ("Storage (GB)", self.disk_gb, 2, 64),
        ] {
            if !(min..=max).contains(&value) {
                return Err(error(format!("{label}: enter {min}–{max}")));
            }
        }
        if self.heap_mb > self.ram_mb {
            return Err(error("Heap must not exceed RAM"));
        }
        Ok(())
    }
    fn hardware(&self) -> BTreeMap<String, String> {
        [
            ("hw.lcd.width", self.width.to_string()),
            ("hw.lcd.height", self.height.to_string()),
            ("hw.lcd.density", self.density.to_string()),
            ("hw.ramSize", self.ram_mb.to_string()),
            ("hw.cpu.ncore", self.cores.to_string()),
            ("vm.heapSize", self.heap_mb.to_string()),
            ("disk.dataPartition.size", format!("{}G", self.disk_gb)),
            (
                "hw.initialOrientation",
                if self.width > self.height {
                    "landscape"
                } else {
                    "portrait"
                }
                .into(),
            ),
            ("hw.gpu.enabled", "yes".into()),
            ("hw.gpu.mode", "host".into()),
            ("hw.keyboard", "yes".into()),
            ("showDeviceFrame", "no".into()),
            ("skin.name", format!("{}x{}", self.width, self.height)),
            ("skin.path", "_no_skin".into()),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v))
        .collect()
    }
}
#[derive(Clone, Debug)]
pub struct Avd {
    pub name: String,
    pub serial: Option<String>,
    pub profile: Option<Profile>,
}
#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub avds: Vec<Avd>,
    pub profiles: Vec<Profile>,
    pub images: Vec<String>,
    pub devices: Vec<waru_core::Device>,
}

#[derive(Clone)]
pub struct EmulatorManager {
    pub sdk: PathBuf,
    pub avd_home: PathBuf,
    pub data_home: PathBuf,
    pub adb: AdbInspector,
}
impl EmulatorManager {
    pub fn discover(adb: AdbInspector) -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let sdk = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .find(|p| p.is_dir())
            .or_else(|| {
                adb.executable
                    .parent()?
                    .parent()
                    .filter(|p| p.join("emulator").is_dir())
                    .map(Path::to_path_buf)
            })
            .unwrap_or_else(|| home.join("Library/Android/sdk"));
        let avd_home = std::env::var_os("ANDROID_AVD_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("ANDROID_USER_HOME").map(|p| PathBuf::from(p).join("avd")))
            .unwrap_or_else(|| home.join(".android/avd"));
        let data_home = waru_core::project::config_dir().join("emulators");
        Self {
            sdk,
            avd_home,
            data_home,
            adb,
        }
    }
    fn tool(&self, name: &str) -> Result<PathBuf> {
        let path = if name == "emulator" {
            self.sdk.join("emulator/emulator")
        } else {
            let root = self.sdk.join("cmdline-tools");
            let latest = root.join("latest/bin").join(name);
            if latest.is_file() {
                latest
            } else {
                let mut dirs: Vec<_> = fs::read_dir(root)
                    .map_err(error)?
                    .flatten()
                    .map(|e| e.path())
                    .collect();
                dirs.sort();
                dirs.into_iter()
                    .rev()
                    .map(|p| p.join("bin").join(name))
                    .find(|p| p.is_file())
                    .ok_or_else(|| {
                        error("Install Android SDK Command-line Tools in Android Studio")
                    })?
            }
        };
        if !path.is_file() {
            return Err(error(format!(
                "Missing {}. Check Android SDK: {}",
                name,
                self.sdk.display()
            )));
        }
        Ok(path)
    }
    fn command(&self, tool: &str) -> Result<Command> {
        let mut cmd = Command::new(self.tool(tool)?);
        cmd.env("ANDROID_AVD_HOME", &self.avd_home)
            .env("ANDROID_HOME", &self.sdk);
        if std::env::var_os("JAVA_HOME").is_none() {
            let java = Path::new("/Applications/Android Studio.app/Contents/jbr/Contents/Home");
            if java.is_dir() {
                cmd.env("JAVA_HOME", java);
            }
        }
        Ok(cmd)
    }
    fn log(&self, operation: &str) -> Result<(PathBuf, File)> {
        let dir = self.data_home.join("logs");
        fs::create_dir_all(&dir).map_err(error)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = dir.join(format!("{operation}-{stamp}.log"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(error)?;
        Ok((path, file))
    }
    fn run(
        &self,
        tool: &str,
        args: &[&str],
        input: &[u8],
        timeout: Duration,
        cancel: &Cancellation,
    ) -> Result<String> {
        if cancel.is_cancelled() {
            return Err(error("Operation cancelled"));
        }
        let (log, file) = self.log(tool)?;
        let mut cmd = self.command(tool)?;
        cmd.args(args)
            .process_group(0)
            .stdin(Stdio::piped())
            .stderr(file.try_clone().map_err(error)?)
            .stdout(file);
        let mut child = cmd.spawn().map_err(error)?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input);
        }
        let deadline = Instant::now() + timeout;
        loop {
            let status = child.try_wait().map_err(error)?;
            if let Some(status) = status {
                if !status.success() {
                    return Err(error(format!(
                        "{tool} failed ({status}). See {}. For unaccepted licenses, run sdkmanager --licenses in a terminal.",
                        log.display()
                    )));
                }
                return fs::read_to_string(&log).map_err(error);
            }
            if cancel.is_cancelled() || Instant::now() >= deadline {
                // SDK shell scripts may have spawned Java; cancel the whole group.
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err(error(format!(
                    "{tool} cancelled or timed out. See {}",
                    log.display()
                )));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    pub fn installed_images(&self) -> Vec<String> {
        let mut images = vec![];
        let root = self.sdk.join("system-images");
        for api in fs::read_dir(&root).into_iter().flatten().flatten() {
            for kind in fs::read_dir(api.path()).into_iter().flatten().flatten() {
                for abi in fs::read_dir(kind.path()).into_iter().flatten().flatten() {
                    let image = format!(
                        "system-images;{};{};{}",
                        api.file_name().to_string_lossy(),
                        kind.file_name().to_string_lossy(),
                        abi.file_name().to_string_lossy()
                    );
                    if abi.path().join("package.xml").is_file() && image_parts(&image).is_ok() {
                        images.push(image);
                    }
                }
            }
        }
        images.sort();
        images
    }
    pub fn available_images(&self, cancel: &Cancellation) -> Result<Vec<String>> {
        let output = self.run(
            "sdkmanager",
            &["--list", "--channel=0"],
            b"",
            Duration::from_secs(180),
            cancel,
        )?;
        let mut images: Vec<_> = output
            .lines()
            .filter_map(|l| l.split('|').next())
            .map(str::trim)
            .filter(|p| image_parts(p).is_ok())
            .map(str::to_owned)
            .collect();
        images.sort();
        images.dedup();
        Ok(images)
    }
    pub fn install_image(&self, image: &str, cancel: &Cancellation) -> Result<()> {
        image_parts(image)?;
        self.run(
            "sdkmanager",
            &["--install", image],
            b"",
            Duration::from_secs(1800),
            cancel,
        )?;
        if !self.image_path(image)?.join("package.xml").is_file() {
            return Err(error(
                "System image installation is incomplete. Check SDK licenses.",
            ));
        }
        Ok(())
    }
    fn image_path(&self, image: &str) -> Result<PathBuf> {
        Ok(image_parts(image)?
            .into_iter()
            .fold(self.sdk.clone(), |p, part| p.join(part)))
    }
    fn profiles_dir(&self) -> PathBuf {
        self.data_home.join("profiles")
    }
    fn profiles(&self) -> Result<Vec<Profile>> {
        let dir = self.profiles_dir();
        if !dir.exists() {
            return Ok(vec![]);
        }
        let mut profiles = vec![];
        for file in fs::read_dir(dir).map_err(error)? {
            let path = file.map_err(error)?.path();
            if path.extension().is_some_and(|e| e == "json") {
                let profile: Profile =
                    serde_json::from_str(&fs::read_to_string(&path).map_err(error)?)
                        .map_err(error)?;
                profile.validate()?;
                if path.file_stem().and_then(|n| n.to_str()) != Some(&profile.name) {
                    return Err(error("Profile filename does not match its name"));
                }
                profiles.push(profile);
            }
        }
        profiles.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(profiles)
    }
    pub fn inventory(&self, cancel: &Cancellation) -> Result<Inventory> {
        self.tool("emulator")?;
        let profiles = self.profiles()?;
        let mut avds = vec![];
        if self.avd_home.is_dir() {
            for entry in fs::read_dir(&self.avd_home).map_err(error)? {
                let path = entry.map_err(error)?.path();
                if path.extension().is_some_and(|e| e == "ini") {
                    let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    if valid_avd_name(name) {
                        avds.push(Avd {
                            name: name.into(),
                            serial: None,
                            profile: profiles.iter().find(|p| p.avd_name() == name).cloned(),
                        });
                    }
                }
            }
        }
        let devices = self.adb.list_devices(cancel)?;
        for device in &devices {
            if device.serial.starts_with("emulator-") {
                let name = self.adb.device_command(
                    &device.serial,
                    &["emu", "avd", "name"],
                    cancel,
                    Instant::now() + Duration::from_secs(3),
                    4096,
                );
                if let Ok(bytes) = name {
                    let name = String::from_utf8_lossy(&bytes)
                        .lines()
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    if let Some(avd) = avds.iter_mut().find(|a| a.name == name) {
                        avd.serial = Some(device.serial.clone());
                    }
                }
            }
        }
        avds.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Inventory {
            avds,
            profiles,
            images: self.installed_images(),
            devices,
        })
    }
    fn ensure_stopped(&self, name: &str, cancel: &Cancellation) -> Result<()> {
        if !valid_avd_name(name) {
            return Err(error("Invalid AVD name"));
        }
        if self
            .inventory(cancel)?
            .avds
            .iter()
            .any(|a| a.name == name && a.serial.is_some())
        {
            return Err(error("Stop this emulator before changing it"));
        }
        let dir = self.avd_path(name)?;
        if hardware_locked(&dir) {
            return Err(error(
                "AVD is locked by an emulator. Stop it and refresh before continuing.",
            ));
        }
        Ok(())
    }
    fn avd_path(&self, name: &str) -> Result<PathBuf> {
        if !valid_avd_name(name) {
            return Err(error("Invalid AVD name"));
        }
        let ini = self.avd_home.join(format!("{name}.ini"));
        if ini.exists() {
            let values = parse_ini(&fs::read_to_string(ini).map_err(error)?);
            if let Some(path) = values.get("path") {
                return Ok(PathBuf::from(path));
            }
        }
        Ok(self.avd_home.join(format!("{name}.avd")))
    }
    pub fn save_profile(
        &self,
        profile: &Profile,
        editing: bool,
        cancel: &Cancellation,
    ) -> Result<()> {
        profile.validate()?;
        let name = profile.avd_name();
        self.ensure_stopped(&name, cancel)?;
        let saved = self.profiles_dir().join(format!("{}.json", profile.name));
        let ini = self.avd_home.join(format!("{name}.ini"));
        if editing {
            let old: Profile =
                serde_json::from_str(&fs::read_to_string(&saved).map_err(error)?).map_err(error)?;
            if old.system_image != profile.system_image || old.disk_gb != profile.disk_gb {
                return Err(error(
                    "Changing system image or storage requires a new profile name",
                ));
            }
        } else if saved.exists() || ini.exists() {
            return Err(error(
                "This name already exists. Edit its profile or choose a new name.",
            ));
        }
        if !self
            .image_path(&profile.system_image)?
            .join("package.xml")
            .is_file()
        {
            return Err(error("Install the selected system image first"));
        }
        if !ini.exists() {
            fs::create_dir_all(&self.avd_home).map_err(error)?;
            self.run(
                "avdmanager",
                &[
                    "create",
                    "avd",
                    "--name",
                    &name,
                    "--package",
                    &profile.system_image,
                ],
                b"no\n",
                Duration::from_secs(90),
                cancel,
            )?;
        }
        let config = self.avd_path(&name)?.join("config.ini");
        let mut values = parse_ini(&fs::read_to_string(&config).map_err(error)?);
        values.extend(profile.hardware());
        let text = values
            .into_iter()
            .map(|(k, v)| format!("{k}={v}\n"))
            .collect::<String>();
        atomic_write(&config, &text)?;
        fs::create_dir_all(self.profiles_dir()).map_err(error)?;
        atomic_write(
            &saved,
            &serde_json::to_string_pretty(profile).map_err(error)?,
        )
    }
    pub fn delete(&self, name: &str, cancel: &Cancellation) -> Result<()> {
        self.ensure_stopped(name, cancel)?;
        self.run(
            "avdmanager",
            &["delete", "avd", "--name", name],
            b"",
            Duration::from_secs(30),
            cancel,
        )?;
        if let Some(profile) = self.profiles()?.iter().find(|p| p.avd_name() == name) {
            fs::remove_file(self.profiles_dir().join(format!("{}.json", profile.name)))
                .map_err(error)?;
        }
        Ok(())
    }
    pub fn stop(&self, name: &str, serial: &str, cancel: &Cancellation) -> Result<()> {
        let inv = self.inventory(cancel)?;
        if !inv
            .avds
            .iter()
            .any(|a| a.name == name && a.serial.as_deref() == Some(serial))
        {
            return Err(error("Emulator changed. Refresh the list first."));
        }
        self.adb.device_command(
            serial,
            &["emu", "kill"],
            cancel,
            Instant::now() + Duration::from_secs(5),
            4096,
        )?;
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if !self
                .adb
                .list_devices(cancel)?
                .iter()
                .any(|d| d.serial == serial)
            {
                return Ok(());
            }
            if cancel.is_cancelled() {
                return Err(error("Stop cancelled"));
            }
            thread::sleep(Duration::from_millis(250));
        }
        Err(error(
            "Emulator has not stopped yet. Refresh before trying again.",
        ))
    }
    pub fn start(&self, name: &str, cancel: &Cancellation) -> Result<RunningEmulator> {
        self.ensure_stopped(name, cancel)?;
        if !self.avd_home.join(format!("{name}.ini")).is_file() {
            return Err(error("AVD does not exist"));
        }
        let mut port = None;
        for n in (5554..5680).step_by(2) {
            if let (Ok(_a), Ok(_b)) = (
                TcpListener::bind(("127.0.0.1", n)),
                TcpListener::bind(("127.0.0.1", n + 1)),
            ) {
                port = Some(n);
                break;
            }
        }
        let port = port.ok_or_else(|| error("No free emulator port"))?;
        let (log, file) = self.log("boot")?;
        let mut cmd = self.command("emulator")?;
        cmd.args(launch_args(name, port))
            .stdin(Stdio::null())
            .stderr(file.try_clone().map_err(error)?)
            .stdout(file);
        let child = cmd.spawn().map_err(error)?;
        let mut running = RunningEmulator {
            child,
            name: name.into(),
            serial: format!("emulator-{port}"),
            log,
            adb: self.adb.clone(),
        };
        let deadline = Instant::now() + Duration::from_secs(240);
        loop {
            if let Some(status) = running.child.try_wait().map_err(error)? {
                return Err(error(format!(
                    "Emulator exited ({status}). See {}",
                    running.log.display()
                )));
            }
            if cancel.is_cancelled() || Instant::now() >= deadline {
                return Err(error(format!(
                    "Boot cancelled or timed out. See {}",
                    running.log.display()
                )));
            }
            let ready = self.adb.device_command(
                &running.serial,
                &["shell", "getprop", "sys.boot_completed"],
                cancel,
                Instant::now() + Duration::from_secs(2),
                4096,
            );
            if ready.is_ok_and(|b| String::from_utf8_lossy(&b).trim() == "1") {
                return Ok(running);
            }
            thread::sleep(Duration::from_millis(300));
        }
    }
}
fn parse_ini(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().into(), v.trim().into()))
        .collect()
}
fn hardware_locked(dir: &Path) -> bool {
    let lock = dir.join("hardware-qemu.ini.lock");
    if !lock.exists() {
        return false;
    }
    let Ok(text) = fs::read_to_string(lock) else {
        return true;
    };
    let Ok(pid) = text
        .trim_matches(|c: char| c == '\0' || c.is_whitespace())
        .parse::<i32>()
    else {
        return true;
    };
    if pid <= 0 {
        return true;
    }
    // Signal 0 checks liveness without sending a signal to another process.
    unsafe {
        libc::kill(pid, 0) == 0
            || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
}
fn atomic_write(path: &Path, text: &str) -> Result<()> {
    let temp = path.with_extension("waru-tmp");
    fs::write(&temp, text).map_err(error)?;
    fs::rename(temp, path).map_err(error)
}
fn launch_args(name: &str, port: u16) -> Vec<String> {
    [
        "-avd".into(),
        name.into(),
        "-port".into(),
        port.to_string(),
        "-no-window".into(),
        "-no-audio".into(),
        "-no-boot-anim".into(),
        "-no-snapshot-load".into(),
        "-no-snapshot-save".into(),
    ]
    .into()
}
pub struct RunningEmulator {
    child: Child,
    adb: AdbInspector,
    pub name: String,
    pub serial: String,
    pub log: PathBuf,
}
impl Drop for RunningEmulator {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.adb.device_command(
                &self.serial,
                &["emu", "kill"],
                &Cancellation::default(),
                Instant::now() + Duration::from_secs(2),
                4096,
            );
            let deadline = Instant::now() + Duration::from_secs(2);
            while self.child.try_wait().ok().flatten().is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(50));
            }
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
            }
        }
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_paths_wrong_abi_and_invalid_hardware() {
        let mut p = Profile::default();
        p.validate().unwrap();
        p.name = "../other".into();
        assert!(p.validate().is_err());
        p.name = "phone".into();
        p.width = 0;
        assert!(p.validate().is_err());
        p.width = 720;
        p.system_image = "system-images;android-36;../escape;arm64-v8a".into();
        assert!(p.validate().is_err());
        let wrong = if host_abi() == "x86_64" {
            "arm64-v8a"
        } else {
            "x86_64"
        };
        p.system_image = format!("system-images;android-36;google_apis;{wrong}");
        assert!(p.validate().is_err());
    }
    #[test]
    fn distinguishes_live_and_stale_avd_locks() {
        let root = std::env::temp_dir().join(format!("waru-lock-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let lock = root.join("hardware-qemu.ini.lock");
        fs::write(&lock, format!("{}\0", std::process::id())).unwrap();
        assert!(hardware_locked(&root));
        fs::write(&lock, "2147483647\0").unwrap();
        assert!(!hardware_locked(&root));
        fs::write(&lock, "unknown").unwrap();
        assert!(hardware_locked(&root));
        assert!(valid_avd_name("Pixel_9.API_36"));
        assert!(!valid_avd_name("../other"));
        assert!(valid_avd_name(
            &Profile {
                name: "a".repeat(64),
                ..Profile::default()
            }
            .avd_name()
        ));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn launches_without_window_or_userdata_wipe() {
        let args = launch_args("waru_phone", 5558);
        assert!(args.iter().any(|a| a == "-no-window"));
        assert!(!args.iter().any(|a| a == "-wipe-data"));
        assert_eq!(&args[..4], ["-avd", "waru_phone", "-port", "5558"]);
    }
    #[test]
    fn hardware_preserves_unrelated_configuration() {
        let mut config = parse_ini(
            "image.sysdir.1=system-images/android-36/google_apis/arm64-v8a/\nhw.lcd.width=100\n",
        );
        let p = Profile {
            width: 1920,
            height: 1200,
            ..Profile::default()
        };
        config.extend(p.hardware());
        assert_eq!(config["hw.lcd.width"], "1920");
        assert_eq!(config["hw.initialOrientation"], "landscape");
        assert!(config.contains_key("image.sysdir.1"));
    }

    #[test]
    #[ignore = "Requires Android SDK, hardware acceleration and a local ADB server"]
    fn real_headless_lifecycle_and_live_stream() {
        let root = std::env::temp_dir().join(format!("waru-avd-smoke-{}", std::process::id()));
        let mut manager = EmulatorManager::discover(AdbInspector::discover());
        manager.avd_home = root.join("avd");
        manager.data_home = root.join("data");
        let cancel = Cancellation::default();
        let images = manager.installed_images();
        let mut profile = Profile {
            name: "headless_smoke".into(),
            ..Profile::default()
        };
        if !images.contains(&profile.system_image) {
            profile.system_image = images
                .last()
                .expect("Install a host-compatible system image")
                .clone();
        }
        eprintln!(
            "AVD smoke: temporary files {} · {}",
            root.display(),
            profile.system_image
        );
        manager.save_profile(&profile, false, &cancel).unwrap();
        assert!(
            manager.save_profile(&profile, false, &cancel).is_err(),
            "Never overwrite existing AVDs"
        );
        profile.ram_mb = 2048;
        manager.save_profile(&profile, true, &cancel).unwrap();
        assert_eq!(
            parse_ini(
                &fs::read_to_string(
                    manager
                        .avd_path(&profile.avd_name())
                        .unwrap()
                        .join("config.ini")
                )
                .unwrap()
            )["hw.ramSize"],
            "2048"
        );
        let running = manager.start(&profile.avd_name(), &cancel).unwrap();
        eprintln!(
            "AVD smoke: booted {} · log {}",
            running.serial,
            running.log.display()
        );
        assert!(
            manager.delete(&profile.avd_name(), &cancel).is_err(),
            "Cannot delete running emulator"
        );
        assert!(
            manager.save_profile(&profile, true, &cancel).is_err(),
            "Cannot edit running emulator"
        );
        let live = manager.adb.start_live(&running.serial).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(frame) = live.latest() {
                assert!(frame.width > 0 && frame.height > 0);
                eprintln!(
                    "AVD smoke: native gRPC frame {}x{} · rotation {}",
                    frame.width, frame.height, frame.rotation
                );
                break;
            }
            let error = live.state.lock().unwrap().error.clone();
            assert!(error.is_none(), "Live stream failed: {error:?}");
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for headless Live frame"
            );
            thread::sleep(Duration::from_millis(100));
        }
        live.send(crate::emulator::Input::Key("Home".into()))
            .unwrap();
        thread::sleep(Duration::from_millis(500));
        assert!(live.state.lock().unwrap().input_error.is_none());
        live.stop();
        manager
            .stop(&profile.avd_name(), &running.serial, &cancel)
            .unwrap();
        drop(running);
        profile.width = 1200;
        profile.height = 800;
        manager.save_profile(&profile, true, &cancel).unwrap();
        let running = manager.start(&profile.avd_name(), &cancel).unwrap();
        let serial = running.serial.clone();
        let live = manager.adb.start_live(&serial).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(frame) = live.latest() {
                assert_eq!(
                    (frame.native_width, frame.native_height, frame.rotation),
                    (1200, 800, 0),
                    "Natural landscape must support existing input and recorder"
                );
                eprintln!(
                    "AVD smoke: custom landscape {}x{} · rotation {}",
                    frame.native_width, frame.native_height, frame.rotation
                );
                break;
            }
            assert!(Instant::now() < deadline, "No landscape frame");
            assert!(live.state.lock().unwrap().error.is_none());
            thread::sleep(Duration::from_millis(100));
        }
        live.stop();
        drop(running);
        let deadline = Instant::now() + Duration::from_secs(10);
        while manager
            .adb
            .list_devices(&cancel)
            .unwrap()
            .iter()
            .any(|d| d.serial == serial)
        {
            assert!(
                Instant::now() < deadline,
                "Owned process must stop when dropped"
            );
            thread::sleep(Duration::from_millis(100));
        }
        manager.delete(&profile.avd_name(), &cancel).unwrap();
        assert!(manager.inventory(&cancel).unwrap().avds.is_empty());
        assert!(manager.profiles().unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
        eprintln!(
            "AVD SMOKE PASS: create, edit, headless boot, Live frame, input, stop, delete; temporary AVD removed"
        );
    }
}
