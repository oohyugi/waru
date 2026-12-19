//! Android devices (adb) and iOS Simulators behind one [`DeviceInspector`],
//! shared by the desktop app and the CLI.
use std::{sync::Arc, time::Instant};
use waru_android::{AdbInspector, automation::AndroidDriver};
use waru_core::{feature::Platform, live::LiveHandle, replay::AppDriver, *};
use waru_ios::{IosDriver, IosInspector, is_ios};
#[derive(Clone)]
pub struct Devices {
    pub android: AdbInspector,
    pub ios: IosInspector,
}
impl Devices {
    /// adb and the iOS Simulator tools, found on this machine.
    pub fn discover() -> Self {
        Self::new(AdbInspector::discover())
    }
    pub fn new(android: AdbInspector) -> Self {
        Self {
            android,
            ios: IosInspector::discover(),
        }
    }
    pub fn platform(serial: &str) -> Platform {
        if is_ios(serial) {
            Platform::Ios
        } else {
            Platform::Android
        }
    }
    pub fn stop_other_targets(&self, keep: Option<&str>, cancel: &Cancellation) -> Result<()> {
        match self.android.list_devices(cancel) {
            Ok(devices) => {
                for d in devices {
                    if d.serial.starts_with("emulator-") && keep != Some(d.serial.as_str()) {
                        self.android.shutdown_emulator(&d.serial, cancel)?;
                    }
                }
            }
            Err(e) if e.code == "spawn" => {}
            Err(e) => return Err(e),
        }
        for d in self.ios.inventory(cancel)?.devices {
            if d.booted && keep != Some(d.serial.as_str()) {
                self.ios.shutdown(&d.serial, cancel)?;
            }
        }
        Ok(())
    }
    pub fn app_driver(&self, serial: &str) -> Arc<dyn AppDriver> {
        if is_ios(serial) {
            Arc::new(IosDriver {
                inspector: self.ios.clone(),
                serial: serial.into(),
            })
        } else {
            Arc::new(AndroidDriver {
                adb: self.android.clone(),
                serial: serial.into(),
            })
        }
    }
    pub fn launchable_apps(&self, serial: &str) -> Result<Vec<(String, String)>> {
        if is_ios(serial) {
            self.ios.launchable_apps(serial)
        } else {
            self.android.launchable_apps(serial)
        }
    }
    pub fn start_live(&self, serial: &str) -> Result<LiveHandle> {
        if is_ios(serial) {
            self.ios.start_live(serial)
        } else {
            self.android.start_live(serial)
        }
    }
}
/// One target `waru devices` lists: a connected device, an Android Virtual
/// Device or an iOS Simulator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub platform: Platform,
    /// `emulator`, `device` (connected over adb) or `simulator`.
    pub kind: &'static str,
    /// The AVD's or simulator's name, or the device's model.
    pub name: String,
    /// Set while it runs (adb serial, `ios:<UDID>`); a stopped simulator has
    /// its `ios:<UDID>` too.
    pub serial: Option<String>,
    /// The iOS runtime (`iOS 18.2`), empty otherwise.
    pub runtime: String,
    pub running: bool,
}
/// A target `--boot` started (or found running). When this is dropped, a
/// target it started is stopped again; one that was already running is left.
pub struct Booted {
    pub serial: String,
    pub name: String,
    pub started: bool,
    emulator: Option<waru_android::avd::RunningEmulator>,
    ios: Option<IosInspector>,
}
impl Drop for Booted {
    fn drop(&mut self) {
        // Dropping a started emulator stops it.
        self.emulator.take();
        if self.started
            && let Some(ios) = &self.ios
        {
            let _ = ios.shutdown(&self.serial, &Cancellation::default());
        }
    }
}

