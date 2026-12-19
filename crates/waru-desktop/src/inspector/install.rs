use super::*;
use waru_core::{replay::AppDriver, scenario::AppBinding};
impl Inspector {
    pub(super) fn install_dropped_apps(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if self.session_busy()
            || self.target_switch.is_some()
            || self.simulators.job.is_some()
            || self.emulators.job.is_some()
            || self.running.is_some()
        {
            self.status =
                "Finish the current recording, test or operation before installing an app.".into();
            cx.notify();
            return;
        }
        let Some(serial) = self.serial.clone() else {
            self.status =
                "Select a running emulator or simulator, then drop its .apk or .app here.".into();
            cx.notify();
            return;
        };
        if paths.len() != 1 {
            self.status = "Drop one app (.apk or iOS Simulator .app) at a time.".into();
            cx.notify();
            return;
        }
        let path = paths[0].clone();
        if !waru_ios::is_ios(&serial) {
            self.install_apk(serial, path, cx);
            return;
        }
        let ios = self.driver.ios.clone();
        let cancel = Cancellation::default();
        self.install_job = Some(cancel.clone());
        self.status = format!(
            "Installing {}…",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        cx.notify();
        cx.spawn(async move |this, cx| {
            let selected = serial.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let app = ios.install_app(&selected, &path, &cancel)?;
                    let binding = AppBinding {
                        ios: Some(app.bundle_id.clone()),
                        ..Default::default()
                    };
                    let opened = waru_ios::IosDriver {
                        inspector: ios,
                        serial: selected,
                    }
                    .open_app(&app.name, Some(&binding), &cancel);
                    Ok::<_, core::InspectError>((app, opened))
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.install_job = None;
                if v.serial.as_ref() != Some(&serial) {
                    return;
                }
                match result {
                    Ok((app, opened)) => {
                        v.record_app = Some((app.bundle_id, app.name.clone()));
                        v.apps_for = None;
                        v.load_apps(cx);
                        v.input_revision += 1;
                        v.cancel_tree_job();
                        v.action_tree = None;
                        v.action_frame = None;
                        v.status = match opened {
                            Ok(()) => format!("{} installed and opened.", app.name),
                            Err(e) => format!("{} installed. Could not open it: {e}", app.name),
                        };
                    }
                    Err(e) => v.status = format!("Install failed: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// An Android `.apk` dropped on the window: installed on the selected
    /// device (a reinstall keeps its data), then the app list is reloaded.
    fn install_apk(&mut self, serial: String, path: PathBuf, cx: &mut Context<Self>) {
        let devices = self.driver.clone();
        let cancel = Cancellation::default();
        self.install_job = Some(cancel.clone());
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.status = format!("Installing {name}…");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let selected = serial.clone();
            let result = cx
                .background_executor()
                .spawn(async move { devices.install(&selected, &path, &cancel) })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.install_job = None;
                if v.serial.as_ref() != Some(&serial) {
                    return;
                }
                v.status = match result {
                    Ok(_) => {
                        v.apps_for = None;
                        v.load_apps(cx);
                        format!("{name} installed. Pick it in App to test.")
                    }
                    Err(e) => format!("Install failed: {e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }
}
