use super::*;
use gpui_component::input::Input as TextField;
use std::time::Instant;
use waru_core::live::{Input, LiveFrame};
use waru_core::{
    scenario::{Selector, Step},
    session::{ElementCandidate, RecordedAction},
};

/// Background dumps wait until the screen has looked the same for this long: a
/// dump taken mid-animation is discarded anyway, and the `uiautomator dump`
/// fallback waits for idle and saturates system_server while the screen animates
/// (measured: 1 dump in 20s instead of 10, ~6 cores busy). With the helper a
/// dump takes 20–400 ms, so a short pause leaves elements mapped before the next tap.
const SETTLE: Duration = Duration::from_millis(400);
/// Through the on-device helper a settled-screen dump takes 20–200 ms; the
/// `uiautomator dump` fallback takes 2–5 s. A longer one is abandoned (the helper
/// session is kept and its late reply discarded).
const TREE_DEADLINE: Duration = Duration::from_secs(10);
pub(super) const TREE_BACKOFF_MIN: Duration = Duration::from_secs(1);
const TREE_BACKOFF_MAX: Duration = Duration::from_secs(8);
pub(super) struct Gesture {
    pub start: (i32, i32),
    pub last: (i32, i32),
    pub started: Instant,
    pub target: Option<ElementCandidate>,
    pub frame: Option<Arc<LiveFrame>>,
    pub dispatched: bool,
    pub last_sent: Instant,
    /// Not sent yet: the element map was not ready at touch down. A drag is
    /// released at once; a tap waits for the map (see [`HeldTap`]).
    pub held: bool,
}
/// A tap or long press waiting for the element map, so the recording names its
/// element instead of a screen position.
pub(super) struct HeldTap {
    pub id: u64,
    pub x: i32,
    pub y: i32,
    pub long: Option<Duration>,
    pub frame: Option<Arc<LiveFrame>>,
    pub deadline: Instant,
}
/// How long a held tap waits for the element map before it is sent unnamed.
const HOLD_LIMIT: Duration = Duration::from_secs(3);
/// The first of `ids` (innermost first, e.g. hit-test order or a node and its
/// ancestors) that the scenario can name; else the first one, which the caller
/// reports as unnamed.
pub(super) fn readable_candidate(
    tree: &Hierarchy,
    ids: impl IntoIterator<Item = usize>,
    generation: u64,
    age_ms: u64,
) -> Option<ElementCandidate> {
    let mut first = None;
    for id in ids {
        let Some(candidate) = ElementCandidate::from_node(tree, id, generation, age_ms) else {
            continue;
        };
        if Selector::from_candidate(&candidate).is_some() {
            return Some(candidate);
        }
        first.get_or_insert(candidate);
    }
    first
}
impl Inspector {
    pub(super) fn stop_live(&mut self) {
        self.live_epoch += 1;
        self.cancel_tree_job();
        if let Some(live) = self.live.take() {
            live.stop();
        }
        self.live_pending = false;
        self.live_frame = None;
        self.gesture = None;
        self.held_tap = None;
        self.assert_mode = false;
        self.popup_pick = false;
        self.popup_waiting = false;
        self.action_tree = None;
        self.action_frame = None;
        self.inspect_queued = false;
    }
    pub(super) fn start_live(&mut self, cx: &mut Context<Self>) {
        if self.live_pending || self.running.is_some() || self.scanning {
            return;
        }
        if let Some(live) = &self.live {
            if let Some(frame) = live.latest() {
                self.inspect_mode = false;
                self.show_live_frame(frame, cx);
                self.status =
                    "LIVE · Tap or drag in the device panel. Inspect to select elements.".into();
                cx.notify();
            }
            return;
        }
        let Some(serial) = self.serial.clone() else {
            return;
        };
        if self.demo {
            return;
        }
        self.live_pending = true;
        self.live_epoch += 1;
        let epoch = self.live_epoch;
        self.status = "Connecting to device stream…".into();
        cx.notify();
        let driver = self.driver.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { driver.start_live(&serial) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if epoch != view.live_epoch {
                    if let Ok(handle) = result {
                        handle.stop();
                    }
                    return;
                }
                view.live_pending = false;
                match result {
                    Ok(handle) => {
                        view.live = Some(handle);
                        view.inspect_mode = false;
                        view.stale = true;
                        view.selected = None;
                        view.status = "LIVE · Waiting for the first native frame…".into();
                        view.poll_live(epoch, cx);
                    }
                    Err(error) => view.status = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn poll_live(&self, epoch: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let keep = this
                    .update(cx, |view, cx| {
                        if view.live_epoch != epoch {
                            return false;
                        }
                        if view
                            .gesture
                            .as_ref()
                            .is_some_and(|g| g.started.elapsed() > Duration::from_secs(8))
                        {
                            view.pointer_up(None, cx);
                        }
                        let Some(live) = &view.live else {
                            return false;
                        };
                        let (frame, error, input_error) = {
                            let mut state = live.state.lock().unwrap();
                            (
                                state.frame.clone(),
                                state.error.clone(),
                                state.input_error.take(),
                            )
                        };
                        if let Some(error) = error {
                            view.status = error;
                            view.live_error = true;
                            cx.notify();
                            return false;
                        }
                        if let Some(error) = input_error {
                            view.status = format!("Input failed: {error}");
                            if let Some(recording) = &mut view.recording {
                                recording.session.warnings.push(error);
                            }
                            cx.notify();
                        }
                        if !view.inspect_mode
                            && let Some(frame) = &frame
                            && view
                                .live_frame
                                .as_ref()
                                .is_none_or(|f| f.sequence != frame.sequence)
                        {
                            view.show_live_frame(frame.clone(), cx);
                        }
                        if let Some(latest) = &frame
                            && view.tree_job.as_ref().is_some_and(|(_, start)| {
                                start.as_ref().is_none_or(|s| !s.same_screen(latest))
                            })
                        {
                            view.cancel_tree_job();
                        }
                        if view.recording.is_some()
                            && let Some(latest) = &frame
                            && view
                                .settle_ref
                                .as_ref()
                                .is_none_or(|r| !r.same_screen(latest))
                        {
                            view.settle_ref = Some(latest.clone());
                            view.settled_since = Instant::now();
                        }
                        if view.recording.is_some()
                            && !view.opening_app
                            && !view.inspect_mode
                            && !view.tree_pending
                            && view.running.is_none()
                            && view.last_tree.elapsed() > view.tree_backoff
                            && view.last_input.elapsed() > Duration::from_millis(600)
                            && view.settled_since.elapsed() > SETTLE
                            && !view.targets_ready()
                        {
                            view.refresh_action_tree(cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }
    fn show_live_frame(&mut self, frame: Arc<LiveFrame>, cx: &mut Context<Self>) {
        let data = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra.clone())
            .expect("validated native frame");
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(data)]));
        if let Some(old) = self.render_image.replace(image) {
            cx.drop_image(old, None);
        }
        if self.live_frame.is_none() && self.recording.is_none() {
            self.status =
                "LIVE · Tap or drag in the device panel. Inspect to select elements.".into();
        }
        self.live_frame = Some(frame);
        self.live_error = false;
        cx.notify();
    }
    pub(super) fn refresh_action_tree(&mut self, cx: &mut Context<Self>) {
        if self.tree_pending || self.running.is_some() {
            return;
        }
        let Some(serial) = self.serial.clone() else {
            return;
        };
        let revision = self.input_revision;
        let epoch = self.live_epoch;
        let start_frame = self.live.as_ref().and_then(|l| l.latest());
        let cancel = Cancellation::default();
        self.tree_job = Some((cancel.clone(), start_frame.clone()));
        self.tree_pending = true;
        self.last_tree = Instant::now();
        let driver = self.driver.clone();
        let started = Instant::now();
        cx.spawn(async move |this, cx| {
            let result =
                cx.background_executor()
                    .spawn(async move {
                        driver.hierarchy(&serial, &cancel, Instant::now() + TREE_DEADLINE)
                    })
                    .await;
            let _ = this.update(cx, |view, cx| {
                view.tree_pending = false;
                view.tree_job = None;
                view.last_tree = Instant::now();
                if view.inspect_queued {
                    view.inspect_queued = false;
                    view.refresh(cx);
                    return;
                }
                let end_frame = view.live.as_ref().and_then(|l| l.latest());
                // The dump is taken at an unknown moment between start and end, so it
                // is only trusted when the screen did not change in between.
                let stable =
                    matches!((&start_frame, &end_frame), (Some(a), Some(b)) if a.same_screen(b));
                let outcome = match result {
                    _ if epoch != view.live_epoch => "discarded: live session restarted".into(),
                    _ if revision != view.input_revision => "discarded: input during dump".into(),
                    _ if !stable => "discarded: screen changed during dump".into(),
                    Err(e) if e.code == "cancelled" => "cancelled: screen changed or input".into(),
                    Err(e) => format!("failed: {e}"),
                    Ok(tree) => {
                        let nodes = tree.nodes.len();
                        view.tree_counter += 1;
                        view.action_tree = Some((Arc::new(tree), view.tree_counter, started));
                        view.action_frame = end_frame;
                        format!("mapped {nodes} nodes")
                    }
                };
                view.tree_backoff = if view.action_tree.is_some() {
                    TREE_BACKOFF_MIN
                } else {
                    (view.tree_backoff * 2).min(TREE_BACKOFF_MAX)
                };
                eprintln!(
                    "[waru] element map {outcome} in {:.1}s",
                    started.elapsed().as_secs_f32()
                );
                cx.notify();
            });
        })
        .detach();
    }
    /// Stops a background dump whose result would be discarded; with the
    /// `uiautomator dump` fallback the adapter also stops the device process instead
    /// of letting it load system_server.
    pub(super) fn cancel_tree_job(&mut self) {
        if let Some((cancel, _)) = self.tree_job.take() {
            cancel.cancel();
        }
    }
    /// A hierarchy is available for the screen currently shown, so touches can be
    /// recorded against elements rather than bare coordinates.
    pub(super) fn targets_ready(&self) -> bool {
        self.action_tree.is_some()
            && matches!(
                (&self.action_frame, &self.live_frame),
                (Some(tree), Some(now)) if tree.same_screen(now)
            )
    }
    pub(super) fn live_candidate(&self, x: i32, y: i32) -> Option<ElementCandidate> {
        let (tree, generation, time) = self.action_tree.as_ref()?;
        if !self.targets_ready() {
            return None;
        }
        let frame = self.live_frame.as_ref()?;
        let id = tree
            .hits(x as f32, y as f32, frame.native_width, frame.native_height)
            .into_iter()
            .find(|id| {
                let n = &tree.nodes[*id];
                !n.attr("text").is_empty()
                    || !n.attr("content-desc").is_empty()
                    || !n.attr("resource-id").is_empty()
            })?;
        ElementCandidate::from_node(tree, id, *generation, time.elapsed().as_millis() as u64)
    }
    /// Assert mode: records the element under (x, y) as expected to be visible,
    /// named by the first element from the innermost outwards that has text or an
    /// accessibility label. Nothing is sent to the device.
    pub(super) fn assert_at(&mut self, x: i32, y: i32, cx: &mut Context<Self>) {
        if self.recording.is_none() {
            return;
        }
        let Some(candidate) = self.candidate_at(x, y) else {
            self.status =
                "Wait for “elements mapped” above the screen, then click the element again.".into();
            cx.notify();
            return;
        };
        let bounds = candidate.as_ref().and_then(|c| c.bounds);
        let frame = self.live_frame.clone();
        if self.record_assertion(candidate, frame, cx)
            && let (Some(bounds), Some((_, generation, _))) = (bounds, &self.action_tree)
        {
            let generation = *generation;
            self.assert_marks.retain(|(g, _)| *g == generation);
            self.assert_marks.push((generation, bounds));
        }
    }
    /// The current recording (or the next one) is evidence only: no scenario.
    pub(super) fn recording_evidence_only(&self) -> bool {
        self.recording
            .as_ref()
            .map_or(self.evidence_only, |r| r.session.evidence_only)
    }
    /// Clicks on the screen pick an element (assert or popup) instead of tapping.
    pub(super) fn picking(&self) -> bool {
        self.assert_mode || self.popup_pick
    }
    /// Popup marking: records the popup's element as the rule's trigger; the next
    /// tap or Back that closes it completes the rule.
    fn popup_at(&mut self, x: i32, y: i32, cx: &mut Context<Self>) {
        let Some(candidate) = self.candidate_at(x, y) else {
            self.status =
                "Wait for “elements mapped” above the screen, then click the popup again.".into();
            cx.notify();
            return;
        };
        let Some(selector) = candidate.as_ref().and_then(Selector::from_candidate) else {
            self.status = "Not marked: this element has no text or accessibility label. Click the popup's title or message.".into();
            cx.notify();
            return;
        };
        let frame = self.live_frame.clone();
        self.append_recorded(
            Instant::now(),
            RecordedAction::PopupTrigger,
            candidate,
            "manual_popup",
            frame,
            cx,
        );
        self.popup_pick = false;
        self.popup_waiting = true;
        self.assert_hover = None;
        self.status = format!(
            "Popup marked ({}). Now close it: tap its close button or press Back.",
            selector.phrase_in(self.lang())
        );
        cx.notify();
    }
    /// Turns popup marking on or off; off while waiting drops the unfinished rule.
    fn toggle_popup(&mut self, cx: &mut Context<Self>) {
        if self.recording.is_none() {
            return;
        }
        if self.popup_pick || self.popup_waiting {
            self.popup_pick = false;
            self.popup_waiting = false;
            self.status = "Popup marking cancelled.".into();
        } else {
            self.popup_pick = true;
            self.assert_mode = false;
            self.status = "POPUP · Click the popup's title or message (nothing is sent), then close it as usual.".into();
        }
        self.assert_hover = None;
        cx.notify();
    }
    /// The nameable element under (x, y) on the verified element map; outer `None`
    /// while the map is not ready, inner `None` when nothing is there.
    fn candidate_at(&self, x: i32, y: i32) -> Option<Option<ElementCandidate>> {
        let (tree, generation, time) = self.action_tree.as_ref()?;
        if !self.targets_ready() {
            return None;
        }
        let frame = self.live_frame.as_ref()?;
        let hits = tree.hits(x as f32, y as f32, frame.native_width, frame.native_height);
        Some(readable_candidate(
            tree,
            hits,
            *generation,
            time.elapsed().as_millis() as u64,
        ))
    }
    /// Assert mode: tracks the element under the cursor for the preview overlay.
    fn update_assert_hover(&mut self, point: Option<(i32, i32)>, cx: &mut Context<Self>) {
        let lang = self.lang();
        let hover = point
            .filter(|_| self.picking() && self.recording.is_some())
            .and_then(|(x, y)| self.candidate_at(x, y))
            .flatten()
            .and_then(|c| {
                let bounds = c.bounds?;
                let sentence = Selector::from_candidate(&c).map(|target| {
                    if self.popup_pick {
                        format!("Popup: {}", target.phrase_in(lang))
                    } else {
                        format!(
                            "{} {}",
                            lang.keywords().then(),
                            Step::Visible { target }.sentence_in(lang)
                        )
                    }
                });
                Some((bounds, sentence))
            });
        if hover != self.assert_hover {
            self.assert_hover = hover;
            cx.notify();
        }
    }
    pub(super) fn clear_assert_hover(&mut self, cx: &mut Context<Self>) {
        if self.assert_hover.take().is_some() {
            cx.notify();
        }
    }
    fn native_point(&self, x: f32, y: f32) -> Option<(i32, i32)> {
        if self.inspect_mode || self.live_error {
            return None;
        }
        let frame = self.live_frame.as_ref()?;
        if frame.rotation != 0 {
            return None;
        }
        let (x, y) = self.transform.get()?.image_point(x, y)?;
        Some((
            (x * frame.native_width as f32 / frame.width as f32)
                .round()
                .clamp(0., frame.native_width.saturating_sub(1) as f32) as i32,
            (y * frame.native_height as f32 / frame.height as f32)
                .round()
                .clamp(0., frame.native_height.saturating_sub(1) as f32) as i32,
        ))
    }
    pub(super) fn pointer_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if self.inspect_mode {
            self.pick(event, cx);
            return;
        }
        if self.picking() {
            if let Some((x, y)) =
                self.native_point(event.position.x.into(), event.position.y.into())
            {
                if self.popup_pick {
                    self.popup_at(x, y, cx);
                } else {
                    self.assert_at(x, y, cx);
                }
            }
            return;
        }
        if self.gesture.is_some() {
            self.pointer_up(None, cx);
        }
        let Some((x, y)) = self.native_point(event.position.x.into(), event.position.y.into())
        else {
            return;
        };
        // A new touch sends any tap still waiting for the map first, in order.
        if let Some(held) = self.held_tap.take() {
            self.release_held_tap(held, cx);
        }
        // Recording without a verified element map: hold the touch until it is
        // clear whether it is a drag (sent at once) or a tap (named first).
        let held = self.recording.is_some() && !self.targets_ready();
        let target = if held {
            None
        } else {
            self.live_candidate(x, y)
        };
        let frame = self.live_frame.clone();
        let dispatched = held || self.queue_input(Input::Touch { x, y, down: true });
        let now = Instant::now();
        self.gesture = Some(Gesture {
            start: (x, y),
            last: (x, y),
            started: now,
            last_sent: now,
            target,
            frame,
            dispatched,
            held,
        });
        if !held {
            self.input_sent(now);
        }
        cx.notify();
    }
    /// After input reaches the device: the element map no longer matches the screen.
    fn input_sent(&mut self, now: Instant) {
        self.input_revision += 1;
        self.cancel_tree_job();
        self.action_tree = None;
        self.action_frame = None;
        self.last_input = now;
    }
    /// Starts waiting for the element map for a held tap; sends it once the map is
    /// ready or the deadline passes.
    fn hold_tap(&mut self, held: HeldTap, cx: &mut Context<Self>) {
        let id = held.id;
        self.held_tap = Some(held);
        self.status = "Mapping elements before sending the tap…".into();
        self.refresh_action_tree(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let done = this
                    .update(cx, |v, cx| {
                        let Some(h) = &v.held_tap else {
                            return true;
                        };
                        if h.id != id {
                            return true;
                        }
                        if v.targets_ready() || Instant::now() >= h.deadline {
                            let h = v.held_tap.take().unwrap();
                            v.release_held_tap(h, cx);
                            return true;
                        }
                        // Retry quickly once the screen holds still; a dump taken while
                        // it changes is discarded.
                        if !v.tree_pending
                            && v.settled_since.elapsed() > SETTLE
                            && v.last_tree.elapsed() > Duration::from_millis(150)
                        {
                            v.refresh_action_tree(cx);
                        }
                        false
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
    /// Sends a held tap and records it, named by the element map if it is ready.
    pub(super) fn release_held_tap(&mut self, held: HeldTap, cx: &mut Context<Self>) {
        let (x, y) = (held.x, held.y);
        let mapped = self.targets_ready();
        let target = self.live_candidate(x, y);
        let name = target
            .as_ref()
            .and_then(Selector::from_candidate)
            .map(|s| s.phrase_in(self.lang()));
        let now = Instant::now();
        let down = self.queue_input(Input::Touch { x, y, down: true });
        let action = match held.long {
            Some(duration) => {
                // Hold as long as the user did, then lift.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(duration).await;
                    let _ = this.update(cx, |v, _| {
                        v.queue_input(Input::Touch { x, y, down: false });
                    });
                })
                .detach();
                RecordedAction::LongPress {
                    x,
                    y,
                    duration_ms: duration.as_millis() as u64,
                }
            }
            None => {
                self.queue_input(Input::Touch { x, y, down: false });
                RecordedAction::Tap { x, y }
            }
        };
        self.focused_candidate = target.clone();
        self.append_recorded(
            now,
            action,
            target,
            if down { "queued" } else { "failed" },
            held.frame,
            cx,
        );
        self.input_sent(now);
        self.status = match name {
            Some(name) => format!("Tap sent after mapping · {name}"),
            None if mapped => "Tap sent · the element there has no text or label".into(),
            None => "Tap sent without an element name: the screen did not settle in time".into(),
        };
        cx.notify();
    }
    pub(super) fn pointer_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let point = self.native_point(event.position.x.into(), event.position.y.into());
        if self.picking() {
            self.update_assert_hover(point, cx);
            return;
        }
        let Some(point) = point else {
            return;
        };
        // A held touch that moves is a drag: send it now, from where it started.
        if let Some(g) = &mut self.gesture
            && g.held
            && (point.0 - g.start.0).abs() + (point.1 - g.start.1).abs() >= 12
        {
            g.held = false;
            let start = g.start;
            let ok = self.queue_input(Input::Touch {
                x: start.0,
                y: start.1,
                down: true,
            });
            if let Some(g) = &mut self.gesture {
                g.dispatched = ok;
                // Due at once: the next move is sent without the 24 ms throttle.
                g.last_sent = Instant::now()
                    .checked_sub(Duration::from_millis(30))
                    .unwrap_or_else(Instant::now);
            }
            self.input_sent(Instant::now());
        }
        let send = if let Some(gesture) = &mut self.gesture {
            gesture.last = point;
            if gesture.last_sent.elapsed() > Duration::from_millis(24) {
                gesture.last_sent = Instant::now();
                true
            } else {
                false
            }
        } else {
            false
        };
        if send {
            let ok = self.queue_input(Input::Touch {
                x: point.0,
                y: point.1,
                down: true,
            });
            if let Some(g) = &mut self.gesture {
                g.dispatched &= ok;
            }
            cx.notify();
        }
    }
    pub(super) fn pointer_up(&mut self, event: Option<&MouseUpEvent>, cx: &mut Context<Self>) {
        if let Some(event) = event
            && let Some(p) = self.native_point(event.position.x.into(), event.position.y.into())
            && let Some(g) = &mut self.gesture
        {
            g.last = p;
        }
        let Some(g) = self.gesture.take() else {
            return;
        };
        if g.held {
            let pressed = g.started.elapsed();
            self.held_seq += 1;
            let held = HeldTap {
                id: self.held_seq,
                x: g.start.0,
                y: g.start.1,
                long: (pressed > Duration::from_millis(650)).then_some(pressed),
                frame: g.frame,
                deadline: Instant::now() + HOLD_LIMIT,
            };
            self.hold_tap(held, cx);
            return;
        }
        let sent = self.queue_input(Input::Touch {
            x: g.last.0,
            y: g.last.1,
            down: false,
        }) && g.dispatched;
        let distance = (g.last.0 - g.start.0).abs() + (g.last.1 - g.start.1).abs();
        let action = if distance < 12 && g.started.elapsed() > Duration::from_millis(650) {
            RecordedAction::LongPress {
                x: g.start.0,
                y: g.start.1,
                duration_ms: g.started.elapsed().as_millis() as u64,
            }
        } else if distance < 12 {
            RecordedAction::Tap {
                x: g.start.0,
                y: g.start.1,
            }
        } else {
            RecordedAction::Swipe {
                from: g.start,
                to: g.last,
                duration_ms: g.started.elapsed().as_millis() as u64,
            }
        };
        self.focused_candidate = g.target.clone();
        self.append_recorded(
            g.started,
            action,
            g.target,
            if sent { "queued" } else { "failed" },
            g.frame,
            cx,
        );
        self.last_input = Instant::now();
        cx.notify();
    }
    pub(super) fn queue_input(&mut self, input: Input) -> bool {
        match self
            .live
            .as_ref()
            .ok_or_else(|| core::InspectError::new("live", "Live device is not connected"))
            .and_then(|live| live.send(input))
        {
            Ok(()) => true,
            Err(e) => {
                self.status = e.to_string();
                false
            }
        }
    }
    pub(super) fn send_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.inspect_mode || self.live_error {
            return;
        }
        let now = Instant::now();
        let sent = self.queue_input(Input::Key(key.into()));
        self.append_recorded(
            now,
            RecordedAction::Key { key: key.into() },
            None,
            if sent { "queued" } else { "failed" },
            self.live_frame.clone(),
            cx,
        );
        self.input_revision += 1;
        self.cancel_tree_job();
        self.action_tree = None;
        self.action_frame = None;
        self.focused_candidate = None;
        self.last_input = now;
        cx.notify();
    }
    pub(super) fn send_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspect_mode || self.live_error {
            return;
        }
        let value = self.text_input.read(cx).value().to_string();
        if value.is_empty() {
            return;
        }
        if !value.is_ascii() || value.len() > 1024 {
            self.status =
                "Native emulator text input currently accepts up to 1024 ASCII characters.".into();
            cx.notify();
            return;
        }
        let now = Instant::now();
        let secret = self.focused_candidate.as_ref().is_some_and(|c| c.password);
        let sent = self.queue_input(Input::Text(value.clone()));
        self.text_parameter += 1;
        self.append_recorded(
            now,
            RecordedAction::EnterText {
                parameter: format!("INPUT_{}", self.text_parameter),
                value: (!secret).then_some(value),
            },
            self.focused_candidate.clone(),
            if sent { "queued" } else { "failed" },
            self.live_frame.clone(),
            cx,
        );
        self.text_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.input_revision += 1;
        self.cancel_tree_job();
        self.action_tree = None;
        self.action_frame = None;
        self.last_input = now;
        cx.notify();
    }
    /// Device controls under the screen in Live mode: Android-style navigation and
    /// text for the focused field. In Inspect mode only a short hint.
    pub(super) fn device_bar(&self, cx: &mut Context<Self>) -> Div {
        let bar = div()
            .flex_none()
            .px_5()
            .pb_3()
            .flex()
            .flex_col()
            .items_center()
            .gap_2();
        let hint = |s: &'static str| text(s).text_xs().text_color(rgb(MUTED));
        if self.demo {
            return bar.child(hint("Synthetic demo · no device actions"));
        }
        if self.inspect_mode {
            return bar.child(hint(
                "INSPECT · Frozen snapshot · select an element for properties or Assert visible · Live returns to device controls",
            ));
        }
        let ready = self.live_ready();
        let can_assert = ready && self.recording.is_some();
        let assert_on = self.assert_mode && can_assert;
        let popup_on = (self.popup_pick || self.popup_waiting) && can_assert;
        // Assert and Popup only make sense when the recording writes a scenario.
        let scenario_tools = !self.recording_evidence_only();
        let ios = self.platform() == core::feature::Platform::Ios;
        let assert_button = icon_button(
            "assert-mode",
            "assert",
            "Assert visible · click an element you expect on screen",
            can_assert,
            if assert_on { ACCENT } else { TEXT },
        )
        .when(assert_on, |d| d.bg(rgb(SELECTED)))
        .on_click(cx.listener(|v, _, _, cx| {
            if v.recording.is_some() {
                v.assert_mode = !v.assert_mode;
                v.popup_pick = false;
                v.assert_hover = None;
                v.status = if v.assert_mode {
                    "ASSERT · Click the element that should be visible. Click Assert again to go back to tapping.".into()
                } else {
                    "LIVE · Clicks tap the device again.".into()
                };
                cx.notify();
            }
        }));
        let popup_button = icon_button(
            "popup-mode",
            "popup",
            "Popup · mark a popup that may appear on its own",
            can_assert,
            if popup_on { RECORD } else { TEXT },
        )
        .when(popup_on, |d| d.bg(rgb(SELECTED)))
        .on_click(cx.listener(|v, _, _, cx| v.toggle_popup(cx)));
        let separator = || div().w(px(1.)).h(px(20.)).mx_1().bg(rgb(BORDER));
        let nav = [
            icon_button(
                "back",
                "back",
                if ios {
                    "Back · not available on iOS"
                } else {
                    "Back"
                },
                ready && !ios,
                TEXT,
            )
            .on_click(cx.listener(|v, _, _, cx| {
                if v.platform() != core::feature::Platform::Ios {
                    v.send_key("GoBack", cx);
                }
            }))
            .into_any_element(),
            icon_button("home", "home", "Home", ready, TEXT)
                .on_click(cx.listener(|v, _, _, cx| v.send_key("GoHome", cx)))
                .into_any_element(),
        ];
        let field = div()
            .w(px(180.))
            .child(TextField::new(&self.text_input).disabled(!ready));
        let send = icon_button(
            "send-text",
            "send",
            "Send text to the focused field (Enter)",
            ready,
            TEXT,
        )
        .on_click(cx.listener(|v, _, window, cx| v.send_text(window, cx)));
        let tools = scenario_tools.then_some([assert_button, popup_button]);
        // One row of icons, like a device toolbar; the text field sits under it.
        let mut icons = div()
            .flex()
            .items_center()
            .gap_1()
            .p_1()
            .rounded_xl()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .children(nav);
        if let Some(tools) = tools {
            icons = icons.child(separator()).children(tools);
        }
        let group = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(icons)
            .child(div().flex().items_center().gap_1().child(field).child(send));
        bar.child(group)
        .child(hint(if self.popup_pick && can_assert {
            "POPUP · Click the popup's title or message · nothing is sent to the device"
        } else if self.popup_waiting && can_assert {
            "POPUP · Now close the popup: tap its close button or press Back"
        } else if assert_on {
            "ASSERT · Click an element to expect it visible · nothing is sent to the device"
        } else if self.recording.is_some() && !scenario_tools {
            "Click or drag to tap or swipe · recording evidence: video, screenshots and notes"
        } else if self.recording.is_some() {
            "Click or drag to tap or swipe · Assert marks expected results · Popup handles popups that appear on their own"
        } else {
            "Click or drag on the screen to tap or swipe · Enter sends text to the focused field"
        }))
    }
}