impl Devices {
    /// Connected devices, Android Virtual Devices and iOS Simulators. A tool
    /// that is missing (no Android SDK, no Xcode) leaves its part out.
    pub fn targets(&self, cancel: &Cancellation) -> Vec<Target> {
        let mut out = vec![];
        let manager = waru_android::avd::EmulatorManager::discover(self.android.clone());
        let avds = manager
            .inventory(cancel)
            .map(|i| i.avds)
            .unwrap_or_default();
        let running: Vec<Device> = self.android.list_devices(cancel).unwrap_or_default();
        for avd in &avds {
            out.push(Target {
                platform: Platform::Android,
                kind: "emulator",
                name: avd.name.clone(),
                serial: avd.serial.clone(),
                runtime: String::new(),
                running: avd.serial.is_some(),
            });
        }
        for d in running {
            if avds
                .iter()
                .any(|a| a.serial.as_deref() == Some(d.serial.as_str()))
            {
                continue;
            }
            out.push(Target {
                platform: Platform::Android,
                kind: if d.serial.starts_with("emulator-") {
                    "emulator"
                } else {
                    "device"
                },
                name: d.model.clone(),
                running: d.state == ConnectionState::Ready,
                serial: Some(d.serial),
                runtime: String::new(),
            });
        }
        if let Ok(inventory) = self.ios.inventory(cancel) {
            for sim in inventory.devices {
                out.push(Target {
                    platform: Platform::Ios,
                    kind: "simulator",
                    name: sim.name,
                    serial: Some(sim.serial),
                    runtime: sim.runtime,
                    running: sim.booted,
                });
            }
        }
        out
    }
    /// Starts the AVD or simulator called `name` (any case; a simulator also by
    /// its UDID) and waits until it is ready; one already running is used as
    /// it is. Other targets are stopped first unless `keep_others`.
    pub fn boot(&self, name: &str, keep_others: bool, cancel: &Cancellation) -> Result<Booted> {
        let wanted = name.trim();
        let targets = self.targets(cancel);
        let matches: Vec<&Target> = targets
            .iter()
            .filter(|t| t.kind != "device")
            .filter(|t| {
                t.name.eq_ignore_ascii_case(wanted)
                    || t.serial.as_deref().is_some_and(|s| {
                        s.eq_ignore_ascii_case(wanted)
                            || s.strip_prefix("ios:")
                                .is_some_and(|u| u.eq_ignore_ascii_case(wanted))
                    })
            })
            .collect();
        // Several simulators share a name across runtimes: a running one first,
        // then the newest runtime (simctl lists runtimes oldest first).
        let target = matches
            .iter()
            .find(|t| t.running)
            .or_else(|| matches.last())
            .copied()
            .ok_or_else(|| {
                let names: Vec<String> = targets
                    .iter()
                    .filter(|t| t.kind != "device")
                    .map(|t| t.name.clone())
                    .collect();
                InspectError::new(
                    "boot",
                    if names.is_empty() {
                        format!(
                            "No AVD or simulator called “{wanted}”, and none found on this computer"
                        )
                    } else {
                        format!(
                            "No AVD or simulator called “{wanted}”; there are: {}",
                            dedup(names).join(", ")
                        )
                    },
                )
            })?;
        if target.running {
            let serial = target.serial.clone().unwrap_or_default();
            if !keep_others {
                self.stop_other_targets(Some(&serial), cancel)?;
            }
            return Ok(Booted {
                serial,
                name: target.name.clone(),
                started: false,
                emulator: None,
                ios: None,
            });
        }
        if !keep_others {
            self.stop_other_targets(None, cancel)?;
        }
        match target.platform {
            Platform::Ios => {
                let serial = target.serial.clone().unwrap_or_default();
                self.ios.boot(&serial, cancel)?;
                Ok(Booted {
                    serial,
                    name: target.name.clone(),
                    started: true,
                    emulator: None,
                    ios: Some(self.ios.clone()),
                })
            }
            _ => {
                let manager = waru_android::avd::EmulatorManager::discover(self.android.clone());
                let running = manager.start(&target.name, cancel)?;
                Ok(Booted {
                    serial: running.serial.clone(),
                    name: target.name.clone(),
                    started: true,
                    emulator: Some(running),
                    ios: None,
                })
            }
        }
    }
    /// Installs an app on `serial`: an iOS Simulator `.app` bundle, or an
    /// Android `.apk`. Returns what was installed, for the log.
    pub fn install(
        &self,
        serial: &str,
        path: &std::path::Path,
        cancel: &Cancellation,
    ) -> Result<String> {
        Self::can_install(serial, path)?;
        if is_ios(serial) {
            let app = self.ios.install_app(serial, path, cancel)?;
            Ok(format!("{} ({})", app.name, app.bundle_id))
        } else {
            self.android.install_apk(serial, path, cancel)?;
            Ok(path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default())
        }
    }
    /// Whether `path` is an app for `serial`'s platform (an `.app` for an iOS
    /// Simulator, an `.apk` for Android), without installing it.
    pub fn can_install(serial: &str, path: &std::path::Path) -> Result<()> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let wrong = |message: String| Err(InspectError::new("install", message));
        match (ext.as_str(), is_ios(serial)) {
            ("app", true) | ("apk", false) => Ok(()),
            ("app", false) => wrong(format!(
                "{} is an iOS app, but {serial} is an Android device",
                path.display()
            )),
            ("apk", true) => wrong(format!(
                "{} is an Android app, but {serial} is an iOS Simulator",
                path.display()
            )),
            _ => wrong(format!(
                "{} is neither an iOS Simulator .app nor an Android .apk",
                path.display()
            )),
        }
    }
}
fn dedup(mut names: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    names
}

