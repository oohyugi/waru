use super::*;
use gpui_component::input::Input;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::Instant,
};
use waru_core::{live::LiveFrame, recording::VideoRecorder};
use waru_core::{
    scenario::{Scenario, Selector, Step},
    session::{ElementCandidate, ManualSession, RecordedAction},
};

pub(super) struct RecordTarget {
    path: PathBuf,
    id: String,
    slug: String,
    title: String,
    acceptance_criteria: String,
}

pub(super) struct ActiveRecording {
    pub session: ManualSession,
    /// Feature file and scenario id the steps are written into at Stop & save.
    pub target: Option<(PathBuf, String)>,
    pub video: VideoRecorder,
    pub directory: PathBuf,
    pub pending: Vec<JoinHandle<core::Result<()>>>,
}
fn io_error(e: impl std::fmt::Display) -> core::InspectError {
    core::InspectError::new("session_io", e.to_string())
}
fn write_session(directory: &Path, session: &ManualSession) -> core::Result<()> {
    let mut files = vec![
        ("session.json", session.json()),
        ("report.html", session.html()),
    ];
    // A recording into a feature scenario writes its steps there instead.
    if !session.evidence_only && session.scenario.is_none() {
        files.push(("scenario.id.feature", session.gherkin()));
        files.push(("scenario.json", Scenario::from_session(session).json()));
    }
    for (name, content) in files {
        let temp = directory.join(format!("{name}.tmp"));
        fs::write(&temp, content).map_err(io_error)?;
        fs::rename(temp, directory.join(name)).map_err(io_error)?;
    }
    Ok(())
}
pub(super) fn finalize(
    mut recording: ActiveRecording,
    interrupted: bool,
) -> core::Result<(ManualSession, PathBuf)> {
    recording.session.duration_ms = recording.video.started.elapsed().as_millis() as u64;
    if interrupted {
        recording
            .session
            .warnings
            .push("Session interrupted before explicit Stop & save.".into());
    }
    let stats = recording.video.finish();
    match stats {
        Ok(stats) => {
            recording.session.video_status = if stats.error.is_none() && stats.frames > 0 {
                "complete"
            } else {
                "incomplete"
            }
            .into();
            if let Some(error) = stats.error {
                recording.session.warnings.push(error);
            }
            if stats.duration_ms + 200 < recording.session.duration_ms {
                recording.session.warnings.push(format!("Video duration {}ms is shorter than session {}ms; later events may not have matching video.",stats.duration_ms,recording.session.duration_ms));
            }
        }
        Err(error) => {
            recording.session.video_status = "failed".into();
            recording.session.warnings.push(error.to_string());
        }
    }
    for worker in recording.pending {
        match worker.join() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => recording.session.warnings.push(e.to_string()),
            Err(_) => recording
                .session
                .warnings
                .push("Screenshot writer failed".into()),
        }
    }
    write_session(&recording.directory, &recording.session)?;
    Ok((recording.session, recording.directory))
}
/// Percentage widths do not resolve inside the scrolling session panel, so
/// fields get the panel's inner width (318px panel minus padding/border).
pub(super) const SESSION_FIELD_W: f32 = 285.;
impl Inspector {
    pub(super) fn start_recording(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.recording.is_some() || self.record_pending || self.saving {
            return;
        }
        let evidence_only = self.evidence_only;
        // A scenario recording writes its steps into the scenario picked in Features.
        let target = if evidence_only {
            None
        } else {
            match self.record_target(cx) {
                Ok(target) => Some(target),
                Err(reason) => {
                    self.panel_tab = 1;
                    self.status = reason;
                    cx.notify();
                    return;
                }
            }
        };
        self.title_error = false;
        let (title, feature_ac) = match &target {
            Some(t) => (t.title.clone(), Some(t.acceptance_criteria.clone())),
            None => {
                let title = self.session_title.read(cx).value().trim().to_string();
                let title = if title.is_empty() {
                    "Rekaman bukti".to_string()
                } else {
                    title
                };
                (title, None)
            }
        };
        let Some(live) = self.live.clone() else {
            self.status = "Start Live and wait for a frame before recording.".into();
            cx.notify();
            return;
        };
        let Some(frame) = live.latest() else {
            return;
        };
        if self.live_error || frame.rotation != 0 {
            self.status = "Recording currently requires a healthy portrait live stream.".into();
            cx.notify();
            return;
        }
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        let id = format!("session-{}-{}", now.as_micros(), std::process::id());
        let directory = self.recordings_root().join(&id);
        let acceptance_criteria =
            feature_ac.unwrap_or_else(|| self.ac_input.read(cx).value().to_string());
        let link = target.as_ref().map(|t| waru_core::session::ScenarioLink {
            feature: t.slug.clone(),
            id: t.id.clone(),
            platform: self.platform(),
        });
        let target = target.map(|t| (t.path, t.id));
        let session=ManualSession{schema_version:1,id,title,acceptance_criteria,serial:self.serial.clone().unwrap_or_default(),build:String::new(),initial_conditions:String::new(),started_unix_ms:now.as_millis() as u64,duration_ms:0,result:"not_assessed".into(),video_status:"recording".into(),screen:Some((frame.native_width,frame.native_height)),evidence_only,scenario:link,events:vec![],warnings:vec!["Draft only. Candidate selectors and framework/surface bindings require review and replay.".into(),"Input is captured only through waru.; direct actions in the emulator/device are not automatically logged as scenario steps.".into(),"Typed values are stored in the scenario, except in password fields (written as <INPUT_n>; supply WARU_INPUT_n when replaying).".into()]};
        self.record_pending = true;
        self.panel_tab = 1;
        self.manual_result = "not_assessed".into();
        self.text_parameter = 0;
        let epoch = self.live_epoch;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    fs::create_dir_all(&directory).map_err(io_error)?;
                    write_session(&directory, &session)?;
                    let video = VideoRecorder::start(live, &directory)?;
                    Ok::<_, core::InspectError>(ActiveRecording {
                        session,
                        target,
                        video,
                        directory,
                        pending: vec![],
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.record_pending = false;
                match result {
                    Ok(recording) if epoch == view.live_epoch => {
                        view.recording = Some(recording);
                        view.status = if view.evidence_only {
                            "Recording evidence (video, screenshots, notes). No scenario is generated."
                        } else {
                            "Recording a scenario. Assert marks expected results; the scenario is written at Stop & save."
                        }
                        .into();
                        view.append_recorded(
                            Instant::now(),
                            RecordedAction::Checkpoint,
                            None,
                            "observed",
                            view.evidence_frame(),
                            cx,
                        );
                        view.app_picker_open = false;
                        view.open_record_app(cx);
                        view.refresh_action_tree(cx);
                    }
                    Ok(recording) => {
                        thread::spawn(move || {
                            let _ = finalize(recording, true);
                        });
                    }
                    Err(error) => view.status = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.pointer_up(None, cx);
        if let Some(held) = self.held_tap.take() {
            self.release_held_tap(held, cx);
        }
        let Some(mut recording) = self.recording.take() else {
            return;
        };
        let target = recording.target.clone();
        self.assert_mode = false;
        self.popup_pick = false;
        self.popup_waiting = false;
        self.assert_hover = None;
        self.assert_marks.clear();
        recording.session.result = self.manual_result.clone();
        self.saving = true;
        self.status = "Finalizing video, evidence and draft scenario…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { finalize(recording, false) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.saving = false;
                match result {
                    Ok((session, path)) => {
                        view.status = match &target {
                            Some((feature, id)) => {
                                match waru_core::library::apply_recording(feature, id, &session) {
                                    Ok(steps) => {
                                        view.panel_tab = 2;
                                        format!(
                                            "Recorded {steps} steps into “{}”. Review them in Scenario, then Run.",
                                            session.title
                                        )
                                    }
                                    Err(e) => format!(
                                        "Recording saved to {}, but its steps were not written to the scenario: {e}",
                                        path.display()
                                    ),
                                }
                            }
                            None => {
                                if session.evidence_only {
                                    view.panel_tab = 3;
                                }
                                format!("Saved recording to {}", path.display())
                            }
                        };
                        view.rerecord_armed = None;
                        view.last_session = Some(session);
                        view.last_output = Some(path);
                        view.scenario_reload = true;
                        view.refresh_sessions();
                    }
                    Err(error) => view.status = error.to_string(),
                }
                cx.notify();
            });
            // Load the editor now rather than at the next frame: a window that is
            // covered does not draw, and Run checks the editor for unsaved edits.
            let handle = this.read_with(cx, |v, _| v.window_handle).ok();
            if let Some(handle) = handle {
                let _ = cx.update_window(handle, |_, window, cx| {
                    let _ = this.update(cx, |v, cx| {
                        if std::mem::take(&mut v.scenario_reload) {
                            v.load_scenario_file(window, cx);
                        }
                    });
                });
            }
        })
        .detach();
    }
    pub(super) fn append_recorded(
        &mut self,
        at: Instant,
        action: RecordedAction,
        target: Option<ElementCandidate>,
        dispatch: &str,
        frame: Option<Arc<LiveFrame>>,
        cx: &mut Context<Self>,
    ) {
        // A tap or Back after marking a popup is the action that closes it.
        let closes_popup = self.popup_waiting
            && match &action {
                RecordedAction::Tap { .. } => true,
                RecordedAction::Key { key } => key == "GoBack",
                _ => false,
            };
        let Some(recording) = &mut self.recording else {
            return;
        };
        let at_ms = at
            .saturating_duration_since(recording.video.started)
            .as_millis() as u64;
        let index = recording.session.events.len() + 1;
        let screenshot = frame.as_ref().map(|_| format!("screen-{index:04}.png"));
        if let Some(frame) = frame {
            let path = recording.directory.join(screenshot.as_ref().unwrap());
            recording.pending.push(thread::spawn(move || {
                let mut rgba = frame.bgra.clone();
                for p in rgba.as_chunks_mut::<4>().0 {
                    p.swap(0, 2);
                }
                image::save_buffer_with_format(
                    path,
                    &rgba,
                    frame.width,
                    frame.height,
                    image::ColorType::Rgba8,
                    image::ImageFormat::Png,
                )
                .map_err(io_error)
            }));
        }
        recording
            .session
            .push(at_ms, action, target, dispatch, screenshot);
        let event = recording.session.events.last().unwrap();
        let result = (|| {
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(recording.directory.join("events.jsonl"))?;
            writeln!(file, "{}", serde_json::to_string(event).unwrap())
        })();
        if let Err(error) = result {
            recording
                .session
                .warnings
                .push(format!("Event journal write failed: {error}"));
        }
        if closes_popup {
            self.popup_waiting = false;
            self.status = "Optional popup step added (… jika … muncul) · on replay it is closed if it shows, skipped if not.".into();
        }
        cx.notify();
    }
    pub(super) fn evidence_frame(&self) -> Option<Arc<LiveFrame>> {
        if self.inspect_mode
            && let Some(snapshot) = &self.snapshot
            && let Ok(image) = &snapshot.screenshot
        {
            let mut bgra = image.value.rgba.clone();
            for p in bgra.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
            }
            return Some(Arc::new(LiveFrame {
                width: image.value.width,
                height: image.value.height,
                native_width: image.value.width,
                native_height: image.value.height,
                rotation: 0,
                sequence: 0,
                timestamp_us: 0,
                received_at: Instant::now(),
                bgra,
            }));
        }
        self.live.as_ref().and_then(|live| live.latest())
    }
    pub(super) fn assert_visible(&mut self, cx: &mut Context<Self>) {
        if !self.inspect_mode || self.stale || self.running.is_some() {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Some(id) = self.selected else {
            return;
        };
        let Some(tree) = self.tree() else {
            return;
        };
        let age = snapshot.started.elapsed().unwrap_or_default().as_millis() as u64;
        // The selected node, else the nearest ancestor that has a name.
        let chain = std::iter::successors(Some(id), |&i| tree.nodes.get(i).and_then(|n| n.parent));
        let target = super::live::readable_candidate(tree, chain, snapshot.request.generation, age);
        let frame = self.evidence_frame();
        self.record_assertion(target, frame, cx);
    }
    /// Adds `Maka … terlihat` for an element the scenario can name; an element with
    /// neither text nor accessibility label is refused with an explanation.
    pub(super) fn record_assertion(
        &mut self,
        target: Option<ElementCandidate>,
        frame: Option<Arc<LiveFrame>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(selector) = target.as_ref().and_then(Selector::from_candidate) else {
            self.status = "Not added: this element has no text or accessibility label, so the scenario cannot name it. Click text inside it or a labelled element nearby.".into();
            cx.notify();
            return false;
        };
        // The same expectation again since the last action adds nothing.
        let repeated = self.recording.as_ref().is_some_and(|r| {
            r.session
                .events
                .iter()
                .rev()
                .take_while(|e| matches!(e.action, RecordedAction::AssertVisible))
                .any(|e| {
                    e.target
                        .as_ref()
                        .and_then(Selector::from_candidate)
                        .as_ref()
                        == Some(&selector)
                })
        });
        let sentence = Step::Visible { target: selector }.sentence();
        if repeated {
            self.status = format!("Already expected: Then {sentence}");
            cx.notify();
            return false;
        }
        self.append_recorded(
            Instant::now(),
            RecordedAction::AssertVisible,
            target,
            "manual_expected",
            frame,
            cx,
        );
        self.status = format!("Expected result added: Then {sentence}");
        cx.notify();
        true
    }
    pub(super) fn add_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.recording.is_none() {
            return;
        }
        let value = self.note_input.read(cx).value().to_string();
        if value.trim().is_empty() {
            return;
        }
        self.record_note(value, cx);
        self.note_input
            .update(cx, |s, cx| s.set_value("", window, cx));
    }
    /// A QA note with a screenshot of the screen at that moment: the evidence for
    /// something seen without an action (a toast, an odd layout). Not a scenario step.
    pub(super) fn record_note(&mut self, text: String, cx: &mut Context<Self>) {
        let frame = self.evidence_frame();
        self.append_recorded(
            Instant::now(),
            RecordedAction::Note { text },
            None,
            "manual_note",
            frame,
            cx,
        );
        self.status = "Note added with a screenshot of the current screen.".into();
        cx.notify();
    }
    /// Evidence tab: the open recording's video, report and timeline (live
    /// while recording).
    pub(super) fn evidence_panel(&self) -> AnyElement {
        let session = self
            .recording
            .as_ref()
            .map(|r| &r.session)
            .or(self.last_session.as_ref());
        let mut panel = div()
            .id("evidence-panel")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.evidence_section());
        if let Some(session) = session {
            panel = panel.child(
                text(format!("TIMELINE · {} events", session.events.len()))
                    .text_xs()
                    .text_color(rgb(MUTED)),
            );
            for event in session.events.iter().rev().take(40) {
                panel = panel.child(
                    div()
                        .flex()
                        .gap_2()
                        .border_b_1()
                        .border_color(rgb(BORDER))
                        .py_1()
                        .text_xs()
                        .child(
                            text(format!("{:.1}s", event.at_ms as f64 / 1000.))
                                .w(px(40.))
                                .text_color(rgb(MUTED)),
                        )
                        .child(text(event_label(event)).flex_1().min_w_0())
                        .when(event.dispatch == "failed", |d| {
                            d.child(text("failed").text_color(rgb(RECORD)))
                        }),
                );
            }
        }
        panel.into_any_element()
    }
    pub(super) fn session_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let active = self.recording.is_some();
        let locked = active || self.record_pending || self.saving;
        let session = self
            .recording
            .as_ref()
            .map(|r| &r.session)
            .or(self.last_session.as_ref());
        let heading = |s: &str| text(s.to_string()).text_xs().text_color(rgb(ACCENT));
        let field = |label: &str, input: &Entity<InputState>, hint: Option<Div>| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(text(label.to_string()).text_xs().text_color(rgb(MUTED)))
                .child(Input::new(input).disabled(locked).w(px(SESSION_FIELD_W)))
                .children(hint)
        };
        let title_missing = self.session_title.read(cx).value().trim().is_empty();
        let evidence_only = session.map_or(self.evidence_only, |s| s.evidence_only);
        // Recording kind, chosen before Start.
        let mut kinds = div().flex().gap_1();
        for (id, label, evidence) in [
            ("kind-scenario", "Scenario + evidence", false),
            ("kind-evidence", "Evidence only", true),
        ] {
            kinds = kinds.child(
                button(id, label, !locked)
                    .when(evidence_only == evidence, |d| {
                        d.border_color(rgb(ACCENT)).text_color(rgb(ACCENT))
                    })
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.evidence_only = evidence;
                        v.title_error = false;
                        cx.notify();
                    })),
            );
        }
        let kind_hint = text(if evidence_only {
            "Video, screenshots and notes for a bug report or manual test. No scenario, no Run."
        } else {
            "Writes the steps into the scenario picked in Features. Use ✓ Assert for expected results."
        })
        .text_xs()
        .text_color(rgb(MUTED));
        let title_hint = (self.title_error && title_missing).then(|| {
            text("Required: the title becomes the scenario name.")
                .text_xs()
                .text_color(rgb(RECORD))
        });
        let mut panel = div()
            .id("session-panel")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(heading("RECORDING"))
            .child(kinds)
            .child(kind_hint)
            .child(self.app_picker(locked, cx))
            .when(!evidence_only, |d| d.child(self.record_target_box()))
            .when(evidence_only, |d| {
                d.child(field("Title", &self.session_title, title_hint))
                    .child(field("Acceptance criteria", &self.ac_input, None))
            });
        if !active {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        button(
                            "record-panel",
                            self.record_label(),
                            self.can_start_recording(),
                        )
                        .when(self.can_start_recording(), |d| {
                            d.border_color(rgb(RECORD)).text_color(rgb(RECORD))
                        })
                        .on_click(cx.listener(|v, _, window, cx| v.start_recording(window, cx))),
                    )
                    .when(!self.live_ready(), |d| {
                        d.child(
                            text("Press Live and wait for the device screen first.")
                                .text_xs()
                                .text_color(rgb(MUTED)),
                        )
                    }),
            );
        } else {
            panel = panel
                .child(div().h(px(1.)).bg(rgb(BORDER)))
                .child(heading("WHILE RECORDING"))
                .child(
                    text(if self.inspect_mode {
                        "Select an element in the hierarchy or on the snapshot, then Assert visible records it as an expected result. Live returns to the device."
                    } else {
                        "Wait for “elements mapped” above the screen before each tap. For an expected result, turn on ✓ Assert under the screen and click the element."
                    })
                        .text_xs()
                        .text_color(rgb(MUTED)),
                )
                .when(self.inspect_mode, |d| {
                    d.child(
                        button(
                            "assert-visible",
                            "Assert visible",
                            self.selected.is_some() && !self.stale,
                        )
                        .on_click(cx.listener(|v, _, _, cx| v.assert_visible(cx))),
                    )
                })
                .child(Input::new(&self.note_input).w(px(SESSION_FIELD_W)))
                .child(
                    button("add-note", "Add note + screenshot", true)
                        .on_click(cx.listener(|v, _, window, cx| v.add_note(window, cx))),
                )
                .child(text("Manual result").text_xs().text_color(rgb(MUTED)));
            let mut results = div().flex().gap_1();
            for (key, label) in [
                ("not_assessed", "Not assessed"),
                ("passed", "Pass"),
                ("failed", "Fail"),
            ] {
                results = results.child(
                    button(key, label, true)
                        .when(self.manual_result == key, |d| {
                            d.border_color(rgb(ACCENT)).text_color(rgb(ACCENT))
                        })
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if v.recording.is_some() {
                                v.manual_result = key.into();
                                cx.notify();
                            }
                        })),
                );
            }
            panel = panel.child(results);
        }
        // While recording, the timer and Stop & save stay on top of the tab.
        let Some(recording) = self.recording.as_ref() else {
            return panel.into_any_element();
        };
        let secs = recording.video.started.elapsed().as_secs();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        text(format!("● REC {:02}:{:02}", secs / 60, secs % 60))
                            .text_sm()
                            .text_color(rgb(RECORD)),
                    )
                    .child(div().flex_1())
                    .child(
                        button("record", "Stop & save", !self.saving)
                            .border_color(rgb(RECORD))
                            .text_color(rgb(RECORD))
                            .on_click(cx.listener(|v, _, _, cx| v.stop_recording(cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(panel))
            .into_any_element()
    }
    pub(super) fn scenario_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.recording.is_none()
            && let Some(saved) = &self.scenario_saved
        {
            return self.scenario_editor_panel(saved, cx);
        }
        let content=self.recording.as_ref().map(|r|r.session.gherkin()).or_else(||self.last_session.as_ref().map(ManualSession::gherkin)).unwrap_or_else(||"Start a recording to generate a scenario.\n\nSteps name elements by the text on screen or their accessibility label. After Stop & save, Run scenario replays the saved scenario.id.feature on the device.".into());
        div()
            .id("scenario-panel")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .text_xs()
            .font_family("Menlo")
            .children(self.replay_panel())
            .child(content)
            .into_any_element()
    }
}

