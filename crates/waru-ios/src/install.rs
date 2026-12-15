use crate::IosInspector;
use std::{
    path::{Component, Path},
    time::{Duration, Instant},
};
use waru_core::{process::run, *};
#[derive(Clone, Debug)]
pub struct InstalledApp {
    pub bundle_id: String,
    pub name: String,
}
impl IosInspector {
    pub fn install_app(
        &self,
        serial: &str,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<InstalledApp> {
        let path = path
            .canonicalize()
            .map_err(|e| InspectError::new("install", format!("Cannot read dropped app: {e}")))?;
        if !path.is_dir() || path.extension().is_none_or(|e| e != "app") {
            return Err(InspectError::new(
                "install",
                "Drop an iOS Simulator .app bundle",
            ));
        }
        let metadata = run(
            Path::new("/usr/bin/plutil"),
            &[
                "-convert".into(),
                "json".into(),
                "-o".into(),
                "-".into(),
                path.join("Info.plist").into_os_string(),
            ],
            cancel,
            Instant::now() + Duration::from_secs(10),
            1024 * 1024,
        )?;
        let info: serde_json::Value = serde_json::from_slice(&metadata)
            .map_err(|_| InspectError::new("install", "Cannot read app Info.plist"))?;
        let app = validate_bundle_info(&info)?;
        let executable = info["CFBundleExecutable"].as_str().unwrap_or("");
        if Path::new(executable).components().count() != 1
            || !matches!(
                Path::new(executable).components().next(),
                Some(Component::Normal(_))
            )
            || !path.join(executable).is_file()
        {
            return Err(InspectError::new(
                "install",
                "The .app bundle has no valid executable",
            ));
        }
        self.simctl(&["install",crate::udid(serial)?,&path.to_string_lossy()],cancel,Instant::now()+Duration::from_secs(120)).map_err(|e|if e.code=="command"{InspectError::new("install","Simulator rejected the app. Use an iOS Simulator build for this Mac's architecture and runtime.")}else{e})?;
        Ok(app)
    }
}
fn validate_bundle_info(info: &serde_json::Value) -> Result<InstalledApp> {
    if !info["CFBundleSupportedPlatforms"]
        .as_array()
        .is_some_and(|platforms| platforms.iter().any(|p| p == "iPhoneSimulator"))
    {
        return Err(InspectError::new(
            "install",
            "This app is not an iOS Simulator build. Drop the .app from Debug-iphonesimulator or Release-iphonesimulator.",
        ));
    }
    let bundle_id = info["CFBundleIdentifier"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| InspectError::new("install", "App bundle ID is missing"))?;
    let name = info["CFBundleDisplayName"]
        .as_str()
        .or_else(|| info["CFBundleName"].as_str())
        .unwrap_or(bundle_id);
    Ok(InstalledApp {
        bundle_id: bundle_id.into(),
        name: name.into(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simulator_bundle_required() {
        let info = serde_json::json!({"CFBundleIdentifier":"dev.waru.demo","CFBundleDisplayName":"Demo","CFBundleSupportedPlatforms":["iPhoneSimulator"]});
        assert_eq!(
            validate_bundle_info(&info).unwrap().bundle_id,
            "dev.waru.demo"
        );
        let mut device = info;
        device["CFBundleSupportedPlatforms"] = serde_json::json!(["iPhoneOS"]);
        assert!(
            validate_bundle_info(&device)
                .unwrap_err()
                .message
                .contains("Simulator build")
        );
    }
}
