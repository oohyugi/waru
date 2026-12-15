mod app_picker;
mod emulators;
mod features_panel;
mod hierarchy_tree;
mod install;
mod live;
mod preview;
mod properties;
mod recorder;
mod replay;
mod scenario_editor;
mod session_actions;
mod simulators;
mod smoke;
mod workspace;
use gpui_component::input::InputState;
use std::{path::PathBuf, time::Instant};
use waru_android::{
    AdbInspector,
    emulator::{LiveFrame, LiveHandle},
};
use waru_core::session::{ElementCandidate, ManualSession};

use gpui::{prelude::*, *};
use std::{
    cell::Cell,
    collections::HashSet,
    rc::Rc,
    sync::Arc,
    time::{Duration, SystemTime},
};
use waru_core::{
    self as core, Cancellation, CaptureOutcome, ConnectionState, Device, DeviceInspector,
    Hierarchy, RequestId, Timed, ViewportTransform,
};

const BG: u32 = 0x101917;
const PANEL: u32 = 0x17221f;
const BORDER: u32 = 0x2b3933;
const TEXT: u32 = 0xe6eee9;
const MUTED: u32 = 0x9dac9f;
const ACCENT: u32 = 0xc5ef93;
const RECORD: u32 = 0xe79888;
/// Needs attention but did not fail: a result outdated by later edits.
const WARN: u32 = 0xe3c27a;
fn text(s: impl Into<SharedString>) -> Div {
    div().child(s.into())
}
fn section(title: &str, subtitle: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_4()
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(
            text(title.to_string())
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(text(subtitle).text_xs().text_color(rgb(MUTED)))
}
fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(BORDER))
        .text_sm()
        .child(label.into())
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(rgb(0x293a31)))
        })
        .when(!enabled, |d| d.opacity(0.4))
}
fn time_label(t: SystemTime) -> String {
    let sec = t
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        % 86400;
    format!(
        "{:02}:{:02}:{:02} UTC",
        sec / 3600,
        (sec / 60) % 60,
        sec % 60
    )
}

