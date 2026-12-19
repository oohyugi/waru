//! Replays a [`Scenario`] through a platform driver.
//!
//! The runner knows only what the step vocabulary knows: elements by visible text or
//! accessibility label, screen-relative gestures, back/home and app bindings. A
//! platform (Android today; web or iOS later) implements [`AppDriver`].
use crate::{
    Cancellation, InspectError, Rect, Result,
    scenario::{AppBinding, Direction, PopupRule, Scenario, Selector, Step},
};
use serde::Serialize;
use std::{
    cell::RefCell,
    thread,
    time::{Duration, Instant},
};

/// What a user or screen reader perceives of one element.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub text: String,
    /// Accessibility label: Android content-desc, web aria-label, iOS accessibilityLabel.
    pub label: String,
    pub bounds: Rect,
    pub scrollable: bool,
}
#[derive(Clone, Debug)]
pub struct Screen {
    pub width: f32,
    pub height: f32,
    pub elements: Vec<Element>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Back,
    Home,
}
pub trait AppDriver: Send + Sync {
    fn screen(&self, cancel: &Cancellation) -> Result<Screen>;
    fn tap(&self, x: f32, y: f32, cancel: &Cancellation) -> Result<()>;
    fn long_press(&self, x: f32, y: f32, cancel: &Cancellation) -> Result<()>;
    fn swipe(&self, from: (f32, f32), to: (f32, f32), cancel: &Cancellation) -> Result<()>;
    fn type_text(&self, text: &str, cancel: &Cancellation) -> Result<()>;
    fn press(&self, key: Key, cancel: &Cancellation) -> Result<()>;
    /// Starts the app from a clean state and waits until it is in front.
    fn open_app(
        &self,
        app: &str,
        binding: Option<&AppBinding>,
        cancel: &Cancellation,
    ) -> Result<()>;
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Failed,
    Skipped,
}
#[derive(Clone, Debug, Serialize)]
pub struct StepResult {
    pub index: usize,
    pub sentence: String,
    pub outcome: Outcome,
    pub detail: String,
    pub duration_ms: u64,
    /// Popups (`Latar:` rules) closed during this step.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub popups: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// How long an element may take to appear.
    pub wait: Duration,
    /// The same for the first step after opening an app: its first screen can sit
    /// behind a splash screen for a long time on a busy device.
    pub after_open: Duration,
    pub poll: Duration,
    /// Pause after each action so the next screen can start rendering.
    pub settle: Duration,
    pub max_scrolls: usize,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            wait: Duration::from_secs(5),
            after_open: Duration::from_secs(30),
            poll: Duration::from_millis(250),
            settle: Duration::from_millis(400),
            max_scrolls: 12,
        }
    }
}

fn fail(message: impl Into<String>) -> InspectError {
    InspectError::new("replay", message)
}
fn center(b: Rect) -> (f32, f32) {
    ((b.left + b.right) / 2., (b.top + b.bottom) / 2.)
}
/// The on-screen element that best matches: an exact text or label before one line
/// of a multi-line label, then the first in screen order.
fn find(screen: &Screen, selector: &Selector) -> Option<Rect> {
    screen
        .elements
        .iter()
        .filter_map(|e| Some((selector.rank(&e.text, &e.label)?, e.bounds)))
        .filter(|(_, b)| {
            let (x, y) = center(*b);
            b.valid() && x >= 0. && y >= 0. && x < screen.width && y < screen.height
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, b)| b)
}
/// Changes when the visible content changes; equal before and after a scroll means
/// the list cannot move further that way.
fn signature(screen: &Screen) -> Vec<(String, String, i32)> {
    screen
        .elements
        .iter()
        .filter(|e| !e.text.is_empty() || !e.label.is_empty())
        .map(|e| (e.text.clone(), e.label.clone(), e.bounds.top as i32))
        .collect()
}
fn resolve_value(value: &str) -> Result<String> {
    match value.strip_prefix('<').and_then(|v| v.strip_suffix('>')) {
        Some(name) => std::env::var(format!("WARU_{name}")).map_err(|_| {
            fail(format!(
                "The value \"{value}\" is not stored in the scenario; run waru. with WARU_{name}=…"
            ))
        }),
        None => Ok(value.into()),
    }
}

