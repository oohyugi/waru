use super::*;
use gpui_component::input::Input as TextField;
use waru_ios::Inventory;
pub(super) struct Simulators {
    pub open: bool,
    pub job: Option<Cancellation>,
    inventory: Inventory,
    error: Option<String>,
    name: Entity<InputState>,
    device_type: usize,
    runtime: usize,
    confirm_delete: Option<String>,
}
impl Simulators {
    pub fn new(window: &mut Window, cx: &mut Context<Inspector>) -> Self {
        Self {
            open: false,
            job: None,
            inventory: Inventory::default(),
            error: None,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Simulator name")),
            device_type: 0,
            runtime: 0,
            confirm_delete: None,
        }
    }
}
pub(super) enum Job {
    Refresh,
    Boot(String),
    Stop(String),
    Delete(String),
    Create(String, String, String),
}
impl Inspector {
    pub(super) fn simulator_job(&mut self, job: Job, cx: &mut Context<Self>) {
        if self.session_busy()
            || self.simulators.job.is_some()
            || self.emulators.job.is_some()
            || self.scanning
            || self.running.is_some()
            || self.target_switch.is_some()
        {
            return;
        }
        if matches!(&job,Job::Stop(s)|Job::Delete(s) if self.serial.as_ref()==Some(s)) {
            self.stop_live();
            self.serial = None;
            self.clear_snapshot(cx);
        }
        if matches!(&job, Job::Boot(_)) {
            self.stop_live();
            self.serial = None;
            self.clear_snapshot(cx);
        }
        let ios = self.driver.ios.clone();
        let devices = self.driver.clone();
        let cancel = Cancellation::default();
        self.simulators.job = Some(cancel.clone());
        self.simulators.error = None;
        self.status = match &job {
            Job::Refresh => "Reading iOS Simulators…",
            Job::Boot(_) => "Booting iOS Simulator…",
            Job::Stop(_) => "Stopping iOS Simulator…",
            Job::Delete(_) => "Deleting iOS Simulator…",
            Job::Create(..) => "Creating iOS Simulator…",
        }
        .into();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let selected = match job {
                        Job::Refresh => None,
                        Job::Boot(serial) => {
                            devices.stop_other_targets(Some(&serial), &cancel)?;
                            ios.boot(&serial, &cancel)?;
                            Some(serial)
                        }
                        Job::Stop(serial) => {
                            ios.shutdown(&serial, &cancel)?;
                            None
                        }
                        Job::Delete(serial) => {
                            ios.delete(&serial, &cancel)?;
                            None
                        }
                        Job::Create(name, device_type, runtime) => {
                            ios.create(&name, &device_type, &runtime, &cancel)?;
                            None
                        }
                    };
                    ios.inventory(&cancel)
                        .map(|inventory| (inventory, selected))
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.simulators.job = None;
                match result {
                    Ok((inventory, selected)) => {
                        v.simulators.inventory = inventory;
                        v.simulators.device_type = v
                            .simulators
                            .device_type
                            .min(v.simulators.inventory.device_types.len().saturating_sub(1));
                        v.simulators.runtime = v
                            .simulators
                            .runtime
                            .min(v.simulators.inventory.runtimes.len().saturating_sub(1));
                        v.devices.retain(|d| !waru_ios::is_ios(&d.serial));
                        for d in &v.simulators.inventory.devices {
                            if d.booted {
                                v.devices.push(Device {
                                    serial: d.serial.clone(),
                                    model: format!("{} · {}", d.name, d.runtime),
                                    state: ConnectionState::Ready,
                                });
                            }
                        }
                        if let Some(serial) = selected {
                            v.simulators.open = false;
                            v.choose_device(serial, cx);
                        } else {
                            v.status = "iOS Simulator list updated.".into();
                        }
                    }
                    Err(e) => {
                        v.status = e.to_string();
                        v.simulators.error = Some(e.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn simulator_panel(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.simulators.job.is_some();
        let enabled = !busy && !self.session_busy() && self.emulators.job.is_none();
        let mut list = div()
            .id("ios-list")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3();
        for (i, d) in self.simulators.inventory.devices.iter().enumerate() {
            let serial = d.serial.clone();
            let stop = serial.clone();
            let delete = serial.clone();
            let confirm = self.simulators.confirm_delete.as_ref() == Some(&serial);
            let controls = div()
                .flex()
                .gap_2()
                .child(
                    button(
                        ("ios-boot", i),
                        if d.booted { "Connect" } else { "Open in Waru" },
                        enabled,
                    )
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.simulator_job(Job::Boot(serial.clone()), cx)
                    })),
                )
                .when(d.booted, |row| {
                    row.child(button(("ios-stop", i), "Stop", enabled).on_click(
                        cx.listener(move |v, _, _, cx| {
                            v.simulator_job(Job::Stop(stop.clone()), cx)
                        }),
                    ))
                })
                .when(!d.booted, |row| {
                    row.child(
                        button(
                            ("ios-delete", i),
                            if confirm {
                                "Confirm delete data"
                            } else {
                                "Delete"
                            },
                            enabled,
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if !enabled {
                                return;
                            }
                            if v.simulators.confirm_delete.as_ref() == Some(&delete) {
                                v.simulators.confirm_delete = None;
                                v.simulator_job(Job::Delete(delete.clone()), cx);
                            } else {
                                v.simulators.confirm_delete = Some(delete.clone());
                                cx.notify();
                            }
                        })),
                    )
                });
            list = list.child(
                div()
                    .p_3()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .rounded_md()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(text(format!(
                        "{} · {} · {}",
                        d.name,
                        d.runtime,
                        if d.booted { "Booted" } else { "Stopped" }
                    )))
                    .child(controls),
            );
        }
        let device_type = self
            .simulators
            .inventory
            .device_types
            .get(self.simulators.device_type);
        let runtime = self
            .simulators
            .inventory
            .runtimes
            .get(self.simulators.runtime);
        let mut form = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_1()
            .border_color(rgb(BORDER))
            .rounded_md()
            .child(text("New iOS Simulator").font_weight(FontWeight::SEMIBOLD))
            .child(TextField::new(&self.simulators.name).disabled(!enabled))
            .child(
                button(
                    "ios-type",
                    format!(
                        "Device: {}  →",
                        device_type.map_or("No device types", |d| &d.name)
                    ),
                    enabled && device_type.is_some(),
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    if v.simulators.job.is_none() && !v.simulators.inventory.device_types.is_empty()
                    {
                        v.simulators.device_type = (v.simulators.device_type + 1)
                            % v.simulators.inventory.device_types.len();
                        cx.notify();
                    }
                })),
            )
            .child(
                button(
                    "ios-runtime",
                    format!(
                        "Runtime: {}  →",
                        runtime.map_or(
                            "Install an iOS runtime in Xcode Settings → Components",
                            |d| &d.name
                        )
                    ),
                    enabled && runtime.is_some(),
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    if v.simulators.job.is_none() && !v.simulators.inventory.runtimes.is_empty() {
                        v.simulators.runtime =
                            (v.simulators.runtime + 1) % v.simulators.inventory.runtimes.len();
                        cx.notify();
                    }
                })),
            );
        if let (Some(device_type), Some(runtime)) = (device_type, runtime) {
            let (device_type, runtime) = (device_type.id.clone(), runtime.id.clone());
            form = form.child(button("ios-create", "Create simulator", enabled).on_click(
                cx.listener(move |v, _, _, cx| {
                    let name = v.simulators.name.read(cx).value().to_string();
                    v.simulator_job(Job::Create(name, device_type.clone(), runtime.clone()), cx);
                }),
            ));
        }
        div()
            .flex_1()
            .min_h_0()
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(text("iOS Simulators").text_xl())
                    .child(
                        button("ios-refresh", "Refresh", enabled)
                            .on_click(cx.listener(|v, _, _, cx| v.simulator_job(Job::Refresh, cx))),
                    )
                    .child(
                        button("ios-close", "Back to device", !busy).on_click(cx.listener(
                            |v, _, _, cx| {
                                if v.simulators.job.is_none() {
                                    v.simulators.open = false;
                                    cx.notify();
                                }
                            },
                        )),
                    )
                    .when(busy, |d| {
                        d.child(button("ios-cancel", "Cancel operation", true).on_click(
                            cx.listener(|v, _, _, _| {
                                if let Some(c) = &v.simulators.job {
                                    c.cancel();
                                }
                            }),
                        ))
                    }),
            )
            .children(
                self.simulators
                    .error
                    .clone()
                    .map(|e| text(e).text_color(rgb(RECORD))),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_4()
                    .child(list)
                    .child(div().w(px(360.)).child(form)),
            )
    }
}