pub struct Inspector {
    driver: Arc<crate::devices::Devices>,
    simulators: simulators::Simulators,
    target_switch: Option<Cancellation>,
    install_job: Option<Cancellation>,
    replay: Option<replay::ReplayRun>,
    devices: Vec<Device>,
    emulators: emulators::Emulators,
    serial: Option<String>,
    scanning: bool,
    generation: u64,
    running: Option<(RequestId, Cancellation)>,
    snapshot: Option<Arc<CaptureOutcome>>,
    render_image: Option<Arc<RenderImage>>,
    expanded: HashSet<usize>,
    selected: Option<usize>,
    candidates: Vec<usize>,
    scroll: UniformListScrollHandle,
    transform: Rc<Cell<Option<ViewportTransform>>>,
    status: String,
    copy_status: String,
    demo: bool,
    stale: bool,
    live: Option<LiveHandle>,
    live_pending: bool,
    live_epoch: u64,
    live_error: bool,
    live_frame: Option<Arc<LiveFrame>>,
    inspect_mode: bool,
    gesture: Option<live::Gesture>,
    /// A tap made while recording before the element map was ready: sent once the
    /// map names its element (or after a short deadline).
    held_tap: Option<live::HeldTap>,
    held_seq: u64,
    action_tree: Option<(Arc<Hierarchy>, u64, Instant)>,
    /// Live frame the action tree was verified against; touches resolve targets
    /// only while the screen still matches it.
    action_frame: Option<Arc<LiveFrame>>,
    tree_pending: bool,
    inspect_queued: bool,
    tree_counter: u64,
    input_revision: u64,
    last_tree: Instant,
    /// Frame the screen is being compared against to decide it has settled, and
    /// since when it has matched; dumps during animations overload the device.
    settle_ref: Option<Arc<LiveFrame>>,
    settled_since: Instant,
    /// Wait between background dumps, doubled after each rejected or failed one.
    tree_backoff: Duration,
    /// In-flight background dump and the frame it started on; cancelled as soon
    /// as its result could no longer be used.
    tree_job: Option<(Cancellation, Option<Arc<LiveFrame>>)>,
    last_input: Instant,
    focused_candidate: Option<ElementCandidate>,
    /// Live clicks mark the element as an expected result instead of tapping it.
    assert_mode: bool,
    /// Recording kind chosen before Start: evidence only, no scenario.
    evidence_only: bool,
    /// Launcher apps of `apps_for`, as (package, label).
    apps: Vec<(String, String)>,
    apps_for: Option<String>,
    apps_loading: bool,
    apps_error: Option<String>,
    /// App opened from a clean state when a recording starts; `None` records from
    /// the current screen.
    record_app: Option<(String, String)>,
    app_picker_open: bool,
    app_filter: Entity<InputState>,
    opening_app: bool,
    /// For work that needs the window outside of render (loading the editor).
    window_handle: AnyWindowHandle,
    /// Popup marking: the next click on the screen names the popup (nothing is sent).
    popup_pick: bool,
    /// A popup was marked; the next tap or Back closes it and completes the rule.
    popup_waiting: bool,
    /// Assert mode: the element under the cursor (native coordinates) and the
    /// sentence it would add, `None` when it cannot be named.
    assert_hover: Option<(core::Rect, Option<String>)>,
    /// Elements asserted on the current element map: (map generation, bounds).
    assert_marks: Vec<(u64, core::Rect)>,
    recording: Option<recorder::ActiveRecording>,
    record_pending: bool,
    saving: bool,
    last_session: Option<ManualSession>,
    last_output: Option<PathBuf>,
    manual_result: String,
    panel_tab: u8,
    text_parameter: u64,
    session_title: Entity<InputState>,
    /// Shown once Start recording was pressed without a title.
    title_error: bool,
    ac_input: Entity<InputState>,
    note_input: Entity<InputState>,
    text_input: Entity<InputState>,
    /// Editor for the saved recording's `scenario.id.feature`.
    scenario_editor: Entity<InputState>,
    /// The file's text as last loaded or saved; `None` until a saved recording's
    /// scenario is loaded into the editor.
    scenario_saved: Option<String>,
    /// Set when a recording was saved: the next render loads its scenario file.
    scenario_reload: bool,
    /// The saved scenario as editable rows.
    scenario_rows: scenario_editor::ScenarioRows,
    /// "Edit as text": one editor for the whole file instead of rows.
    scenario_text_mode: bool,
    /// Project list and the open project; `None` when it could not be loaded
    /// (and in the smoke test), so sessions go to `./recordings`.
    workspace: Option<core::project::Workspace>,
    project_menu_open: bool,
    /// Sessions of the open project, newest first.
    sessions: Vec<core::project::SessionSummary>,
    session_search: Entity<InputState>,
    sessions_sidebar: bool,
    /// Menu, rename form or Trash confirmation open under one session row.
    session_action: Option<session_actions::SessionAction>,
    rename_title: Entity<InputState>,
    rename_ac: Entity<InputState>,
    /// Tags field of the scenario forms ("smoke, regresi").
    form_tags: Entity<InputState>,
    /// A duplicate is being copied.
    session_job: bool,
    /// Features of the open project, by title.
    features: Vec<core::feature::FeatureSummary>,
    /// Features shown open in the tree.
    feature_open: HashSet<PathBuf>,
    /// The scenario picked in the tree: feature file and scenario id.
    selected_scenario: Option<(PathBuf, String)>,
    /// Form, menu or confirmation open in the Features tree.
    tree_action: Option<features_panel::TreeAction>,
    /// Platforms chosen in the open feature or scenario form.
    form_platforms: Vec<core::feature::Platform>,
    /// The scenario form's "All": run on every platform of the feature.
    form_all_platforms: bool,
    evidence_open: bool,
    /// Record was pressed once for a scenario that already has steps; the
    /// next press replaces them.
    rerecord_armed: Option<(PathBuf, String)>,
    /// "Run all" of one feature: its scenarios run one after another.
    run_all: Option<replay::RunAll>,
}
impl Drop for Inspector {
    fn drop(&mut self) {
        if let Some(cancel) = &self.emulators.job {
            cancel.cancel();
        }
        if let Some((_, c)) = &self.running {
            c.cancel();
        }
        self.stop_live();
        if let Some(cancel) = &self.install_job {
            cancel.cancel();
        }
        if let Some(cancel) = &self.target_switch {
            cancel.cancel();
        }
        if let Some(cancel) = &self.simulators.job {
            cancel.cancel();
        }
        let ios = self.driver.ios.clone();
        std::thread::spawn(move || ios.stop_owned());
        if let Some(recording) = self.recording.take() {
            std::thread::spawn(move || {
                let _ = recorder::finalize(recording, true);
            });
        }
    }
}
impl Inspector {
    pub(super) fn platform(&self) -> core::feature::Platform {
        crate::devices::Devices::platform(self.serial.as_deref().unwrap_or(""))
    }
    pub fn new(
        adb: AdbInspector,
        demo: bool,
        workspace: Option<core::project::Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            workspace,
            project_menu_open: false,
            sessions: vec![],
            session_search: cx
                .new(|cx| InputState::new(window, cx).placeholder("Search features & scenarios")),
            sessions_sidebar: true,
            session_action: None,
            rename_title: cx.new(|cx| InputState::new(window, cx)),
            rename_ac: cx.new(|cx| {
                InputState::new(window, cx)
                    .multi_line(true)
                    .auto_grow(2, 6)
                    .placeholder("One criterion per line")
            }),
            form_tags: cx.new(|cx| InputState::new(window, cx).placeholder("smoke, regresi")),
            session_job: false,
            features: vec![],
            feature_open: HashSet::new(),
            selected_scenario: None,
            tree_action: None,
            form_platforms: vec![],
            form_all_platforms: true,
            evidence_open: true,
            rerecord_armed: None,
            run_all: None,
            driver: Arc::new(crate::devices::Devices::new(adb)),
            simulators: simulators::Simulators::new(window, cx),
            target_switch: None,
            install_job: None,
            replay: None,
            devices: vec![],
            emulators: emulators::Emulators::new(window, cx),
            serial: None,
            scanning: false,
            generation: 0,
            running: None,
            snapshot: None,
            render_image: None,
            expanded: HashSet::new(),
            selected: None,
            candidates: vec![],
            scroll: UniformListScrollHandle::new(),
            transform: Rc::new(Cell::new(None)),
            status: "Connect an Android device or iOS Simulator to begin.".into(),
            copy_status: String::new(),
            demo,
            stale: false,
            live: None,
            live_pending: false,
            live_epoch: 0,
            live_error: false,
            live_frame: None,
            inspect_mode: true,
            gesture: None,
            held_tap: None,
            held_seq: 0,
            action_tree: None,
            action_frame: None,
            tree_pending: false,
            inspect_queued: false,
            tree_counter: 0,
            input_revision: 0,
            last_tree: Instant::now(),
            settle_ref: None,
            settled_since: Instant::now(),
            tree_backoff: live::TREE_BACKOFF_MIN,
            tree_job: None,
            last_input: Instant::now(),
            focused_candidate: None,
            assert_mode: false,
            evidence_only: false,
            apps: vec![],
            apps_for: None,
            apps_loading: false,
            apps_error: None,
            record_app: None,
            app_picker_open: false,
            app_filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter apps")),
            opening_app: false,
            window_handle: window.window_handle(),
            popup_pick: false,
            popup_waiting: false,
            assert_hover: None,
            assert_marks: Vec::new(),
            recording: None,
            record_pending: false,
            saving: false,
            last_session: None,
            last_output: None,
            manual_result: "not_assessed".into(),
            panel_tab: 0,
            text_parameter: 0,
            session_title: cx.new(|cx| {
                InputState::new(window, cx).placeholder("e.g. Ganti bahasa sistem dari Settings")
            }),
            title_error: false,
            scenario_editor: cx.new(|cx| {
                // Plain multi-line input: gpui-component's code editor rendered no
                // text in this app.
                InputState::new(window, cx).multi_line(true).rows(16)
            }),
            scenario_saved: None,
            scenario_reload: false,
            scenario_rows: Default::default(),
            scenario_text_mode: false,
            ac_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .multi_line(true)
                    .auto_grow(3, 8)
                    .placeholder("One criterion per line")
            }),
            note_input: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Note what you see (a screenshot is saved)")
            }),
            text_input: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Type text for the focused device field")
            }),
        };
        // Enter in the device text field sends it, like the Send button.
        cx.subscribe_in(
            &view.text_input,
            window,
            |view, _, event: &gpui_component::input::InputEvent, window, cx| {
                if let gpui_component::input::InputEvent::PressEnter { .. } = event {
                    view.send_text(window, cx);
                }
            },
        )
        .detach();
        cx.subscribe(&view.session_search, |_, _, event, cx| {
            if let gpui_component::input::InputEvent::Change = event {
                cx.notify();
            }
        })
        .detach();
        // Enter in the rename field saves.
        cx.subscribe_in(
            &view.rename_title,
            window,
            |view, _, event: &gpui_component::input::InputEvent, window, cx| {
                if let gpui_component::input::InputEvent::PressEnter { .. } = event {
                    if view.tree_action.is_some() {
                        view.submit_tree_form(cx);
                    } else {
                        view.save_rename(window, cx);
                    }
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &view.form_tags,
            window,
            |view, _, event: &gpui_component::input::InputEvent, _, cx| {
                if let gpui_component::input::InputEvent::PressEnter { .. } = event {
                    view.submit_tree_form(cx);
                }
            },
        )
        .detach();
        view.refresh_sessions();
        // Start with every feature open: the tree is the project's test plan.
        view.feature_open = view.features.iter().map(|f| f.path.clone()).collect();
        if demo {
            view.load_demo(cx)
        } else {
            view.scan(cx)
        }
        view
    }
    fn scan(&mut self, cx: &mut Context<Self>) {
        if self.scanning
            || self.emulators.job.is_some()
            || self.running.is_some()
            || self.recording.is_some()
            || self.record_pending
            || self.saving
            || self.target_switch.is_some()
            || self.simulators.job.is_some()
            || self.emulators.job.is_some()
            || self.replay_running()
        {
            return;
        }
        self.stop_live();
        self.demo = false;
        self.scanning = true;
        self.status = "Looking for Android devices and iOS Simulators…".into();
        cx.notify();
        let driver = self.driver.clone();
        cx.spawn(async move |this,cx| {
            let result=cx.background_executor().spawn(async move {driver.list_devices(&Cancellation::default())}).await;
            let _=this.update(cx,|view,cx| {
                view.scanning=false;
                match result {
                    Ok(devices)=>{
                        view.devices=devices;
                        if !view.devices.iter().any(|d|view.serial.as_deref()==Some(&d.serial)&&d.state==ConnectionState::Ready){
                            view.generation+=1;view.serial=None;view.clear_snapshot(cx);
                        }
                        let ready:Vec<_>=view.devices.iter().filter(|d|d.state==ConnectionState::Ready).collect();
                        if let Some(serial)=view.serial.clone() {view.choose_device(serial,cx);}
                        else if ready.len()==1 {let serial=ready[0].serial.clone();view.choose_device(serial,cx);}
                        else {view.status=if view.devices.is_empty(){"No devices found. Start an Android emulator or iOS Simulator, or connect an authorized Android device.".into()}else{"Choose a ready device, then refresh its screen.".into()};}
                    }
                    Err(e)=>view.status=e.to_string(),
                }
                cx.notify();
            });
        }).detach();
    }
    fn clear_snapshot(&mut self, cx: &mut Context<Self>) {
        if let Some(image) = self.render_image.take() {
            cx.drop_image(image, None);
        }
        self.snapshot = None;
        self.selected = None;
        self.candidates.clear();
        self.expanded.clear();
        self.transform.set(None);
    }
    fn choose_device(&mut self, serial: String, cx: &mut Context<Self>) {
        if self.session_busy()
            || self.target_switch.is_some()
            || self.emulators.job.is_some()
            || self.simulators.job.is_some()
        {
            return;
        }
        self.stop_live();
        if let Some((_, cancel)) = self.running.take() {
            cancel.cancel();
        }
        self.serial = None;
        self.generation += 1;
        self.clear_snapshot(cx);
        let cancel = Cancellation::default();
        self.target_switch = Some(cancel.clone());
        self.status = "Stopping other emulators and simulators before connecting…".into();
        let devices = self.driver.clone();
        cx.spawn(async move |this, cx| {
            let selected = serial.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    devices.stop_other_targets(Some(&selected), &cancel)?;
                    devices.list_devices(&cancel)
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.target_switch = None;
                match result {
                    Ok(devices) => {
                        v.devices = devices;
                        v.finish_choose_device(serial, cx);
                    }
                    Err(e) => v.status = format!("Target switch failed: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn finish_choose_device(&mut self, serial: String, cx: &mut Context<Self>) {
        if self.recording.is_some()
            || self.emulators.job.is_some()
            || self.simulators.job.is_some()
            || self.replay_running()
            || self.record_pending
            || self.saving
            || self.serial.as_ref() == Some(&serial)
        {
            return;
        }
        self.stop_live();
        if let Some((_, cancel)) = &self.running {
            cancel.cancel();
        }
        self.generation += 1;
        self.serial = Some(serial);
        self.apps.clear();
        self.apps_for = None;
        self.record_app = None;
        self.demo = false;
        self.clear_snapshot(cx);
        self.status = "Device selected. Connect Live or inspect its screen.".into();
        if self
            .serial
            .as_deref()
            .is_some_and(|s| s.starts_with("emulator-") || waru_ios::is_ios(s))
        {
            self.start_live(cx);
        }
        cx.notify();
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.tree_pending {
            self.pointer_up(None, cx);
            self.inspect_queued = true;
            self.inspect_mode = true;
            self.status = "Waiting for the current hierarchy capture before inspecting…".into();
            cx.notify();
            return;
        }
        if self.running.is_some() || self.scanning || self.live_pending {
            return;
        }
        if self.demo {
            self.load_demo(cx);
            return;
        }
        let Some(serial) = self.serial.clone() else {
            return;
        };
        self.pointer_up(None, cx);
        self.inspect_mode = true;
        self.panel_tab = 0;
        self.generation += 1;
        let request = RequestId {
            serial,
            generation: self.generation,
        };
        let cancel = Cancellation::default();
        self.stale = true;
        self.running = Some((request.clone(), cancel.clone()));
        self.selected = None;
        self.candidates.clear();
        self.transform.set(None);
        self.copy_status.clear();
        self.status = "Capturing hierarchy, then screenshot. Keep the device screen still…".into();
        cx.notify();
        let driver = self.driver.clone();
        cx.spawn(async move |this, cx| {
            let (outcome, image) = cx
                .background_executor()
                .spawn(async move {
                    let outcome = core::capture(driver.as_ref(), request, &cancel);
                    let image = make_render_image(&outcome);
                    (outcome, image)
                })
                .await;
            let _ = this.update(cx, |view, cx| view.finish_capture(outcome, image, cx));
        })
        .detach();
    }
    fn finish_capture(
        &mut self,
        outcome: CaptureOutcome,
        image: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        if !self
            .running
            .as_ref()
            .is_some_and(|(r, _)| r == &outcome.request)
        {
            return;
        }
        let was_cancelled = self.running.as_ref().is_some_and(|(_, c)| c.is_cancelled());
        self.running = None;
        if outcome.request.generation != self.generation
            || self.serial.as_ref() != Some(&outcome.request.serial)
        {
            cx.notify();
            return;
        }
        if outcome.cancelled || was_cancelled {
            self.status =
                "Capture cancelled. Refresh when ready; previous snapshot is stale.".into();
            cx.notify();
            return;
        }
        eprintln!(
            "[waru] capture #{}: hierarchy={}, screenshot={}, duration={:.2}s",
            outcome.request.generation,
            match &outcome.hierarchy {
                Ok(h) => h.value.nodes.len().to_string(),
                Err(e) => format!("error ({e})"),
            },
            match &outcome.screenshot {
                Ok(_) => "ok".to_string(),
                Err(e) => format!("error ({e})"),
            },
            outcome.duration.as_secs_f32()
        );
        self.apply_outcome(outcome, image, cx);
    }
    fn apply_outcome(
        &mut self,
        outcome: CaptureOutcome,
        image: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        self.clear_snapshot(cx);
        self.stale = false;
        let mut messages = vec![];
        if let Err(e) = &outcome.hierarchy {
            messages.push(format!("Hierarchy unavailable — {e}"));
        }
        if let Err(e) = &outcome.screenshot {
            messages.push(format!("Screenshot unavailable — {e}"));
        }
        if messages.is_empty() {
            messages.push(if outcome.mapping_available(){"Snapshot ready. Click the screen or choose a tree node. Refresh after navigating on the device.".into()}else{"Snapshot ready; coordinate mapping unavailable. MVP 0 supports portrait/default display. Tree properties remain available.".into()});
        }
        self.status = messages.join(" · ");
        if let Ok(tree) = &outcome.hierarchy {
            self.expanded.extend(
                tree.value
                    .nodes
                    .iter()
                    .filter(|n| n.depth < 3)
                    .map(|n| n.id),
            );
        }
        if let Ok(tree) = &outcome.hierarchy {
            self.tree_counter += 1;
            self.action_tree = Some((
                Arc::new(tree.value.clone()),
                self.tree_counter,
                Instant::now(),
            ));
            self.action_frame = self.live.as_ref().and_then(|l| l.latest());
        }
        self.render_image = image;
        self.snapshot = Some(Arc::new(outcome));
        cx.notify();
    }
    fn load_demo(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some()
            || self.scanning
            || self.recording.is_some()
            || self.record_pending
            || self.saving
        {
            return;
        }
        self.stop_live();
        self.inspect_mode = true;
        self.generation += 1;
        self.demo = true;
        self.serial = Some("demo".into());
        let (image, tree) = waru_android::fixture().expect("valid bundled demo fixture");
        let started = SystemTime::now();
        let outcome = CaptureOutcome {
            request: RequestId {
                serial: "demo".into(),
                generation: self.generation,
            },
            screenshot: Ok(Timed {
                value: image,
                started,
                duration: Duration::ZERO,
            }),
            hierarchy: Ok(Timed {
                value: tree,
                started,
                duration: Duration::ZERO,
            }),
            started,
            duration: Duration::ZERO,
            cancelled: false,
        };
        let image = make_render_image(&outcome);
        self.apply_outcome(outcome, image, cx);
        self.status="DEMO FIXTURE — synthetic screen, no device connection. Click a block to inspect its node.".into();
    }
    fn tree(&self) -> Option<&Hierarchy> {
        self.snapshot
            .as_ref()?
            .hierarchy
            .as_ref()
            .ok()
            .map(|t| &t.value)
    }
    fn select(&mut self, id: usize, reveal: bool, cx: &mut Context<Self>) {
        if self.running.is_some() || self.stale || !self.inspect_mode {
            return;
        }
        if let Some(tree) = self.tree() {
            if id >= tree.nodes.len() {
                return;
            }
            let mut ancestor = tree.nodes[id].parent;
            let mut ancestors = vec![];
            while let Some(p) = ancestor {
                ancestors.push(p);
                ancestor = tree.nodes[p].parent;
            }
            self.expanded.extend(ancestors);
            self.selected = Some(id);
            self.copy_status.clear();
            if reveal && let Some(tree) = self.tree() {
                let rows = tree.visible_rows(&self.expanded);
                if let Some(i) = rows.iter().position(|n| *n == id) {
                    self.scroll.scroll_to_item(i, ScrollStrategy::Center);
                }
            }
            cx.notify();
        }
    }
    fn pick(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if !self.inspect_mode
            || self.running.is_some()
            || self.stale
            || !self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.mapping_available())
        {
            return;
        }
        let Some(t) = self.transform.get() else {
            return;
        };
        let Some((x, y)) = t.image_point(event.position.x.into(), event.position.y.into()) else {
            return;
        };
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Ok(image) = &snapshot.screenshot else {
            return;
        };
        self.candidates = self
            .tree()
            .unwrap()
            .hits(x, y, image.value.width, image.value.height);
        if let Some(id) = self.candidates.first().copied() {
            self.select(id, true, cx)
        } else {
            self.selected = None;
            cx.notify();
        }
    }
    fn copy_json(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        if let (Some(snapshot), Some(tree), Some(id)) = (&self.snapshot, self.tree(), self.selected)
        {
            let json = serde_json::json!({"request":snapshot.request,"node":tree.nodes[id]});
            cx.write_to_clipboard(ClipboardItem::new_string(
                serde_json::to_string_pretty(&json).unwrap(),
            ));
            self.copy_status = "Properties copied".into();
            cx.notify();
        }
    }
}
impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.scenario_reload) {
            self.load_scenario_file(window, cx);
        }
        let busy = self.running.is_some();
        let locked = self.session_busy()
            || self.emulators.job.is_some()
            || self.simulators.job.is_some()
            || self.target_switch.is_some();
        let refresh_ready = (self.serial.is_some() || self.demo) && !busy && !self.scanning;
        let target_name = self
            .serial
            .as_ref()
            .and_then(|serial| self.devices.iter().find(|d| &d.serial == serial))
            .map(|d| d.model.split(" · ").next().unwrap_or(&d.model).to_string())
            .unwrap_or_else(|| "Choose device".into());
        let browse_platform = if self.simulators.open {
            core::feature::Platform::Ios
        } else if self.emulators.open {
            core::feature::Platform::Android
        } else {
            self.platform()
        };
        let target_label = format!(
            "{} → {}  ▾",
            browse_platform.label(),
            if browse_platform == self.platform() {
                target_name.as_str()
            } else {
                "Choose device"
            }
        );
        let metadata = if !self.inspect_mode {
            self.live_frame
                .as_ref()
                .map(|f| {
                    let targets = if self.recording.is_none() {
                        ""
                    } else if self.held_tap.is_some() {
                        " · holding the tap until elements are mapped…"
                    } else if self.popup_pick && self.targets_ready() {
                        " · POPUP: click the popup's text"
                    } else if self.popup_waiting {
                        " · POPUP: now close it (tap its close button or Back)"
                    } else if self.assert_mode && self.targets_ready() {
                        " · ASSERT: click an element"
                    } else if self.targets_ready() {
                        " · elements mapped"
                    } else if self.tree_pending {
                        " · mapping elements…"
                    } else {
                        " · waiting for a stable screen"
                    };
                    format!(
                        "LIVE · {} × {} · frame {} · native gRPC{targets}",
                        f.width, f.height, f.sequence
                    )
                })
                .unwrap_or_else(|| "Connecting to emulator…".into())
        } else {
            self.snapshot
                .as_ref()
                .map(|s| {
                    let dimensions = s
                        .screenshot
                        .as_ref()
                        .map(|i| format!("{} × {}", i.value.width, i.value.height))
                        .unwrap_or_else(|_| "No screenshot".into());
                    let nodes = s
                        .hierarchy
                        .as_ref()
                        .map(|h| h.value.nodes.len())
                        .unwrap_or(0);
                    format!(
                        "{}  ·  {} nodes  ·  {:.2}s  ·  {}{}",
                        dimensions,
                        nodes,
                        s.duration.as_secs_f32(),
                        time_label(s.started),
                        if self.stale { "  ·  STALE" } else { "" }
                    )
                })
                .unwrap_or_else(|| "INSPECT · Accessibility hierarchy".into())
        };
        let tree_count = self
            .tree()
            .map(|h| format!("{} nodes · accessibility tree", h.nodes.len()))
            .unwrap_or_else(|| "Explore the current screen".into());
        let mut candidates = div()
            .id("candidate-list")
            .max_h(px(96.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        if self.candidates.len() > 1 {
            candidates = candidates.child(
                text("OVERLAPPING CANDIDATES")
                    .text_xs()
                    .text_color(rgb(MUTED)),
            );
            for id in self.candidates.iter().copied() {
                let label = self
                    .tree()
                    .map(|t| format!("#{}  {}", id, t.nodes[id].label()))
                    .unwrap_or_default();
                candidates = candidates.child(
                    div()
                        .id(("candidate", id))
                        .px_2()
                        .py_1()
                        .text_xs()
                        .cursor_pointer()
                        .when(self.selected == Some(id), |d| d.text_color(rgb(ACCENT)))
                        .child(label)
                        .on_click(cx.listener(move |v, _, _, cx| v.select(id, true, cx))),
                );
            }
        }
        div()
            .on_drop(cx.listener(|v, paths: &ExternalPaths, _, cx| {
                v.install_dropped_apps(paths.paths(), cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e, _, cx| v.pointer_up(Some(e), cx)),
            )
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family(".AppleSystemUIFont")
            .child(
                div()
                    .h(px(56.))
                    .flex_none()
                    .px_5()
                    .flex()
                    .items_center()
                    .gap_4()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .id("sessions-toggle")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(rgb(if self.sessions_sidebar { ACCENT } else { MUTED }))
                            .hover(|s| s.bg(rgb(0x293a31)))
                            .child("☰")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.sessions_sidebar = !v.sessions_sidebar;
                                cx.notify();
                            })),
                    )
                    .child(
                        text("waru.")
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(ACCENT)),
                    )
                    .child(self.project_menu(cx))
                    .child(
                        button("target-picker", target_label, !locked).on_click(cx.listener(
                            |v, _, _, cx| {
                                if v.session_busy()
                                    || v.target_switch.is_some()
                                    || v.emulators.job.is_some()
                                    || v.simulators.job.is_some()
                                {
                                    return;
                                }
                                let was_open = v.emulators.open || v.simulators.open;
                                v.emulators.open = false;
                                v.simulators.open = false;
                                if !was_open {
                                    if v.platform() == core::feature::Platform::Ios {
                                        v.simulators.open = true;
                                        v.simulator_job(simulators::Job::Refresh, cx);
                                    } else {
                                        v.emulators.open = true;
                                        v.emulator_job(emulators::Job::Refresh, cx);
                                    }
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(div().flex_1())
                    .child(
                        div().flex().gap_2().flex_none().child(
                            button(
                                "scan",
                                if self.scanning {
                                    "Scanning…"
                                } else {
                                    "Rescan devices"
                                },
                                !busy && !self.scanning && !locked,
                            )
                            .on_click(cx.listener(|v, _, _, cx| v.scan(cx))),
                        ),
                    ),
            )
            .child(if self.simulators.open {
                self.target_panel(true, cx)
            } else if self.emulators.open {
                self.target_panel(false, cx)
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .overflow_hidden()
                    .when(self.sessions_sidebar, |d| {
                        d.child(self.sessions_sidebar(cx))
                    })
                    // The hierarchy is an Inspect snapshot: hidden while Live.
                    .when(self.inspect_mode, |d| {
                        d.child(
                            div()
                                .w(px(310.))
                                .flex_none()
                                .h_full()
                                .flex()
                                .flex_col()
                                .bg(rgb(PANEL))
                                .border_r_1()
                                .border_color(rgb(BORDER))
                                .child(section("Hierarchy", tree_count))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .overflow_hidden()
                                        .child(self.hierarchy_panel(cx)),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .px_4()
                                    .py_3()
                                    .border_b_1()
                                    .border_color(rgb(BORDER))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .child(self.preview_controls(refresh_ready, cx)),
                                    )
                                    .child(text(metadata).text_xs().text_color(rgb(MUTED))),
                            )
                            .child(div().flex_1().min_h_0().p_5().child(self.preview(cx)))
                            .child(div().flex_none().px_5().pb_3().child(candidates))
                            .child(self.device_bar(cx)),
                    )
                    .child(
                        div()
                            .w(px(318.))
                            .flex_none()
                            .h_full()
                            .flex()
                            .flex_col()
                            .bg(rgb(PANEL))
                            .border_l_1()
                            .border_color(rgb(BORDER))
                            .child(self.panel_tabs(cx))
                            .child(div().flex_1().min_h_0().overflow_hidden().child(
                                match self.shown_tab() {
                                    2 if self.recording.is_some() || !self.scenario_tab_shown() => {
                                        self.session_panel(cx)
                                    }
                                    1 => self.session_panel(cx),
                                    2 => self.scenario_panel(cx),
                                    3 => self.evidence_panel(),
                                    _ => self.properties_panel(cx),
                                },
                            )),
                    )
            })
            .child(
                div()
                    .min_h(px(48.))
                    .flex_none()
                    .px_5()
                    .py_3()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(self.status.clone()),
            )
    }
}
fn make_render_image(outcome: &CaptureOutcome) -> Option<Arc<RenderImage>> {
    let screenshot = &outcome.screenshot.as_ref().ok()?.value;
    let mut pixels = screenshot.rgba.clone();
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let image = image::RgbaImage::from_raw(screenshot.width, screenshot.height, pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}