/// `replay-<started>.json` content.
pub fn report_json(
    scenario: &Scenario,
    serial: &str,
    started_unix_ms: u64,
    results: &[StepResult],
) -> String {
    let passed = results.len() == scenario.steps.len()
        && results.iter().all(|r| r.outcome == Outcome::Passed);
    serde_json::to_string_pretty(&serde_json::json!({
        "scenario": scenario.title,
        "serial": serial,
        "started_unix_ms": started_unix_ms,
        "passed": passed,
        "fingerprint": scenario.fingerprint(),
        "background_steps": scenario.background,
        "steps": results,
    }))
    .expect("serializable report")
}
/// How often one step may close popups before it gives up: a popup that keeps
/// coming back is a failure, not a loop.
const MAX_POPUPS_PER_STEP: usize = 3;

pub struct Runner<'a> {
    pub driver: &'a dyn AppDriver,
    pub scenario: &'a Scenario,
    pub cancel: &'a Cancellation,
    pub timing: Timing,
    /// Popups closed during the current step.
    handled: RefCell<Vec<String>>,
    /// Element wait for the current step.
    wait: std::cell::Cell<Duration>,
    /// Popups closed whenever they show: `Latar:` rules and optional popup steps.
    rules: Vec<PopupRule>,
}
impl<'a> Runner<'a> {
    pub fn new(
        driver: &'a dyn AppDriver,
        scenario: &'a Scenario,
        cancel: &'a Cancellation,
    ) -> Self {
        Self {
            driver,
            scenario,
            cancel,
            timing: Timing::default(),
            handled: RefCell::new(Vec::new()),
            wait: std::cell::Cell::new(Timing::default().wait),
            rules: scenario
                .popups
                .iter()
                .cloned()
                .chain(scenario.steps.iter().filter_map(|s| match s {
                    Step::Optional { trigger, then } => Some(PopupRule {
                        trigger: trigger.clone(),
                        action: (**then).clone(),
                    }),
                    _ => None,
                }))
                .collect(),
        }
    }
}
impl Runner<'_> {
    /// Closes the first `Latar:` popup visible on `screen`. `true` when it acted,
    /// so the caller reads the screen again.
    fn close_popup(&self, screen: &Screen) -> Result<bool> {
        let Some(rule) = self
            .rules
            .iter()
            .find(|r| find(screen, &r.trigger).is_some())
        else {
            return Ok(false);
        };
        let name = rule.trigger.phrase();
        if self.handled.borrow().len() >= MAX_POPUPS_PER_STEP {
            return Err(fail(format!(
                "Popup {name} still shows after closing it {MAX_POPUPS_PER_STEP} times"
            )));
        }
        self.dismiss(rule, screen)?;
        self.handled.borrow_mut().push(name);
        self.sleep(self.timing.settle)?;
        Ok(true)
    }
    fn dismiss(&self, rule: &PopupRule, screen: &Screen) -> Result<()> {
        let (d, c) = (self.driver, self.cancel);
        match &rule.action {
            Step::Tap { target } => {
                let bounds = find(screen, target).ok_or_else(|| {
                    fail(format!(
                        "Popup is visible, but its close button ({}) was not found",
                        target.phrase()
                    ))
                })?;
                let (x, y) = center(bounds);
                d.tap(x, y, c)
            }
            Step::TapPoint { x, y } => d.tap(x * screen.width, y * screen.height, c),
            _ => d.press(Key::Back, c),
        }
    }
    /// Before a step that does not wait for an element: close popups already shown.
    fn clear_popups(&self) -> Result<()> {
        if self.rules.is_empty() {
            return Ok(());
        }
        while self.close_popup(&self.driver.screen(self.cancel)?)? {}
        Ok(())
    }
    fn sleep(&self, d: Duration) -> Result<()> {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.cancel.is_cancelled() {
                return Err(InspectError::new("cancelled", "Run stopped"));
            }
            thread::sleep(Duration::from_millis(20).min(end - Instant::now()));
        }
        Ok(())
    }
    /// Waits for the element; never scrolls (a scroll is its own step).
    fn wait_for(&self, selector: &Selector) -> Result<(f32, f32)> {
        let wait = self.wait.get();
        let end = Instant::now() + wait;
        loop {
            let screen = self.driver.screen(self.cancel);
            if let Ok(screen) = &screen {
                // A popup may cover the element or appear while waiting.
                if self.close_popup(screen)? {
                    continue;
                }
                if let Some(bounds) = find(screen, selector) {
                    return Ok(center(bounds));
                }
            }
            if Instant::now() >= end {
                return Err(match screen {
                    Err(e) => e,
                    Ok(_) => fail(format!(
                        "Element {} not visible within {} seconds",
                        selector.phrase(),
                        wait.as_secs()
                    )),
                });
            }
            self.sleep(self.timing.poll)?;
        }
    }
    /// Swipes until the element shows: in `direction` (finger up when not given),
    /// on the scrollable area holding `anchor` (else the largest one), then the
    /// other way once that end is reached.
    fn scroll_to(
        &self,
        selector: &Selector,
        direction: Option<Direction>,
        anchor: Option<&Selector>,
    ) -> Result<(f32, f32)> {
        let mut scrolls = 0;
        let mut direction = direction.unwrap_or(Direction::Up);
        let mut reversed = false;
        let mut previous = None;
        // The area and the line the finger moves along, fixed at the first swipe:
        // the anchor scrolls away with the content.
        let mut path: Option<(Rect, Option<(f32, f32)>)> = None;
        loop {
            let screen = self.driver.screen(self.cancel)?;
            if self.close_popup(&screen)? {
                continue;
            }
            if let Some(bounds) = find(&screen, selector) {
                return Ok(center(bounds));
            }
            let signature = signature(&screen);
            if previous.as_ref() == Some(&signature) {
                if reversed {
                    return Err(fail(
                        "Element not found after swiping to both ends of the area",
                    ));
                }
                reversed = true;
                direction = direction.opposite();
            }
            if scrolls >= self.timing.max_scrolls {
                return Err(fail(format!("Element not found after {scrolls} swipes")));
            }
            previous = Some(signature);
            let (area, at) = *path.get_or_insert_with(|| {
                let at = anchor.and_then(|a| find(&screen, a)).map(center);
                let scrollable = screen
                    .elements
                    .iter()
                    .filter(|e| e.scrollable && e.bounds.valid())
                    .map(|e| e.bounds);
                let area = match at {
                    // The innermost scrollable area under the anchor.
                    Some((x, y)) => scrollable
                        .filter(|b| x >= b.left && x <= b.right && y >= b.top && y <= b.bottom)
                        .min_by(|a, b| {
                            (a.width() * a.height()).total_cmp(&(b.width() * b.height()))
                        }),
                    None => scrollable.max_by(|a, b| {
                        (a.width() * a.height()).total_cmp(&(b.width() * b.height()))
                    }),
                };
                (
                    area.unwrap_or(Rect {
                        left: 0.,
                        top: 0.,
                        right: screen.width,
                        bottom: screen.height,
                    }),
                    at,
                )
            });
            let x = at.map_or((area.left + area.right) / 2., |p| p.0);
            let y = at.map_or((area.top + area.bottom) / 2., |p| p.1);
            let (near, far) = (0.3, 0.75);
            let (from, to) = match direction {
                Direction::Up => (
                    (x, area.top + area.height() * far),
                    (x, area.top + area.height() * near),
                ),
                Direction::Down => (
                    (x, area.top + area.height() * near),
                    (x, area.top + area.height() * far),
                ),
                Direction::Left => (
                    (area.left + area.width() * far, y),
                    (area.left + area.width() * near, y),
                ),
                Direction::Right => (
                    (area.left + area.width() * near, y),
                    (area.left + area.width() * far, y),
                ),
            };
            self.driver.swipe(from, to, self.cancel)?;
            scrolls += 1;
            self.sleep(self.timing.settle)?;
        }
    }
    fn act(&self, step: &Step) -> Result<String> {
        let d = self.driver;
        let c = self.cancel;
        let at = |(x, y): (f32, f32)| format!("({x:.0}, {y:.0})");
        let detail = match step {
            Step::OpenApp { app } => {
                d.open_app(app, self.scenario.apps.get(app), c)?;
                "app opened".into()
            }
            Step::Tap { target } => {
                let p = self.wait_for(target)?;
                d.tap(p.0, p.1, c)?;
                format!("tapped at {}", at(p))
            }
            Step::LongPress { target } => {
                let p = self.wait_for(target)?;
                d.long_press(p.0, p.1, c)?;
                format!("long-pressed at {}", at(p))
            }
            Step::ScrollTo {
                target,
                direction,
                anchor,
            } => {
                let p = self.scroll_to(target, *direction, anchor.as_ref())?;
                format!("visible at {}", at(p))
            }
            Step::Swipe { direction } => {
                let s = d.screen(c)?;
                let (w, h) = (s.width, s.height);
                let (from, to) = match direction {
                    Direction::Up => ((0.5, 0.7), (0.5, 0.3)),
                    Direction::Down => ((0.5, 0.3), (0.5, 0.7)),
                    Direction::Left => ((0.8, 0.5), (0.2, 0.5)),
                    Direction::Right => ((0.2, 0.5), (0.8, 0.5)),
                };
                d.swipe((from.0 * w, from.1 * h), (to.0 * w, to.1 * h), c)?;
                "screen swiped".into()
            }
            Step::EnterText { target, value } => {
                let value = resolve_value(value)?;
                if let Some(target) = target {
                    let p = self.wait_for(target)?;
                    d.tap(p.0, p.1, c)?;
                    self.sleep(self.timing.settle)?;
                }
                d.type_text(&value, c)?;
                format!("{} characters typed", value.chars().count())
            }
            Step::PressBack => {
                d.press(Key::Back, c)?;
                "back button pressed".into()
            }
            Step::PressHome => {
                d.press(Key::Home, c)?;
                "home button pressed".into()
            }
            Step::Visible { target } => format!("visible at {}", at(self.wait_for(target)?)),
            Step::TapPoint { x, y } => {
                let s = d.screen(c)?;
                let p = (x * s.width, y * s.height);
                d.tap(p.0, p.1, c)?;
                format!("tapped at {}", at(p))
            }
            Step::Optional { trigger, then } => {
                let rule = PopupRule {
                    trigger: trigger.clone(),
                    action: (**then).clone(),
                };
                let end = Instant::now() + self.wait.get();
                loop {
                    if let Ok(screen) = d.screen(c)
                        && find(&screen, trigger).is_some()
                    {
                        self.dismiss(&rule, &screen)?;
                        break "popup appeared and was closed".to_string();
                    }
                    if Instant::now() >= end {
                        break "popup did not appear, skipped".to_string();
                    }
                    self.sleep(self.timing.poll)?;
                }
            }
            Step::Unsupported { .. } => {
                return Err(fail("No mapping for this sentence yet"));
            }
        };
        if !matches!(step, Step::Visible { .. } | Step::ScrollTo { .. }) {
            self.sleep(self.timing.settle)?;
        }
        Ok(detail)
    }
    /// Runs one step and reports it; the caller stops at the first failure.
    pub fn run_step(&self, index: usize) -> StepResult {
        let step = &self.scenario.steps[index];
        let started = Instant::now();
        self.handled.borrow_mut().clear();
        let after_open =
            index > 0 && matches!(self.scenario.steps[index - 1], Step::OpenApp { .. });
        self.wait.set(if after_open {
            self.timing.after_open.max(self.timing.wait)
        } else {
            self.timing.wait
        });
        let waits = matches!(
            step,
            Step::Tap { .. }
                | Step::LongPress { .. }
                | Step::ScrollTo { .. }
                | Step::Visible { .. }
                | Step::OpenApp { .. }
                | Step::Optional { .. }
                | Step::EnterText {
                    target: Some(_),
                    ..
                }
        );
        let result = if waits {
            self.act(step)
        } else {
            self.clear_popups().and_then(|()| self.act(step))
        };
        let popups = self.handled.take();
        let result = result.map(|detail| {
            if popups.is_empty() {
                detail
            } else {
                format!("{detail} · popup closed: {}", popups.join(", "))
            }
        });
        StepResult {
            index: index + 1,
            sentence: step.sentence(),
            outcome: if result.is_ok() {
                Outcome::Passed
            } else {
                Outcome::Failed
            },
            detail: result.unwrap_or_else(|e| e.message),
            duration_ms: started.elapsed().as_millis() as u64,
            popups,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A list of items 0..n, 200 px each, of which a 1000 px window is visible.
    struct FakeList {
        offset: Mutex<f32>,
        items: usize,
        log: Mutex<Vec<String>>,
        /// Screen reads until a popup covers the list; `Some(0)` = showing.
        popup_in: Mutex<Option<u32>>,
        /// The popup comes back right after it is closed.
        popup_sticky: bool,
    }
    impl FakeList {
        fn new(items: usize) -> Self {
            Self {
                offset: Mutex::new(0.),
                items,
                log: Mutex::default(),
                popup_in: Mutex::new(None),
                popup_sticky: false,
            }
        }
        fn with_popup(mut self, after_reads: u32, sticky: bool) -> Self {
            self.popup_in = Mutex::new(Some(after_reads));
            self.popup_sticky = sticky;
            self
        }
    }
    fn rect(top: f32, bottom: f32) -> Rect {
        Rect {
            left: 0.,
            top,
            right: 500.,
            bottom,
        }
    }
    impl AppDriver for FakeList {
        fn screen(&self, _: &Cancellation) -> Result<Screen> {
            let mut popup = self.popup_in.lock().unwrap();
            if let Some(n) = popup.as_mut() {
                if *n == 0 {
                    // A modal: the list below is hidden from accessibility.
                    return Ok(Screen {
                        width: 500.,
                        height: 1000.,
                        elements: vec![
                            Element {
                                text: "Masuk untuk lanjut".into(),
                                label: String::new(),
                                bounds: rect(300., 400.),
                                scrollable: false,
                            },
                            Element {
                                text: String::new(),
                                label: "Tutup".into(),
                                bounds: rect(500., 600.),
                                scrollable: false,
                            },
                        ],
                    });
                }
                *n -= 1;
            }
            drop(popup);
            let offset = *self.offset.lock().unwrap();
            let mut elements = vec![Element {
                text: String::new(),
                label: String::new(),
                bounds: Rect {
                    left: 0.,
                    top: 0.,
                    right: 500.,
                    bottom: 1000.,
                },
                scrollable: true,
            }];
            for i in 0..self.items {
                let top = i as f32 * 200. - offset;
                if top >= 0. && top + 200. <= 1000. {
                    elements.push(Element {
                        text: format!("Item {i}"),
                        label: String::new(),
                        bounds: Rect {
                            left: 0.,
                            top,
                            right: 500.,
                            bottom: top + 200.,
                        },
                        scrollable: false,
                    });
                }
            }
            Ok(Screen {
                width: 500.,
                height: 1000.,
                elements,
            })
        }
        fn tap(&self, x: f32, y: f32, _: &Cancellation) -> Result<()> {
            let mut popup = self.popup_in.lock().unwrap();
            if *popup == Some(0) && (500. ..600.).contains(&y) {
                *popup = self.popup_sticky.then_some(0);
                self.log.lock().unwrap().push("close popup".into());
                return Ok(());
            }
            self.log.lock().unwrap().push(format!("tap {x} {y}"));
            Ok(())
        }
        fn long_press(&self, _: f32, _: f32, _: &Cancellation) -> Result<()> {
            Ok(())
        }
        fn swipe(&self, from: (f32, f32), to: (f32, f32), _: &Cancellation) -> Result<()> {
            let max = (self.items as f32 * 200. - 1000.).max(0.);
            let mut offset = self.offset.lock().unwrap();
            *offset = (*offset + from.1 - to.1).clamp(0., max);
            self.log.lock().unwrap().push("swipe".into());
            Ok(())
        }
        fn type_text(&self, text: &str, _: &Cancellation) -> Result<()> {
            self.log.lock().unwrap().push(format!("type {text}"));
            Ok(())
        }
        fn press(&self, _: Key, _: &Cancellation) -> Result<()> {
            Ok(())
        }
        fn open_app(&self, app: &str, _: Option<&AppBinding>, _: &Cancellation) -> Result<()> {
            self.log.lock().unwrap().push(format!("open {app}"));
            Ok(())
        }
    }
    fn run(driver: &FakeList, steps: Vec<Step>) -> Vec<StepResult> {
        run_with(driver, steps, vec![])
    }
    fn run_with(driver: &FakeList, steps: Vec<Step>, popups: Vec<PopupRule>) -> Vec<StepResult> {
        let scenario = Scenario {
            schema_version: 1,
            background: 0,
            feature: String::new(),
            description: vec![],
            title: String::new(),
            steps,
            apps: Default::default(),
            popups,
        };
        let cancel = Cancellation::default();
        let mut runner = Runner::new(driver, &scenario, &cancel);
        runner.timing = Timing {
            wait: Duration::from_millis(50),
            after_open: Duration::from_millis(50),
            poll: Duration::from_millis(10),
            settle: Duration::ZERO,
            max_scrolls: 12,
        };
        (0..scenario.steps.len())
            .map(|i| runner.run_step(i))
            .collect()
    }

    #[test]
    fn scrolls_until_found_then_taps_its_center() {
        let list = FakeList::new(20);
        let results = run(
            &list,
            vec![
                Step::ScrollTo {
                    direction: None,
                    anchor: None,
                    target: Selector::text("Item 9"),
                },
                Step::Tap {
                    target: Selector::text("Item 9"),
                },
            ],
        );
        assert!(
            results.iter().all(|r| r.outcome == Outcome::Passed),
            "{results:?}"
        );
        let log = list.log.lock().unwrap();
        let offset = *list.offset.lock().unwrap();
        assert!(log.iter().filter(|l| *l == "swipe").count() >= 1);
        assert_eq!(
            log.last().unwrap(),
            &format!("tap 250 {}", 9. * 200. - offset + 100.)
        );
    }

    #[test]
    fn swipe_on_the_anchor_turns_around_at_the_end() {
        // Swiping down at the top moves nothing, so the runner turns around.
        let list = FakeList::new(20);
        let results = run(
            &list,
            vec![Step::parse(
                "pengguna swipe ke \"bawah\" pada teks \"Item 1\" untuk mencari teks \"Item 12\"",
            )],
        );
        assert_eq!(results[0].outcome, Outcome::Passed, "{results:?}");
        assert!(*list.offset.lock().unwrap() > 0.);
        // An anchor that is not on screen falls back to the largest scrollable area.
        let list = FakeList::new(20);
        let results = run(
            &list,
            vec![Step::parse(
                "pengguna swipe ke \"atas\" pada teks \"Tidak ada\" untuk mencari teks \"Item 9\"",
            )],
        );
        assert_eq!(results[0].outcome, Outcome::Passed, "{results:?}");
    }
    #[test]
    fn text_prefers_the_element_whose_whole_text_it_is() {
        // A home screen: grid items `Explore` / `Shops` sit above the tab
        // `Explore` / `Explore` / `Tab 2 dari 4` in screen order.
        let element = |label: &str, top: f32| Element {
            text: String::new(),
            label: label.into(),
            bounds: Rect {
                left: 0.,
                top,
                right: 180.,
                bottom: top + 100.,
            },
            scrollable: false,
        };
        let screen = Screen {
            width: 720.,
            height: 1280.,
            elements: vec![
                element("Explore\nShops", 700.),
                element("Explore\nDeals", 700.),
                element("Explore\nExplore\nTab 2 dari 4", 1116.),
            ],
        };
        assert_eq!(
            find(&screen, &Selector::text("Explore")).unwrap().top,
            1116.
        );
        assert_eq!(find(&screen, &Selector::text("Shops")).unwrap().top, 700.);
    }
    #[test]
    fn tap_never_scrolls_and_fails_when_element_is_off_screen() {
        let list = FakeList::new(20);
        let results = run(
            &list,
            vec![Step::Tap {
                target: Selector::text("Item 9"),
            }],
        );
        assert_eq!(results[0].outcome, Outcome::Failed);
        assert!(list.log.lock().unwrap().is_empty());
    }

    #[test]
    fn scroll_reports_missing_element_after_both_ends() {
        let list = FakeList::new(8);
        let results = run(
            &list,
            vec![Step::ScrollTo {
                direction: None,
                anchor: None,
                target: Selector::text("Item 99"),
            }],
        );
        assert_eq!(results[0].outcome, Outcome::Failed);
        assert!(
            results[0].detail.contains("both ends"),
            "{}",
            results[0].detail
        );
    }

    #[test]
    fn unsupported_and_secret_values_fail_with_a_reason() {
        let list = FakeList::new(1);
        let results = run(
            &list,
            vec![
                Step::Unsupported {
                    sentence: "sudah login".into(),
                },
                Step::EnterText {
                    target: None,
                    value: "<WARU_TEST_UNSET_VALUE>".into(),
                },
            ],
        );
        assert!(results[0].detail.contains("mapping"));
        assert!(results[1].detail.contains("WARU_WARU_TEST_UNSET_VALUE"));
    }

    fn close_rule() -> PopupRule {
        PopupRule {
            trigger: Selector::text("Masuk untuk lanjut"),
            action: Step::Tap {
                target: Selector::label("Tutup"),
            },
        }
    }

    #[test]
    fn popup_appearing_while_waiting_is_closed_and_the_step_continues() {
        // Appears on the second screen read, i.e. after the first step started.
        let list = FakeList::new(5).with_popup(1, false);
        let results = run_with(
            &list,
            vec![
                Step::Visible {
                    target: Selector::text("Item 0"),
                },
                Step::Tap {
                    target: Selector::text("Item 2"),
                },
                Step::Swipe {
                    direction: Direction::Up,
                },
            ],
            vec![close_rule()],
        );
        assert!(
            results.iter().all(|r| r.outcome == Outcome::Passed),
            "{results:?}"
        );
        let closed: usize = results.iter().map(|r| r.popups.len()).sum();
        assert_eq!(closed, 1, "{results:?}");
        assert!(
            list.log
                .lock()
                .unwrap()
                .contains(&"tap 250 500".to_string())
        );
    }

    fn optional_close() -> Step {
        let rule = close_rule();
        Step::Optional {
            trigger: rule.trigger,
            then: Box::new(rule.action),
        }
    }
    #[test]
    fn optional_popup_step_closes_it_or_is_skipped() {
        // Showing: closed by the step itself.
        let list = FakeList::new(5).with_popup(0, false);
        let results = run_with(
            &list,
            vec![
                optional_close(),
                Step::Tap {
                    target: Selector::text("Item 1"),
                },
            ],
            vec![],
        );
        assert!(
            results.iter().all(|r| r.outcome == Outcome::Passed),
            "{results:?}"
        );
        assert_eq!(results[0].detail, "popup appeared and was closed");
        // Not showing: skipped, and the scenario carries on.
        let list = FakeList::new(5);
        let results = run_with(&list, vec![optional_close()], vec![]);
        assert_eq!(results[0].outcome, Outcome::Passed);
        assert_eq!(results[0].detail, "popup did not appear, skipped");
        // Showing at another step: closed there, like a `Latar:` rule; the
        // optional step itself is then skipped.
        let list = FakeList::new(5).with_popup(0, false);
        let results = run_with(
            &list,
            vec![
                Step::Visible {
                    target: Selector::text("Item 0"),
                },
                optional_close(),
            ],
            vec![],
        );
        assert!(
            results.iter().all(|r| r.outcome == Outcome::Passed),
            "{results:?}"
        );
        assert_eq!(results[1].detail, "popup did not appear, skipped");
        assert_eq!(
            results.iter().map(|r| r.popups.len()).sum::<usize>(),
            1,
            "{results:?}"
        );
    }
    #[test]
    fn without_a_rule_the_popup_fails_the_step() {
        let list = FakeList::new(5).with_popup(0, false);
        let results = run(
            &list,
            vec![Step::Tap {
                target: Selector::text("Item 1"),
            }],
        );
        assert_eq!(results[0].outcome, Outcome::Failed);
    }

    #[test]
    fn a_popup_that_keeps_coming_back_fails_instead_of_looping() {
        let list = FakeList::new(5).with_popup(0, true);
        let results = run_with(
            &list,
            vec![Step::Tap {
                target: Selector::text("Item 1"),
            }],
            vec![close_rule()],
        );
        assert_eq!(results[0].outcome, Outcome::Failed);
        assert!(
            results[0].detail.contains("still shows"),
            "{}",
            results[0].detail
        );
    }
}

/// One scenario run, for [`junit_xml`] and [`crate::report::html`].
#[derive(Clone, Debug, Default)]
pub struct JunitCase {
    pub feature: String,
    pub name: String,
    pub seconds: f64,
    /// Why it failed (the step and its detail); `None` when it passed.
    pub failure: Option<String>,
    /// One line per step that ran, as `waru run` prints it.
    pub log: Vec<String>,
    /// The steps that ran, in order.
    pub steps: Vec<StepResult>,
    /// How many of the first steps are the feature's Background.
    pub background: usize,
    /// The sentences of the steps after a failed one, which did not run.
    pub not_run: Vec<String>,
    /// The screen when it failed, as a JPEG.
    pub screenshot: Option<Vec<u8>>,
}
/// A step's line in the log: `✓ 1. the user taps text "OK" — tapped (0.4s)`.
pub fn step_line(r: &StepResult) -> String {
    let mark = if r.outcome == Outcome::Passed {
        "✓"
    } else {
        "✗"
    };
    format!(
        "{mark} {}. {} — {} ({:.1}s)",
        r.index,
        r.sentence,
        r.detail,
        r.duration_ms as f64 / 1000.
    )
}
/// A JUnit XML report, read by CI: one `<testsuite>` per feature, in the
/// order its first case comes.
pub fn junit_xml(cases: &[JunitCase]) -> String {
    fn esc(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }
    let mut features: Vec<&str> = vec![];
    for case in cases {
        if !features.contains(&case.feature.as_str()) {
            features.push(&case.feature);
        }
    }
    let failures = |of: &[&JunitCase]| of.iter().filter(|c| c.failure.is_some()).count();
    let time = |of: &[&JunitCase]| of.iter().map(|c| c.seconds).sum::<f64>();
    let all: Vec<&JunitCase> = cases.iter().collect();
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"waru\" tests=\"{}\" failures=\"{}\" time=\"{:.3}\">\n",
        all.len(),
        failures(&all),
        time(&all)
    );
    for feature in features {
        let of: Vec<&JunitCase> = cases.iter().filter(|c| c.feature == feature).collect();
        out.push_str(&format!(
            "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" time=\"{:.3}\">\n",
            esc(feature),
            of.len(),
            failures(&of),
            time(&of)
        ));
        for case in of {
            let head = format!(
                "    <testcase classname=\"{}\" name=\"{}\" time=\"{:.3}\"",
                esc(&case.feature),
                esc(&case.name),
                case.seconds
            );
            if case.failure.is_none() && case.log.is_empty() {
                out.push_str(&format!("{head}/>\n"));
                continue;
            }
            out.push_str(&format!("{head}>\n"));
            if let Some(why) = &case.failure {
                out.push_str(&format!("      <failure message=\"{}\"/>\n", esc(why)));
            }
            if !case.log.is_empty() {
                out.push_str(&format!(
                    "      <system-out>{}</system-out>\n",
                    esc(&case.log.join("\n"))
                ));
            }
            out.push_str("    </testcase>\n");
        }
        out.push_str("  </testsuite>\n");
    }
    out.push_str("</testsuites>\n");
    out
}