impl Inspector {
    /// Which scenario a scenario recording writes into.
    fn record_target_box(&self) -> Div {
        let boxed = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .w(px(SESSION_FIELD_W));
        match self.picked_titles() {
            Some((feature, scenario, steps)) => boxed
                .border_color(rgb(BORDER))
                .child(text("RECORDING INTO").text_xs().text_color(rgb(MUTED)))
                .child(text(feature).text_xs().text_color(rgb(MUTED)))
                .child(text(scenario).text_sm().text_color(rgb(ACCENT)))
                .child(
                    text(if steps == 0 {
                        "Draft: the recording becomes its steps.".to_string()
                    } else {
                        format!("Has {steps} steps: a new recording replaces them.")
                    })
                    .text_xs()
                    .text_color(rgb(if steps == 0 { MUTED } else { RECORD })),
                ),
            None => boxed.border_color(rgb(RECORD)).child(
                text("Pick a scenario in Features to record into, or add one with + New scenario.")
                    .text_xs()
                    .text_color(rgb(RECORD)),
            ),
        }
    }
    /// The tab on screen: Properties falls back to Record while Live.
    pub(super) fn shown_tab(&self) -> u8 {
        if self.panel_tab == 0 && !self.inspect_mode {
            1
        } else {
            self.panel_tab
        }
    }
    /// Evidence-only recordings have no scenario tab.
    pub(super) fn scenario_tab_shown(&self) -> bool {
        match &self.recording {
            Some(r) => !r.session.evidence_only,
            None => {
                self.selected_scenario.is_some()
                    || self.last_session.as_ref().is_none_or(|s| !s.evidence_only)
            }
        }
    }
    pub(super) fn panel_tabs(&self, cx: &mut Context<Self>) -> Div {
        let mut tabs = div()
            .flex()
            .gap_1()
            .p_3()
            .border_b_1()
            .border_color(rgb(BORDER));
        for (index, label) in [
            (0, "Properties"),
            (1, "Record"),
            (2, "Scenario"),
            (3, "Evidence"),
        ] {
            if index == 2 && !self.scenario_tab_shown() {
                continue;
            }
            // Properties describe the Inspect snapshot: none while Live.
            if index == 0 && !self.inspect_mode {
                continue;
            }
            // The scenario is the output of a recording: written at Stop & save.
            let enabled = index != 2 || self.recording.is_none();
            tabs = tabs.child(
                button(label, label, enabled)
                    .px_2()
                    .py_1p5()
                    .text_xs()
                    .when(self.shown_tab() == index, |d| {
                        d.text_color(rgb(ACCENT)).border_color(rgb(ACCENT))
                    })
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.panel_tab = index;
                        cx.notify();
                    })),
            );
        }
        tabs
    }
    /// Saved video of the most recent session, if its encoder produced one.
    pub(super) fn last_video(&self) -> Option<PathBuf> {
        let video = self.last_output.as_ref()?.join("evidence.mp4");
        video.is_file().then_some(video)
    }
    fn evidence_section(&self) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(text("EVIDENCE").text_xs().text_color(rgb(MUTED)));
        if let (Some(output), Some(session)) = (self.last_output.clone(), &self.last_session) {
            let video = self.last_video();
            let report = output.join("report.html");
            section = section
                .child(
                    text(format!(
                        "Last session · video {} · {:.1}s",
                        session.video_status,
                        session.duration_ms as f64 / 1000.
                    ))
                    .text_xs(),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button("play-video", "Play video", video.is_some()).on_click(
                                move |_, _, cx| {
                                    if let Some(video) = &video {
                                        cx.open_with_system(video);
                                    }
                                },
                            ),
                        )
                        .child({
                            let exists = report.is_file();
                            button("open-report", "Open report", exists).on_click(
                                move |_, _, cx| {
                                    if exists {
                                        cx.open_with_system(&report);
                                    }
                                },
                            )
                        })
                        .child(
                            button("open-evidence", "Show in Finder", true)
                                .on_click(move |_, _, cx| cx.reveal_path(&output)),
                        ),
                );
        } else {
            section = section.child(
                text("Stop & save a recording to play its video here.")
                    .text_xs()
                    .text_color(rgb(MUTED)),
            );
        }
        let root = self.recordings_root();
        let exists = root.is_dir();
        section.child(
            button("recordings-folder", "Recordings folder", exists).on_click(move |_, _, cx| {
                if exists {
                    cx.open_with_system(&root);
                }
            }),
        )
    }
    pub(super) fn live_ready(&self) -> bool {
        self.live_frame.as_ref().is_some_and(|f| f.rotation == 0)
            && self.live.is_some()
            && !self.live_error
    }
    /// Mode switch, device controls, then the recording group on the right.
    /// Screen mode in the preview header: Live | Inspect, and the REC timer
    /// while recording.
    pub(super) fn preview_controls(&self, refresh_ready: bool, cx: &mut Context<Self>) -> Div {
        let busy = self.running.is_some();
        let selected = |d: Stateful<Div>, on: bool| {
            d.when(on, |d| d.border_color(rgb(ACCENT)).text_color(rgb(ACCENT)))
        };
        let modes = div()
            .flex()
            .gap_1()
            .child(
                selected(
                    button(
                        "live",
                        if self.live_pending {
                            "Connecting…"
                        } else {
                            "Live"
                        },
                        !self.demo && !self.live_pending && !busy,
                    ),
                    !self.inspect_mode,
                )
                .on_click(cx.listener(|v, _, _, cx| v.start_live(cx))),
            )
            .child(
                selected(
                    button(
                        "refresh",
                        if busy { "Cancel" } else { "Inspect" },
                        busy || refresh_ready,
                    ),
                    self.inspect_mode && !busy,
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    if let Some((_, cancel)) = &v.running {
                        cancel.cancel();
                        v.status = "Cancelling capture…".into();
                        cx.notify();
                    } else {
                        v.refresh(cx);
                    }
                })),
            );
        // Recording is started and stopped in the Record tab; the header only
        // says that it is running.
        let rec = self.recording.as_ref().map(|recording| {
            let secs = recording.video.started.elapsed().as_secs();
            text(format!("● REC {:02}:{:02}", secs / 60, secs % 60))
                .text_sm()
                .text_color(rgb(RECORD))
        });
        div()
            .flex_none()
            .flex()
            .gap_3()
            .items_center()
            .child(modes)
            .children(rec)
    }
    /// Start button label: says what the recording will produce.
    fn record_label(&self) -> &'static str {
        if self.record_pending {
            "Starting…"
        } else if self.saving {
            "Saving…"
        } else if self.evidence_only {
            "● Record evidence"
        } else if self.rerecord_armed.is_some() && self.rerecord_armed == self.selected_scenario {
            "● Replace steps"
        } else {
            "● Record into scenario"
        }
    }
    /// The scenario a scenario recording goes into: the one picked in
    /// Features. One with steps needs Record pressed twice (it is replaced).
    fn record_target(&mut self, cx: &mut Context<Self>) -> Result<RecordTarget, String> {
        let Some((path, id)) = self.selected_scenario.clone() else {
            return Err(
                "Pick a scenario in Features (or add one with + New scenario) to record into."
                    .into(),
            );
        };
        if self.scenario_dirty(cx) {
            return Err("Save or revert the scenario changes first.".into());
        }
        let file = waru_core::feature::FeatureFile::load(&path).map_err(|e| e.to_string())?;
        let scenario = file
            .doc
            .get(&id)
            .ok_or_else(|| "The picked scenario no longer exists.".to_string())?;
        if !file.targets(&id).contains(&self.platform()) {
            return Err(format!(
                "“{}” does not run on the selected device platform.",
                scenario.title
            ));
        }
        let pick = (path.clone(), id.clone());
        if !scenario.is_draft() && self.rerecord_armed.as_ref() != Some(&pick) {
            let steps = scenario.steps.len();
            self.rerecord_armed = Some(pick);
            return Err(format!(
                "“{}” already has {steps} steps. Press Record again to replace them with a new recording.",
                scenario.title
            ));
        }
        Ok(RecordTarget {
            slug: file.slug(),
            title: scenario.title.clone(),
            acceptance_criteria: file.doc.description.join("\n"),
            path,
            id,
        })
    }
    /// Feature and scenario titles of the scenario picked in Features.
    pub(super) fn picked_titles(&self) -> Option<(String, String, usize)> {
        let (path, id) = self.selected_scenario.as_ref()?;
        let feature = self.features.iter().find(|f| f.path == *path)?;
        let scenario = feature.scenarios.iter().find(|s| s.id == *id)?;
        Some((
            feature.title.clone(),
            scenario.title.clone(),
            scenario.steps,
        ))
    }
    pub(super) fn can_start_recording(&self) -> bool {
        self.recording.is_none()
            && !self.record_pending
            && !self.saving
            && !self.replay_running()
            && self.live_ready()
    }
}
/// One timeline row, named the way the user saw the element.
fn event_label(event: &waru_core::session::SessionEvent) -> String {
    let name = event.target.as_ref().and_then(|t| {
        t.text
            .clone()
            .or_else(|| t.description.clone())
            .or_else(|| {
                t.resource_id
                    .as_ref()
                    .map(|r| r.rsplit('/').next().unwrap_or(r).to_string())
            })
    });
    let on = |verb: &str, x: i32, y: i32| match &name {
        Some(n) => format!("{verb} · {n}"),
        None => format!("{verb} · ({x}, {y})"),
    };
    match &event.action {
        RecordedAction::Tap { x, y } => on("Tap", *x, *y),
        RecordedAction::LongPress { x, y, .. } => on("Long press", *x, *y),
        RecordedAction::Swipe { from, to, .. } => {
            let arrow = match waru_core::scenario::Direction::of(*from, *to) {
                waru_core::scenario::Direction::Up => "↑",
                waru_core::scenario::Direction::Down => "↓",
                waru_core::scenario::Direction::Left => "←",
                waru_core::scenario::Direction::Right => "→",
            };
            format!("Swipe {arrow}")
        }
        RecordedAction::EnterText { value, .. } => match value {
            Some(v) => format!("Type “{v}”"),
            None => "Type ••• (password)".into(),
        },
        RecordedAction::Key { key } => match key.as_str() {
            "GoBack" => "Back".into(),
            "GoHome" => "Home".into(),
            other => other.into(),
        },
        RecordedAction::AssertVisible => format!(
            "Expect visible · {}",
            name.unwrap_or_else(|| "element".into())
        ),
        RecordedAction::PopupTrigger => {
            format!("Popup · {}", name.unwrap_or_else(|| "element".into()))
        }
        RecordedAction::Checkpoint => "Start screen".into(),
        RecordedAction::OpenApp { app, .. } => format!("Open app · {app}"),
        RecordedAction::Note { text } => format!("Note · {text}"),
    }
}
/// `./recordings`, where sessions went before projects existed.
fn legacy_recordings() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("recordings")
}
impl Inspector {
    /// Where sessions are saved: `WARU_OUTPUT`, else the open project's
    /// `recordings/`, else `./recordings`.
    pub(super) fn recordings_root(&self) -> PathBuf {
        std::env::var_os("WARU_OUTPUT")
            .map(PathBuf::from)
            .or_else(|| {
                self.workspace
                    .as_ref()?
                    .active
                    .as_ref()
                    .map(|p| p.recordings_dir())
            })
            .unwrap_or_else(legacy_recordings)
    }
}
