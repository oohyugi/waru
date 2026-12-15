use super::*;
use gpui_component::input::Input as TextField;
use waru_android::avd::{EmulatorManager, Inventory, Profile, RunningEmulator, host_abi};

pub(super) struct Emulators {
    pub open: bool,
    pub job: Option<Cancellation>,
    manager: EmulatorManager,
    inventory: Inventory,
    catalog: Vec<String>,
    owned: Vec<RunningEmulator>,
    fields: Vec<Entity<InputState>>,
    editing: Option<String>,
    confirm_delete: Option<String>,
    message: String,
}
const LABELS: [&str; 9] = [
    "Profile name",
    "System image",
    "Width (px)",
    "Height (px)",
    "Density (dpi)",
    "RAM (MB)",
    "CPU cores",
    "Heap (MB)",
    "Storage (GB)",
];
fn values(p: &Profile) -> Vec<String> {
    vec![
        p.name.clone(),
        p.system_image.clone(),
        p.width.to_string(),
        p.height.to_string(),
        p.density.to_string(),
        p.ram_mb.to_string(),
        p.cores.to_string(),
        p.heap_mb.to_string(),
        p.disk_gb.to_string(),
    ]
}
impl Emulators {
    pub fn new(window: &mut Window, cx: &mut Context<Inspector>) -> Self {
        Self {
            open: false,
            job: None,
            manager: EmulatorManager::discover(AdbInspector::discover()),
            inventory: Inventory::default(),
            catalog: vec![],
            owned: vec![],
            fields: values(&Profile::default())
                .into_iter()
                .map(|v| cx.new(|cx| InputState::new(window, cx).default_value(v)))
                .collect(),
            editing: None,
            confirm_delete: None,
            message: "Choose a profile or create your own emulator.".into(),
        }
    }
    fn profile(&self, cx: &App) -> core::Result<Profile> {
        let fields: Vec<_> = self
            .fields
            .iter()
            .map(|f| f.read(cx).value().trim().to_owned())
            .collect();
        let number = |i: usize| {
            fields[i].parse::<u32>().map_err(|_| {
                core::InspectError::new("profile", format!("{}: enter a whole number", LABELS[i]))
            })
        };
        let p = Profile {
            name: fields[0].clone(),
            system_image: fields[1].clone(),
            width: number(2)?,
            height: number(3)?,
            density: number(4)?,
            ram_mb: number(5)?,
            cores: number(6)?,
            heap_mb: number(7)?,
            disk_gb: number(8)?,
        };
        p.validate()?;
        Ok(p)
    }
}
pub(super) enum Job {
    Refresh,
    Catalog,
    Install(String),
    Save(Profile, bool),
    Open(String),
    Stop(String, String),
    Delete(String),
}
impl Inspector {
    pub fn smoke_emulators(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let profile = Profile::default();
        self.emulators.open = true;
        self.emulators.inventory = Inventory {
            avds: vec![
                waru_android::avd::Avd {
                    name: profile.avd_name(),
                    serial: None,
                    profile: Some(profile.clone()),
                },
                waru_android::avd::Avd {
                    name: "existing_external".into(),
                    serial: Some("emulator-5554".into()),
                    profile: None,
                },
            ],
            profiles: vec![profile.clone()],
            images: vec![profile.system_image.clone()],
            devices: vec![],
        };
        self.emulator_form(profile.clone(), false, window, cx);
        assert_eq!(self.emulators.profile(cx).unwrap(), profile);
        self.emulators.fields[2].update(cx, |s, cx| s.set_value("invalid", window, cx));
        assert!(self.emulators.profile(cx).is_err());
        self.emulator_form(profile, true, window, cx);
        cx.spawn_in(window,async move |this,cx| {
            cx.background_executor().timer(Duration::from_millis(600)).await;
            cx.update(|window,cx| {
                this.update(cx,|v,cx| {
                    assert!(v.emulators.open && v.emulators.editing.is_some());
                    assert_eq!(v.emulators.inventory.avds.len(),2);
                    v.emulator_form(Profile::default(),false,window,cx);
                }).unwrap();
            }).unwrap();
            cx.background_executor().timer(Duration::from_millis(400)).await;
            this.update(cx,|v,cx|v.simulator_smoke_fixture(cx)).unwrap();
            cx.background_executor().timer(Duration::from_millis(400)).await;
            eprintln!("EMULATOR UI SMOKE PASS: profile form, validation, edit/create modes, stopped/external AVD controls, unified platform picker and iOS simulator form rendered; no SDK mutations");
            cx.update(|_,cx|cx.quit()).unwrap();
        }).detach();
    }
    fn emulator_locked(&self) -> bool {
        self.session_busy()
            || self.running.is_some()
            || self.scanning
            || self.live_pending
            || self.simulators.job.is_some()
            || self.target_switch.is_some()
    }
    fn emulator_form(
        &mut self,
        profile: Profile,
        editing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.emulators.job.is_some() {
            return;
        }
        self.emulators.editing = editing.then(|| profile.name.clone());
        for (state, value) in self.emulators.fields.iter().zip(values(&profile)) {
            state.update(cx, |s, cx| s.set_value(value, window, cx));
        }
        self.emulators.confirm_delete = None;
        cx.notify();
    }
    pub(super) fn emulator_job(&mut self, job: Job, cx: &mut Context<Self>) {
        if self.emulators.job.is_some() || self.emulator_locked() {
            return;
        }
        let message = match &job {
            Job::Refresh => "Looking for Android emulators…",
            Job::Catalog => "Loading available system images…",
            Job::Install(_) => {
                "Installing system image… This can take several minutes. Logs are in the folder shown below."
            }
            Job::Save(_, _) => "Saving profile and configuring AVD…",
            Job::Open(_) => {
                "Booting emulator without a window… It will open in Live when Android is ready."
            }
            Job::Stop(_, _) => "Stopping emulator…",
            Job::Delete(_) => "Deleting emulator and its data…",
        };
        if let Job::Stop(_, serial) = &job
            && self.serial.as_ref() == Some(serial)
        {
            self.stop_live();
            self.serial = None;
            self.generation += 1;
            self.clear_snapshot(cx);
        }
        if matches!(&job, Job::Open(_)) {
            self.stop_live();
            self.serial = None;
            self.clear_snapshot(cx);
        }
        let cancel = Cancellation::default();
        self.emulators.job = Some(cancel.clone());
        self.emulators.message = message.into();
        self.emulators.confirm_delete = None;
        cx.notify();
        let manager = self.emulators.manager.clone();
        let devices = self.driver.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut running = None;
                    let mut catalog = None;
                    let mut stopped = None;
                    let mut saved = false;
                    match job {
                        Job::Refresh => {}
                        Job::Catalog => catalog = Some(manager.available_images(&cancel)?),
                        Job::Install(image) => manager.install_image(&image, &cancel)?,
                        Job::Save(profile, editing) => {
                            manager.save_profile(&profile, editing, &cancel)?;
                            saved = true;
                        }
                        Job::Open(name) => {
                            devices.stop_other_targets(None, &cancel)?;
                            running = Some(manager.start(&name, &cancel)?);
                        }
                        Job::Stop(name, serial) => {
                            manager.stop(&name, &serial, &cancel)?;
                            stopped = Some(serial);
                        }
                        Job::Delete(name) => manager.delete(&name, &cancel)?,
                    }
                    let inventory = manager.inventory(&cancel)?;
                    Ok::<_, core::InspectError>((inventory, running, catalog, stopped, saved))
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.emulators.job = None;
                match result {
                    Err(e) => v.emulators.message = e.to_string(),
                    Ok((inventory, running, catalog, stopped, saved)) => {
                        v.devices.retain(|d| waru_ios::is_ios(&d.serial));
                        v.devices.extend(inventory.devices.clone());
                        v.emulators.inventory = inventory;
                        if let Some(catalog) = catalog {
                            v.emulators.catalog = catalog;
                        }
                        if let Some(serial) = stopped {
                            v.emulators.owned.retain(|e| e.serial != serial);
                        }
                        v.emulators.message =
                            "Ready. Open in Waru starts without a separate emulator window.".into();
                        if saved {
                            v.emulators.editing =
                                Some(v.emulators.fields[0].read(cx).value().trim().to_owned());
                            v.emulators.message =
                                "Profile saved. Select Open in Waru to boot it.".into();
                        }
                        if let Some(running) = running {
                            let serial = running.serial.clone();
                            v.emulators.owned.push(running);
                            v.emulators.open = false;
                            v.stop_live();
                            v.serial = None;
                            v.choose_device(serial, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn emulator_panel(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.emulators.job.is_some();
        let enabled = !busy && !self.emulator_locked();
        let editing = self.emulators.editing.is_some();
        let mut form = div()
            .id("emulator-form")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        for (i, (label, field)) in LABELS.iter().zip(&self.emulators.fields).enumerate() {
            form = form.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(text(*label).text_xs().text_color(rgb(MUTED)))
                    .child(
                        TextField::new(field)
                            .disabled(!enabled || (editing && [0, 1, 8].contains(&i))),
                    ),
            );
        }
        form = form.child(text("Width > height creates a landscape device. Image and storage are fixed after creation; use a new profile to change them.").text_xs().text_color(rgb(MUTED)))
            .child(button("emulator-save", if editing { "Save changes" } else { "Create emulator" }, enabled)
                .on_click(cx.listener(|v,_,_,cx| {
                    if !v.emulator_locked() && v.emulators.job.is_none() {
                        match v.emulators.profile(cx) {
                            Ok(p) => v.emulator_job(Job::Save(p,v.emulators.editing.is_some()),cx),
                            Err(e) => { v.emulators.message=e.to_string(); cx.notify(); }
                        }
                    }
                })));
        let mut avds = div().flex().flex_col().gap_3();
        if self.emulators.inventory.avds.is_empty() {
            avds = avds.child(
                text("No AVDs found. Choose an installed image and create your first emulator.")
                    .text_sm()
                    .text_color(rgb(MUTED)),
            );
        }
        for (i, avd) in self.emulators.inventory.avds.iter().enumerate() {
            let name = avd.name.clone();
            let owned = self
                .emulators
                .owned
                .iter()
                .any(|p| p.serial == avd.serial.clone().unwrap_or_default());
            let subtitle = avd
                .serial
                .as_ref()
                .map(|s| {
                    format!(
                        "{s} · {}",
                        if owned {
                            "opened by Waru"
                        } else {
                            "running externally; stop then reopen for Waru only"
                        }
                    )
                })
                .unwrap_or_else(|| "Stopped".into());
            let mut controls = div().flex().gap_2().flex_wrap();
            if let Some(serial) = &avd.serial {
                let serial = serial.clone();
                controls = controls.child(
                    button(("emulator-connect", i), "Connect", enabled).on_click(cx.listener(
                        move |v, _, _, cx| {
                            if !v.emulator_locked() && v.emulators.job.is_none() {
                                v.emulators.open = false;
                                v.stop_live();
                                v.serial = None;
                                v.choose_device(serial.clone(), cx);
                            }
                        },
                    )),
                );
                let serial = avd.serial.clone().unwrap();
                let name = name.clone();
                controls = controls.child(button(("emulator-stop", i), "Stop", enabled).on_click(
                    cx.listener(move |v, _, _, cx| {
                        v.emulator_job(Job::Stop(name.clone(), serial.clone()), cx)
                    }),
                ));
            } else {
                let name = name.clone();
                controls = controls.child(
                    button(("emulator-open", i), "Open in Waru", enabled).on_click(
                        cx.listener(move |v, _, _, cx| v.emulator_job(Job::Open(name.clone()), cx)),
                    ),
                );
            }
            if let Some(profile) = &avd.profile {
                let profile = profile.clone();
                let stopped = avd.serial.is_none();
                controls = controls.child(
                    button(("emulator-edit", i), "Edit profile", enabled && stopped).on_click(
                        cx.listener(move |v, _, window, cx| {
                            if stopped && !v.emulator_locked() {
                                v.emulator_form(profile.clone(), true, window, cx);
                            }
                        }),
                    ),
                );
            }
            let confirm = self.emulators.confirm_delete.as_deref() == Some(&name);
            let stopped = avd.serial.is_none();
            let deleting = name.clone();
            controls = controls.child(
                button(
                    ("emulator-delete", i),
                    if confirm {
                        "Confirm delete + data"
                    } else {
                        "Delete"
                    },
                    enabled && stopped,
                )
                .when(confirm, |d| d.text_color(rgb(RECORD)))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if stopped && !v.emulator_locked() && v.emulators.job.is_none() {
                        if v.emulators.confirm_delete.as_ref() == Some(&deleting) {
                            v.emulator_job(Job::Delete(deleting.clone()), cx);
                        } else {
                            v.emulators.confirm_delete = Some(deleting.clone());
                            cx.notify();
                        }
                    }
                })),
            );
            avds = avds.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .rounded_md()
                    .child(text(name).font_weight(FontWeight::SEMIBOLD))
                    .child(text(subtitle).text_xs().text_color(rgb(MUTED)))
                    .child(controls),
            );
        }
        for (i, p) in self.emulators.inventory.profiles.iter().enumerate() {
            if !self
                .emulators
                .inventory
                .avds
                .iter()
                .any(|a| a.name == p.avd_name())
            {
                let p = p.clone();
                avds = avds.child(
                    button(
                        ("emulator-recreate", i),
                        format!("Recreate {} (AVD missing)", p.name),
                        enabled,
                    )
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.emulator_job(Job::Save(p.clone(), true), cx)
                    })),
                );
            }
        }
        let mut images = div().flex().flex_col().gap_2();
        let mut all_images = self.emulators.inventory.images.clone();
        all_images.extend(self.emulators.catalog.clone());
        all_images.sort();
        all_images.dedup();
        for (i, image) in all_images.iter().enumerate() {
            let installed = self.emulators.inventory.images.contains(image);
            let selected = self.emulators.fields[1].read(cx).value().as_str() == image;
            let value = image.clone();
            let mut row = div().flex().gap_2().items_center().child(
                button(
                    ("emulator-image", i),
                    format!(
                        "{} · {}",
                        image.trim_start_matches("system-images;"),
                        if installed { "installed" } else { "download" }
                    ),
                    enabled && !editing,
                )
                .when(selected, |d| {
                    d.border_color(rgb(ACCENT)).text_color(rgb(ACCENT))
                })
                .on_click(cx.listener(move |v, _, window, cx| {
                    if v.emulators.job.is_none() && v.emulators.editing.is_none() {
                        v.emulators.fields[1]
                            .update(cx, |s, cx| s.set_value(value.clone(), window, cx));
                        cx.notify();
                    }
                })),
            );
            if !installed {
                let value = image.clone();
                row = row.child(
                    button(("emulator-install", i), "Install", enabled).on_click(cx.listener(
                        move |v, _, _, cx| v.emulator_job(Job::Install(value.clone()), cx),
                    )),
                );
            }
            images = images.child(row);
        }
        div().flex_1().min_h_0().flex().flex_col().p_4().gap_3()
            .child(div().flex().gap_3().items_center().flex_wrap()
                .child(text("Emulators").text_xl().font_weight(FontWeight::BOLD))
                .child(button("emulator-refresh","Refresh",enabled).on_click(cx.listener(|v,_,_,cx|v.emulator_job(Job::Refresh,cx))))
                .child(button("emulator-new","New profile",enabled).on_click(cx.listener(|v,_,window,cx|v.emulator_form(Profile::default(),false,window,cx))))
                .child(button("emulator-back","Back to device",!busy).on_click(cx.listener(|v,_,_,cx| {if v.emulators.job.is_none() {v.emulators.open=false;cx.notify();}})))
                .when(busy,|d|d.child(button("emulator-cancel","Cancel operation",true).on_click(cx.listener(|v,_,_,cx| {
                    if let Some(c)=&v.emulators.job {c.cancel();v.emulators.message="Cancelling…".into();cx.notify();}
                }))))
            )
            .child(text(self.emulators.message.clone()).text_sm().text_color(rgb(ACCENT)))
            .child(text(format!("SDK: {} · ABI: {} · Logs: {}",self.emulators.manager.sdk.display(),host_abi(),self.emulators.manager.data_home.join("logs").display())).text_xs().text_color(rgb(MUTED)))
            .child(div().flex_1().min_h_0().flex().gap_5()
                .child(div().w(px(350.)).flex_none().flex().flex_col().gap_2().child(text(if editing{"Edit profile"}else{"Create emulator"})).child(form))
                .child(div().id("emulator-list").flex_1().min_w_0().overflow_y_scroll().flex().flex_col().gap_3()
                    .child(avds)
                    .child(text("System images").font_weight(FontWeight::SEMIBOLD))
                    .child(button("emulator-catalog","Find downloadable images",enabled).on_click(cx.listener(|v,_,_,cx|v.emulator_job(Job::Catalog,cx))))
                    .child(text("Select an installed image, or download one. SDK licenses must already be accepted using sdkmanager --licenses.").text_xs().text_color(rgb(MUTED)))
                    .child(images)))
    }
}