#[cfg(test)]
mod junit_tests {
    use super::*;

    #[test]
    fn junit_groups_cases_by_feature() {
        let case = |feature: &str, name: &str, failure: Option<&str>| JunitCase {
            feature: feature.into(),
            name: name.into(),
            seconds: 1.5,
            failure: failure.map(str::to_string),
            ..Default::default()
        };
        let xml = junit_xml(&[
            case("Login", "Open <page> #1", None),
            case("Cart", "Empty", Some("step 2: text \"x\" — not visible")),
            case("Login", "Out", None),
        ]);
        assert!(
            xml.contains("<testsuites name=\"waru\" tests=\"3\" failures=\"1\" time=\"4.500\">")
        );
        assert!(
            xml.find("name=\"Login\" tests=\"2\"").unwrap() < xml.find("name=\"Cart\"").unwrap()
        );
        assert!(xml.contains("name=\"Open &lt;page&gt; #1\" time=\"1.500\"/>"));
        assert!(xml.contains("<failure message=\"step 2: text &quot;x&quot; — not visible\"/>"));
        let xml = junit_xml(&[JunitCase {
            log: vec!["✓ 1. a — ok (0.1s)".into(), "✗ 2. text \"<b>\" — no".into()],
            ..case("Cart", "Empty", Some("step 2"))
        }]);
        assert!(xml.contains(
            "<failure message=\"step 2\"/>\n      <system-out>✓ 1. a — ok (0.1s)\n✗ 2. text &quot;&lt;b&gt;&quot; — no</system-out>\n    </testcase>"
        ), "{xml}");
    }
}
