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