impl DeviceInspector for Devices {
    fn list_devices(&self, cancel: &Cancellation) -> Result<Vec<Device>> {
        let android = self.android.list_devices(cancel).map(|mut devices| {
            for d in &mut devices {
                if d.serial.starts_with("emulator-")
                    && d.state == ConnectionState::Ready
                    && let Ok(name) = self.android.emulator_name(&d.serial, cancel)
                {
                    d.model = name;
                }
            }
            devices
        });
        let ios = self.ios.list_devices(cancel);
        match (android, ios) {
            (Ok(mut a), Ok(i)) => {
                a.extend(i);
                Ok(a)
            }
            (Ok(a), Err(e)) => {
                eprintln!("[waru] iOS discovery: {e}");
                Ok(a)
            }
            (Err(e), Ok(i)) => {
                eprintln!("[waru] Android discovery: {e}");
                Ok(i)
            }
            (Err(a), Err(i)) => Err(InspectError::new(
                "devices",
                format!("Android: {a}; iOS: {i}"),
            )),
        }
    }
    fn screenshot(
        &self,
        serial: &str,
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Result<Screenshot> {
        if is_ios(serial) {
            self.ios.screenshot(serial, cancel, deadline)
        } else {
            self.android.screenshot(serial, cancel, deadline)
        }
    }
    fn hierarchy(
        &self,
        serial: &str,
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Result<Hierarchy> {
        if is_ios(serial) {
            self.ios.hierarchy(serial, cancel, deadline)
        } else {
            self.android.hierarchy(serial, cancel, deadline)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Boots temporary Android/iOS targets and stops other running emulators/simulators"]
    fn exclusive_target_switch() {
        use waru_android::avd::{EmulatorManager, Profile};
        let devices = Devices::new(AdbInspector::discover());
        let cancel = Cancellation::default();
        let ios_serial = std::env::var("WARU_IOS_TEST_SERIAL")
            .expect("WARU_IOS_TEST_SERIAL must name a dedicated test simulator");
        let root = std::env::temp_dir().join(format!("waru-switch-smoke-{}", std::process::id()));
        let mut manager = EmulatorManager::discover(devices.android.clone());
        manager.avd_home = root.join("avd");
        manager.data_home = root.join("data");
        let profile = Profile {
            name: "exclusive_switch".into(),
            system_image: manager
                .installed_images()
                .last()
                .expect("installed Android system image")
                .clone(),
            ram_mb: 2048,
            ..Default::default()
        };
        devices
            .stop_other_targets(Some(&ios_serial), &cancel)
            .unwrap();
        manager.save_profile(&profile, false, &cancel).unwrap();
        // Switch iOS → Android: stop the simulator before Android is launched.
        devices.ios.boot(&ios_serial, &cancel).unwrap();
        devices.stop_other_targets(None, &cancel).unwrap();
        let android = manager.start(&profile.avd_name(), &cancel).unwrap();
        assert!(devices.ios.list_devices(&cancel).unwrap().is_empty());
        assert_eq!(
            devices
                .android
                .list_devices(&cancel)
                .unwrap()
                .iter()
                .filter(|d| d.serial.starts_with("emulator-"))
                .count(),
            1
        );
        eprintln!(
            "SWITCH iOS → Android PASS: only {} is running",
            android.serial
        );
        // Switch Android → iOS: Android is gone before the simulator is booted.
        devices
            .stop_other_targets(Some(&ios_serial), &cancel)
            .unwrap();
        drop(android);
        devices.ios.boot(&ios_serial, &cancel).unwrap();
        assert!(
            !devices
                .android
                .list_devices(&cancel)
                .unwrap()
                .iter()
                .any(|d| d.serial.starts_with("emulator-"))
        );
        assert_eq!(devices.ios.list_devices(&cancel).unwrap().len(), 1);
        eprintln!("SWITCH Android → iOS PASS: only {ios_serial} is running");
        manager.delete(&profile.avd_name(), &cancel).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
