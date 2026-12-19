//! iOS Simulator adapter. Device identity is namespaced so it cannot collide with ADB.
mod automation;
mod companion;
pub use companion::stop_all as stop_companions;
mod hid;
mod proto;
mod install;
pub use install::InstalledApp;
mod hierarchy;
mod live;
pub use automation::IosDriver;
pub use hierarchy::parse_hierarchy;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use waru_core::{process::run, *};

pub fn is_ios(serial: &str) -> bool {
    serial.starts_with("ios:")
}
pub fn udid(serial: &str) -> Result<&str> {
    let value = serial.strip_prefix("ios:").unwrap_or(serial);
    if value.len() != 36
        || !value.bytes().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
    {
        return Err(InspectError::new("device", "Invalid iOS Simulator UDID"));
    }
    Ok(value)
}
#[derive(Clone)]
pub struct IosInspector {
    /// idb_companion binary, bundled with waru. (see `companion::locate`).
    pub companion: PathBuf,
    pub xcrun: PathBuf,
    owned: Arc<Mutex<Vec<String>>>,
}
#[derive(Clone, Debug)]
pub struct Simulator {
    pub serial: String,
    pub name: String,
    pub runtime: String,
    pub booted: bool,
}
#[derive(Clone, Debug)]
pub struct Choice {
    pub id: String,
    pub name: String,
}
#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub devices: Vec<Simulator>,
    pub runtimes: Vec<Choice>,
    pub device_types: Vec<Choice>,
}
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}
impl Default for IosInspector {
    fn default() -> Self {
        Self::discover()
    }
}
impl IosInspector {
    pub fn discover() -> Self {
        Self {
            companion: companion::locate(),
            xcrun: std::env::var_os("WARU_XCRUN")
                .map(PathBuf::from)
                .unwrap_or_else(|| "/usr/bin/xcrun".into()),
            owned: Arc::default(),
        }
    }
    /// The gRPC channel to this simulator's companion, starting it if needed.
    pub(crate) fn channel(&self, serial: &str) -> Result<tonic::transport::Channel> {
        Ok(companion::get(&self.companion, udid(serial)?)?
            .channel
            .clone())
    }
    /// One unary companion call. A companion that went away is restarted once.
    pub(crate) fn call<Req, Res>(
        &self,
        serial: &str,
        method: &'static str,
        request: Req,
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Result<Res>
    where
        Req: prost::Message + Clone + Send + Sync + 'static,
        Res: prost::Message + Default + Send + Sync + 'static,
    {
        let id = udid(serial)?;
        let what = method.rsplit('/').next().unwrap_or(method);
        let mut attempt = 0;
        loop {
            let channel = self.channel(serial)?;
            let result = companion::block_on(companion::bounded(
                companion::unary::<Req, Res>(channel, method, request.clone()),
                cancel,
                deadline,
                what,
            ));
            match result {
                Err(e) if e.code == "idb_offline" && attempt == 0 => {
                    companion::stop(id);
                    attempt += 1;
                }
                other => return other,
            }
        }
    }
    /// Sends a finite list of HID events and waits until the companion has performed them.
    pub(crate) fn hid(
        &self,
        serial: &str,
        events: Vec<proto::HidEvent>,
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Result<()> {
        let channel = self.channel(serial)?;
        companion::block_on(companion::bounded(
            async move {
                let mut client = tonic::client::Grpc::new(channel);
                client
                    .ready()
                    .await
                    .map_err(|e| InspectError::new("idb", e.to_string()))?;
                client
                    .client_streaming(
                        tonic::Request::new(tokio_stream::iter(events)),
                        tonic::codegen::http::uri::PathAndQuery::from_static(
                            "/idb.CompanionService/hid",
                        ),
                        tonic_prost::ProstCodec::<proto::HidEvent, proto::HidResponse>::default(),
                    )
                    .await
                    .map(drop)
                    .map_err(|s| companion::status_error("ios_hid", s))
            },
            cancel,
            deadline,
            "iOS input",
        ))
    }
    pub fn simctl(
        &self,
        args: &[&str],
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Result<Vec<u8>> {
        let mut full = vec!["simctl".into()];
        full.extend(args.iter().map(Into::into));
        run(&self.xcrun, &full, cancel, deadline, 8 * 1024 * 1024)
    }
    pub fn inventory(&self, cancel: &Cancellation) -> Result<Inventory> {
        let bytes = self.simctl(
            &["list", "--json"],
            cancel,
            Instant::now() + Duration::from_secs(20),
        )?;
        parse_inventory(&bytes)
    }
    pub fn boot(&self, serial: &str, cancel: &Cancellation) -> Result<()> {
        let id = udid(serial)?;
        let already = self
            .inventory(cancel)?
            .devices
            .iter()
            .any(|d| d.serial == format!("ios:{id}") && d.booted);
        if !already {
            self.simctl(
                &["boot", id],
                cancel,
                Instant::now() + Duration::from_secs(30),
            )?;
            self.owned.lock().unwrap().push(id.into());
        }
        if let Err(error) = self.simctl(
            &["bootstatus", id, "-b"],
            cancel,
            Instant::now() + Duration::from_secs(180),
        ) {
            if !already {
                let _ = self.shutdown(serial, &Cancellation::default());
            }
            return Err(error);
        }
        Ok(())
    }
    pub fn shutdown(&self, serial: &str, cancel: &Cancellation) -> Result<()> {
        let id = udid(serial)?;
        self.simctl(
            &["shutdown", id],
            cancel,
            Instant::now() + Duration::from_secs(30),
        )?;
        self.owned.lock().unwrap().retain(|s| s != id);
        companion::stop(id);
        Ok(())
    }
    pub fn create(
        &self,
        name: &str,
        device_type: &str,
        runtime: &str,
        cancel: &Cancellation,
    ) -> Result<String> {
        if name.trim().is_empty() {
            return Err(InspectError::new("simulator", "Simulator name is required"));
        }
        let out = self.simctl(
            &["create", name.trim(), device_type, runtime],
            cancel,
            Instant::now() + Duration::from_secs(30),
        )?;
        let id = String::from_utf8_lossy(&out).trim().to_string();
        Ok(format!("ios:{}", udid(&id)?))
    }
    pub fn delete(&self, serial: &str, cancel: &Cancellation) -> Result<()> {
        if self
            .inventory(cancel)?
            .devices
            .iter()
            .any(|d| d.serial == serial && d.booted)
        {
            return Err(InspectError::new(
                "simulator",
                "Stop the simulator before deleting it",
            ));
        }
        self.simctl(
            &["delete", udid(serial)?],
            cancel,
            Instant::now() + Duration::from_secs(30),
        )
        .map(drop)
    }
    pub fn stop_owned(&self) {
        let ids = std::mem::take(&mut *self.owned.lock().unwrap());
        for id in ids {
            let _ = self.shutdown(&id, &Cancellation::default());
        }
        companion::stop_all();
    }
    pub fn geometry(
        &self,
        serial: &str,
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Result<Geometry> {
        let response: proto::TargetDescriptionResponse = self.call(
            serial,
            "/idb.CompanionService/describe",
            proto::TargetDescriptionRequest::default(),
            cancel,
            deadline,
        )?;
        let d = response
            .target_description
            .and_then(|t| t.screen_dimensions)
            .unwrap_or_default();
        let width = d.width as u32;
        let height = d.height as u32;
        let scale = d.density as f32;
        if width == 0 || height == 0 || !scale.is_finite() || scale <= 0. {
            return Err(InspectError::new(
                "geometry",
                "idb_companion did not report valid simulator display dimensions",
            ));
        }
        Ok(Geometry {
            width,
            height,
            scale,
        })
    }
    pub fn launchable_apps(&self, serial: &str) -> Result<Vec<(String, String)>> {
        let response: proto::ListAppsResponse = self.call(
            serial,
            "/idb.CompanionService/list_apps",
            proto::ListAppsRequest {
                suppress_process_state: true,
            },
            &Cancellation::default(),
            Instant::now() + Duration::from_secs(20),
        )?;
        let mut apps: Vec<(String, String)> = response
            .apps
            .into_iter()
            .filter(|a| !a.bundle_id.is_empty() && !a.name.is_empty())
            .map(|a| (a.bundle_id, a.name))
            .collect();
        apps.sort_by_key(|(_, n)| n.to_lowercase());
        Ok(apps)
    }
}
impl DeviceInspector for IosInspector {
    fn list_devices(&self, cancel: &Cancellation) -> Result<Vec<Device>> {
        Ok(self
            .inventory(cancel)?
            .devices
            .into_iter()
            .filter(|d| d.booted)
            .map(|d| Device {
                serial: d.serial,
                model: format!("{} · {}", d.name, d.runtime),
                state: ConnectionState::Ready,
            })
            .collect())
    }
    fn screenshot(
        &self,
        serial: &str,
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Result<Screenshot> {
        let path = std::env::temp_dir().join(format!(
            "waru-ios-shot-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let result = (|| {
            self.simctl(
                &[
                    "io",
                    udid(serial)?,
                    "screenshot",
                    "--type=png",
                    &path.to_string_lossy(),
                ],
                cancel,
                deadline,
            )?;
            let metadata =
                std::fs::metadata(&path).map_err(|e| InspectError::new("image", e.to_string()))?;
            if metadata.len() > 48 * 1024 * 1024 {
                return Err(InspectError::new(
                    "output_limit",
                    "iOS screenshot exceeds size limit",
                ));
            }
            std::fs::read(&path).map_err(|e| InspectError::new("image", e.to_string()))
        })();
        let _ = std::fs::remove_file(path);
        let png = result?;
        let rgba = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .map_err(|e| InspectError::new("image", e.to_string()))?
            .into_rgba8();
        let (width, height) = rgba.dimensions();
        let geometry = self.geometry(serial, cancel, deadline)?;
        if (width, height) != (geometry.width, geometry.height) {
            return Err(InspectError::new(
                "orientation",
                "Return the iOS Simulator to portrait before inspecting or recording.",
            ));
        }
        Ok(Screenshot {
            width,
            height,
            rgba: rgba.into_raw(),
        })
    }
    fn hierarchy(
        &self,
        serial: &str,
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Result<Hierarchy> {
        let geometry = self.geometry(serial, cancel, deadline)?;
        loop {
            let response: Result<proto::AccessibilityInfoResponse> = self.call(
                serial,
                "/idb.CompanionService/accessibility_info",
                proto::AccessibilityInfoRequest {
                    point: None,
                    format: proto::ACCESSIBILITY_NESTED,
                },
                cancel,
                deadline,
            );
            match response {
                Ok(response) => return parse_hierarchy(response.json.as_bytes(), geometry.scale),
                // A freshly started companion may fail its first reads while the simulator's
                // accessibility service warms up.
                Err(e)
                    if e.message.contains("No translation object")
                        && Instant::now() + Duration::from_millis(300) < deadline
                        && !cancel.is_cancelled() =>
                {
                    std::thread::sleep(Duration::from_millis(300))
                }
                Err(e) => return Err(e),
            }
        }
    }
}
fn json_error(e: serde_json::Error) -> InspectError {
    InspectError::new("json", format!("Invalid iOS tool output: {e}"))
}
pub fn parse_inventory(bytes: &[u8]) -> Result<Inventory> {
    let v: Value = serde_json::from_slice(bytes).map_err(json_error)?;
    let mut inventory = Inventory::default();
    if let Some(groups) = v["devices"].as_object() {
        for (runtime, devices) in groups {
            if !runtime.contains(".iOS-") {
                continue;
            }
            for d in devices
                .as_array()
                .into_iter()
                .flatten()
                .filter(|d| d["isAvailable"] == true)
            {
                if let (Some(id), Some(name)) = (d["udid"].as_str(), d["name"].as_str()) {
                    inventory.devices.push(Simulator {
                        serial: format!("ios:{}", udid(id)?),
                        name: name.into(),
                        // `…SimRuntime.iOS-17-5` → `iOS 17.5`.
                        runtime: runtime
                            .rsplit('.')
                            .next()
                            .unwrap_or(runtime)
                            .replacen('-', " ", 1)
                            .replace('-', "."),
                        booted: d["state"] == "Booted",
                    });
                }
            }
        }
    }
    for r in v["runtimes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["isAvailable"] == true)
    {
        if let (Some(id), Some(name)) = (r["identifier"].as_str(), r["name"].as_str())
            && id.contains(".iOS-")
        {
            inventory.runtimes.push(Choice {
                id: id.into(),
                name: name.into(),
            });
        }
    }
    for d in v["devicetypes"].as_array().into_iter().flatten() {
        if let (Some(id), Some(name)) = (d["identifier"].as_str(), d["name"].as_str())
            && (name.starts_with("iPhone") || name.starts_with("iPad"))
        {
            inventory.device_types.push(Choice {
                id: id.into(),
                name: name.into(),
            });
        }
    }
    inventory.devices.sort_by_key(|d| d.name.clone());
    Ok(inventory)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inventory_excludes_unavailable_and_non_ios_devices() {
        let inventory = parse_inventory(br#"{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-17-5":[{"udid":"DC734379-87CC-42F7-9F55-3106F8D86D42","name":"Phone","state":"Booted","isAvailable":true},{"name":"Unavailable","isAvailable":false}],"com.apple.CoreSimulator.SimRuntime.tvOS-17-5":[{"name":"TV","isAvailable":true}]},"runtimes":[{"identifier":"com.apple.CoreSimulator.SimRuntime.iOS-17-5","name":"iOS 17.5","isAvailable":true},{"identifier":"tvOS","name":"tvOS","isAvailable":true}],"devicetypes":[{"identifier":"phone","name":"iPhone 13"},{"identifier":"watch","name":"Apple Watch"}]}"#).unwrap();
        assert_eq!(inventory.devices.len(), 1);
        assert!(inventory.devices[0].booted);
        assert_eq!(inventory.devices[0].runtime, "iOS 17.5");
        assert!(is_ios(&inventory.devices[0].serial));
        assert_eq!(inventory.runtimes.len(), 1);
        assert_eq!(inventory.device_types.len(), 1);
        assert!(udid("ios:bad").is_err());
        assert!(udid("--help").is_err());
    }
    #[test]
    #[ignore = "Creates, boots and deletes a temporary iOS Simulator; requires Xcode and an installed iOS runtime"]
    fn real_simulator_lifecycle() {
        let ios = IosInspector::discover();
        let cancel = Cancellation::default();
        let inventory = ios.inventory(&cancel).unwrap();
        let runtime = inventory
            .runtimes
            .iter()
            .find(|r| r.name == "iOS 17.5")
            .or_else(|| inventory.runtimes.first())
            .expect("installed iOS runtime");
        let device_type = inventory
            .device_types
            .iter()
            .find(|d| d.name == "iPhone 13 Pro Max")
            .expect("iPhone 13 Pro Max device type");
        let serial = ios
            .create(
                &format!("waru-lifecycle-{}", std::process::id()),
                &device_type.id,
                &runtime.id,
                &cancel,
            )
            .unwrap();
        struct Cleanup(IosInspector, String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = self.0.shutdown(&self.1, &Cancellation::default());
                let _ = self.0.delete(&self.1, &Cancellation::default());
            }
        }
        let cleanup = Cleanup(ios.clone(), serial.clone());
        assert!(
            ios.inventory(&cancel)
                .unwrap()
                .devices
                .iter()
                .any(|d| d.serial == serial && !d.booted)
        );
        ios.boot(&serial, &cancel).unwrap();
        assert!(
            ios.list_devices(&cancel)
                .unwrap()
                .iter()
                .any(|d| d.serial == serial)
        );
        assert_eq!(ios.delete(&serial, &cancel).unwrap_err().code, "simulator");
        ios.stop_owned();
        assert!(
            !ios.inventory(&cancel)
                .unwrap()
                .devices
                .iter()
                .find(|d| d.serial == serial)
                .unwrap()
                .booted
        );
        ios.delete(&serial, &cancel).unwrap();
        assert!(
            !ios.inventory(&cancel)
                .unwrap()
                .devices
                .iter()
                .any(|d| d.serial == serial)
        );
        std::mem::forget(cleanup);
    }
}
