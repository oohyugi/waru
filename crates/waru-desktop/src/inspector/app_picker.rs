//! "App to test", chosen before recording: the recording starts by opening it from a
//! clean state, and the scenario's first step names it.
use super::*;
use gpui_component::input::Input as TextField;
use waru_core::{scenario::AppBinding, session::RecordedAction};

impl Inspector {
    /// Reads the device's launcher apps once per device.
    pub(super) fn load_apps(&mut self, cx: &mut Context<Self>) {
        let Some(serial) = self.serial.clone() else {
            return;
        };
        if self.apps_loading {
            return;
        }
        self.apps_loading = true;
        self.apps_error = None;
        let devices = self.driver.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn({
                    let serial = serial.clone();
                    async move { devices.launchable_apps(&serial) }
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.apps_loading = false;
                match result {
                    Ok(apps) => {
                        v.apps = apps;
                        v.apps_for = Some(serial);
                    }
                    Err(e) => v.apps_error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn toggle_app_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.app_picker_open = !self.app_picker_open;
        if self.app_picker_open {
            if self.apps_for != self.serial {
                self.load_apps(cx);
            }
            self.app_filter.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.focus(window, cx);
            });
        }
        cx.notify();
    }
    /// After the recording started: opens the chosen app from a clean state and
    /// records it as the first action.
    pub(super) fn open_record_app(&mut self, cx: &mut Context<Self>) {
        let (Some((package, app)), Some(serial)) = (self.record_app.clone(), self.serial.clone())
        else {
            return;
        };
        self.append_recorded(
            Instant::now(),
            RecordedAction::OpenApp {
                package: package.clone(),
                app: app.clone(),
            },
            None,
            "queued",
            self.evidence_frame(),
            cx,
        );
        self.opening_app = true;
        self.status = format!("Opening {app} from a clean state…");
        let driver = self.driver.app_driver(&serial);
        let ios = waru_ios::is_ios(&serial);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn({
                    let app = app.clone();
                    async move {
                        let binding = AppBinding {
                            android: (!ios).then_some(package.clone()),
                            ios: ios.then_some(package),
                            ..AppBinding::default()
                        };
                        driver.open_app(&app, Some(&binding), &Cancellation::default())
                    }
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.opening_app = false;
                v.input_revision += 1;
                v.cancel_tree_job();
                v.action_tree = None;
                v.action_frame = None;
                v.last_input = Instant::now();
                match result {
                    Ok(()) => v.status = format!("{app} opened · recording"),
                    Err(e) => {
                        v.status = format!("Could not open {app}: {e}");
                        if let Some(r) = &mut v.recording {
                            r.session.warnings.push(v.status.clone());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn app_picker(&self, locked: bool, cx: &mut Context<Self>) -> Div {
        let current = self
            .record_app
            .as_ref()
            .map_or("Current screen (no app)".to_string(), |(_, l)| l.clone());
        let mut picker = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(text("App to test").text_xs().text_color(rgb(MUTED)))
            .child(
                button("app-picker", format!("{current}  ▾"), !locked).on_click(cx.listener(
                    move |v, _, window, cx| {
                        if !locked {
                            v.toggle_app_picker(window, cx)
                        }
                    },
                )),
            );
        if self.app_picker_open && !locked {
            let filter = self.app_filter.read(cx).value().to_lowercase();
            let mut list = div()
                .id("app-list")
                .max_h(px(260.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1();
            let row = |id: SharedString, label: String, package: Option<String>, on: bool| {
                div()
                    .id(id)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0x293a31)))
                    .when(on, |d| d.text_color(rgb(ACCENT)))
                    .child(text(label).text_sm())
                    .children(package.map(|p| text(p).text_xs().text_color(rgb(MUTED))))
            };
            list = list.child(
                row(
                    "app-none".into(),
                    "Current screen (no app)".into(),
                    None,
                    self.record_app.is_none(),
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.record_app = None;
                    v.app_picker_open = false;
                    cx.notify();
                })),
            );
            for (i, (package, label)) in self.apps.iter().enumerate().filter(|(_, (p, l))| {
                filter.is_empty()
                    || l.to_lowercase().contains(&filter)
                    || p.to_lowercase().contains(&filter)
            }) {
                let on = self.record_app.as_ref().is_some_and(|(p, _)| p == package);
                let choice = (package.clone(), label.clone());
                list = list.child(
                    row(
                        format!("app-{i}").into(),
                        label.clone(),
                        Some(package.clone()),
                        on,
                    )
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.record_app = Some(choice.clone());
                        v.app_picker_open = false;
                        cx.notify();
                    })),
                );
            }
            picker = picker
                .child(TextField::new(&self.app_filter).w(px(super::recorder::SESSION_FIELD_W)))
                .when(self.apps_loading, |d| {
                    d.child(
                        text("Reading apps from the device…")
                            .text_xs()
                            .text_color(rgb(MUTED)),
                    )
                })
                .children(
                    self.apps_error
                        .clone()
                        .map(|e| text(e).text_xs().text_color(rgb(RECORD))),
                )
                .child(
                    div()
                        .p_1()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(BORDER))
                        .child(list),
                );
        }
        picker.child(
            text(match &self.record_app {
                Some(_) => "Recording starts by closing and reopening this app; the scenario starts with: Given the user opens the app \"…\".",
                None => "Recording starts from whatever is on screen now.",
            })
            .text_xs()
            .text_color(rgb(MUTED)),
        )
    }
}