impl Inspector {
    pub(super) fn target_panel(&self, ios: bool, cx: &mut Context<Self>) -> Div {
        let enabled = !self.session_busy()
            && self.target_switch.is_none()
            && self.emulators.job.is_none()
            && self.simulators.job.is_none();
        let mut panel = div().flex_1().min_h_0().flex().flex_col().child(
            div()
                .px_5()
                .pt_3()
                .flex()
                .items_center()
                .gap_2()
                .child(text("Platform").text_color(rgb(MUTED)))
                .child(
                    button("target-android", "Android", enabled)
                        .when(!ios, |d| d.border_color(rgb(ACCENT)))
                        .on_click(cx.listener(|v, _, _, cx| {
                            if v.session_busy()
                                || v.target_switch.is_some()
                                || v.emulators.job.is_some()
                                || v.simulators.job.is_some()
                            {
                                return;
                            }
                            v.simulators.open = false;
                            v.emulators.open = true;
                            v.emulator_job(super::emulators::Job::Refresh, cx);
                            cx.notify();
                        })),
                )
                .child(
                    button("target-ios", "iOS", enabled)
                        .when(ios, |d| d.border_color(rgb(ACCENT)))
                        .on_click(cx.listener(|v, _, _, cx| {
                            if v.session_busy()
                                || v.target_switch.is_some()
                                || v.emulators.job.is_some()
                                || v.simulators.job.is_some()
                            {
                                return;
                            }
                            v.emulators.open = false;
                            v.simulators.open = true;
                            v.simulator_job(Job::Refresh, cx);
                            cx.notify();
                        })),
                )
                .child(
                    text("One emulator or simulator runs at a time.")
                        .text_sm()
                        .text_color(rgb(MUTED)),
                ),
        );
        if !ios {
            let mut physical = div().px_5().pt_2().flex().gap_2();
            for (i, d) in
                self.devices.iter().enumerate().filter(|(_, d)| {
                    !waru_ios::is_ios(&d.serial) && !d.serial.starts_with("emulator-")
                })
            {
                let serial = d.serial.clone();
                let ready = enabled && d.state == ConnectionState::Ready;
                physical = physical.child(
                    button(
                        ("physical-device", i),
                        format!("Connect {}", d.model),
                        ready,
                    )
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if ready {
                            v.emulators.open = false;
                            v.choose_device(serial.clone(), cx);
                        }
                    })),
                );
            }
            panel = panel.child(physical);
        }
        panel.child(if ios {
            self.simulator_panel(cx)
        } else {
            self.emulator_panel(cx)
        })
    }
}

impl Inspector {
    pub(super) fn simulator_smoke_fixture(&mut self, cx: &mut Context<Self>) {
        self.emulators.open = false;
        self.simulators.open = true;
        self.simulators.inventory = Inventory {
            devices: vec![waru_ios::Simulator {
                serial: "ios:DC734379-87CC-42F7-9F55-3106F8D86D42".into(),
                name: "iPhone demo".into(),
                runtime: "iOS 17.5".into(),
                booted: false,
            }],
            runtimes: vec![waru_ios::Choice {
                id: "runtime-demo".into(),
                name: "iOS 17.5".into(),
            }],
            device_types: vec![waru_ios::Choice {
                id: "type-demo".into(),
                name: "iPhone demo".into(),
            }],
        };
        cx.notify();
    }
}
