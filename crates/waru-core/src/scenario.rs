//! Platform-neutral scenarios in the QA Gherkin standard (`.feature`).
//!
//! A scenario is a list of [`Step`]s. Every step has exactly one sentence in the
//! step vocabulary ([`Step::sentence`]) and every sentence in the vocabulary parses
//! back to the same step ([`Step::parse`]). Recordings are turned into steps
//! ([`Scenario::from_session`]); the saved `.feature` file, possibly edited by QA,
//! is parsed back and replayed by [`crate::replay`] on any platform driver.
//!
//! Elements are found only by what a user or a screen reader perceives: the text on
//! screen (`text "…"`) or the accessibility label (`"…"`: Android content-desc, web
//! aria-label, iOS accessibilityLabel). Platform ids live in the `apps` bindings of
//! `scenario.json`, never in the readable steps.
use crate::session::{ElementCandidate, ManualSession, RecordedAction};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path, sync::LazyLock};

pub use crate::lang::Lang;
/// A scenario recording's feature file, next to `session.json`.
pub const RECORDING_FEATURE: &str = "scenario.feature";
use crate::gherkin::{
    self, Document, ErrorKind, Examples, ScenarioKind, StepArgument, StepKeyword, StepNode,
    TableRow,
};

/// How a quoted value identifies an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    /// `teks "v"`: visible text equals v. Many UI frameworks expose
    /// visible text only as the accessibility label (several texts joined by line
    /// breaks), so a label equal to v, or with a line equal to v, matches too.
    Text,
    /// `elemen yang mengandung teks "v"`: visible text (or label) contains v.
    TextContains,
    /// `"v"`: accessibility label equals v.
    Label,
    /// `elemen yang mengandung "v"`: accessibility label contains v.
    LabelContains,
    /// `tab "v"`: a tab named v. Some frameworks write a tab's label as its name lines
    /// plus a position line (`Explore` / `Tab 2 dari 4`); one of the name lines
    /// equals v. Elsewhere a tab is found by its visible text.
    Tab,
}

/// A tab's role line in an accessibility label: `Tab 2 dari 4`, `Tab 2 of 4`.
fn is_tab_line(line: &str) -> bool {
    static TAB: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?i:tab) \d+ (?:dari|of) \d+$").unwrap());
    TAB.is_match(line.trim())
}
/// For a tab's accessibility label, its name (first line that is not the role
/// line); `None` when the label does not describe a tab.
pub fn tab_name(label: &str) -> Option<&str> {
    if !label.lines().any(is_tab_line) {
        return None;
    }
    label
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !is_tab_line(l))
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selector {
    pub by: Match,
    pub value: String,
}
impl Selector {
    pub fn text(value: impl Into<String>) -> Self {
        Self {
            by: Match::Text,
            value: value.into(),
        }
    }
    pub fn label(value: impl Into<String>) -> Self {
        Self {
            by: Match::Label,
            value: value.into(),
        }
    }
    /// The element as written in English steps (`text "Login"`).
    pub fn phrase(&self) -> String {
        self.phrase_in(Lang::EN)
    }
    pub fn phrase_in(&self, lang: Lang) -> String {
        lang.phrase(self)
    }
    /// Whether an element with this visible text and accessibility label matches.
    pub fn matches(&self, text: &str, label: &str) -> bool {
        self.rank(text, label).is_some()
    }
    /// How well an element matches: 0 is exact (its text, or all the visible
    /// text in its label), 1 is one line of a multi-line label. `None` when it
    /// does not match.
    pub fn rank(&self, text: &str, label: &str) -> Option<u8> {
        let v = self.value.as_str();
        let exact = |hit: bool| hit.then_some(0);
        // A merged tab label reads `Explore` / `Explore` / `Tab 2 dari 4`: its visible text is
        // just "Explore", unlike a grid item `Explore` / `Shops` that only starts with it.
        let mut visible = label
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !is_tab_line(l));
        let only_v = visible.next() == Some(v) && visible.all(|l| l == v);
        match self.by {
            Match::Text if text == v || label == v || only_v => Some(0),
            Match::Text => label
                .lines()
                .any(|l| l.trim() == v && !is_tab_line(l))
                .then_some(1),
            Match::TextContains => exact(text.contains(v) || label.contains(v)),
            _ => exact(self.matches_label(text, label)),
        }
    }
    fn matches_label(&self, text: &str, label: &str) -> bool {
        let v = self.value.as_str();
        match self.by {
            Match::Text | Match::TextContains => false,
            Match::Label => label == v,
            Match::LabelContains => label.contains(v),
            Match::Tab => {
                text == v
                    || (label.lines().any(is_tab_line) && label.lines().any(|l| l.trim() == v))
            }
        }
    }
    /// Readable selector for a recorded element, always by what the user sees:
    /// `teks "…"` from its visible text, or from its accessibility label when the
    /// framework exposes the text only there. A multi-line label is named
    /// by its unique line, a tab by its name. `None` when there is nothing to read.
    pub fn from_candidate(c: &ElementCandidate) -> Option<Self> {
        let quotable = |s: &&String| !s.is_empty() && !s.contains(['"', '\n', '\r']);
        let text = c.text.as_ref().filter(quotable);
        let label = c.description.as_ref().filter(quotable);
        let name = match (text, label) {
            (Some(t), _) if c.unique_text => t.clone(),
            (_, Some(l)) if c.unique_description => l.clone(),
            (Some(t), _) => t.clone(),
            (None, Some(l)) => l.clone(),
            (None, None) => {
                // A tab by its name, even when another tab shares it.
                let tab = c
                    .tab_name
                    .clone()
                    .or_else(|| {
                        c.description
                            .as_deref()
                            .and_then(tab_name)
                            .map(str::to_string)
                    })
                    .filter(|n| !n.contains('"'));
                // The position line (`Tab 2 dari 4`) is read out, not shown.
                let line = c.label_line.clone().filter(|l| !is_tab_line(l));
                if let Some(line) = tab.or(line) {
                    line
                } else {
                    // Older recordings without `label_line`: a line that may repeat.
                    let line = c.description.as_deref().and_then(|d| {
                        d.lines()
                            .map(str::trim)
                            .find(|l| !l.is_empty() && !l.contains('"') && !is_tab_line(l))
                    })?;
                    return Some(Self {
                        by: Match::TextContains,
                        value: line.to_string(),
                    });
                }
            }
        };
        Some(Self::text(name))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}
impl Direction {
    pub fn opposite(self) -> Self {
        match self {
            Self::Up => Self::Down,
            Self::Down => Self::Up,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
    /// Direction the finger moved.
    pub fn of(from: (i32, i32), to: (i32, i32)) -> Self {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        match (dy.abs() >= dx.abs(), dy < 0, dx < 0) {
            (true, true, _) => Self::Up,
            (true, false, _) => Self::Down,
            (false, _, true) => Self::Left,
            (false, _, false) => Self::Right,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Step {
    /// Start the app from a clean state. Precondition (`Diasumsikan`).
    OpenApp {
        app: String,
    },
    Tap {
        target: Selector,
    },
    LongPress {
        target: Selector,
    },
    /// Swipe until the element is visible (taps never scroll by themselves):
    /// `pengguna swipe ke "atas" pada teks "A" untuk mencari teks "X"`. The finger
    /// moves in `direction`, on the area that holds `anchor` (an element visible
    /// before the first swipe). Files written before both existed say
    /// `pengguna scroll sampai menemukan …` and leave them `None`.
    ScrollTo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<Direction>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        anchor: Option<Selector>,
        target: Selector,
    },
    /// Finger movement across the screen.
    Swipe {
        direction: Direction,
    },
    /// Tap the field, then type. A value written as `<NAME>` is read from the
    /// `WARU_NAME` environment variable at replay (used for passwords).
    EnterText {
        target: Option<Selector>,
        value: String,
    },
    PressBack,
    PressHome,
    /// Expected result (`Maka`).
    Visible {
        target: Selector,
    },
    /// Position as a fraction of the screen; only when the element had no text or label.
    TapPoint {
        x: f32,
        y: f32,
    },
    /// A popup that may or may not show here (login prompt, promo):
    /// `pengguna tap teks "Tutup" jika teks "Masuk dulu" muncul`. When `trigger`
    /// shows within the element wait, `then` (`Tap`, `TapPoint` or `PressBack`)
    /// closes it; otherwise the step is skipped. The replay also closes it if it
    /// shows later in the scenario.
    Optional {
        trigger: Selector,
        then: Box<Step>,
    },
    /// A sentence outside the vocabulary; replay stops here.
    Unsupported {
        sentence: String,
    },
}

impl Step {
    /// The step's English sentence, without its Gherkin keyword.
    pub fn sentence(&self) -> String {
        self.sentence_in(Lang::EN)
    }
    /// The step's sentence in `lang`, without its Gherkin keyword.
    pub fn sentence_in(&self, lang: Lang) -> String {
        lang.sentence(self)
    }
    /// Parses a sentence in any language (keyword already removed). Unknown
    /// sentences become [`Step::Unsupported`] instead of guessing.
    pub fn parse(sentence: &str) -> Self {
        let sentence = sentence.trim();
        crate::lang::parse_step(sentence).unwrap_or_else(|| Self::Unsupported {
            sentence: sentence.into(),
        })
    }
    fn is_precondition(&self) -> bool {
        matches!(self, Self::OpenApp { .. })
    }
    fn is_outcome(&self) -> bool {
        matches!(self, Self::Visible { .. })
    }
    fn review_note(&self, lang: Lang) -> Option<&'static str> {
        Some(lang.msg(match self {
            Self::TapPoint { .. } => "review_tap_point",
            Self::Swipe { .. } => "review_swipe",
            Self::ScrollTo {
                direction: Some(_),
                anchor: None,
                ..
            } => "review_swipe_anchor",
            Self::Unsupported { .. } => "review_unsupported",
            _ => return None,
        }))
    }
}

/// Platform ids of an app named in `pengguna membuka aplikasi "…"`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppBinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ios: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    pub schema_version: u32,
    pub feature: String,
    /// Free text under `Fitur:` (acceptance criteria), one entry per line.
    #[serde(default)]
    pub description: Vec<String>,
    pub title: String,
    pub steps: Vec<Step>,
    /// App name as the user sees it → platform ids.
    #[serde(default)]
    pub apps: BTreeMap<String, AppBinding>,
    /// Popups handled whenever they appear (`Background:` / `Latar:`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub popups: Vec<PopupRule>,
    /// How many of `steps` come from the feature's `Background:`; they run
    /// first, before the scenario's own steps.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub background: usize,
}
fn is_zero(n: &usize) -> bool {
    *n == 0
}
impl Scenario {
    /// The scenario's own steps, after those from `Background:`.
    pub fn own_steps(&self) -> &[Step] {
        &self.steps[self.background.min(self.steps.len())..]
    }
    /// What a run of this scenario depends on: its steps, popup rules and app
    /// ids (not its titles). Stored with each run, so a later edit shows the
    /// run as outdated. Stable across builds (FNV-1a, 64 bit), and the same in
    /// every language: steps are fed as their English sentences.
    pub fn fingerprint(&self) -> String {
        self.fingerprint_in(Lang::EN)
    }
    /// The fingerprint runs stored before English became the base language.
    pub fn legacy_fingerprint(&self) -> String {
        self.fingerprint_in(Lang::ID)
    }
    fn fingerprint_in(&self, lang: Lang) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |text: &str| {
            for byte in text.bytes().chain([0u8]) {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        };
        for step in &self.steps {
            feed(&step.sentence_in(lang));
        }
        feed("--popups");
        for rule in &self.popups {
            feed(&rule.sentence_in(lang));
        }
        feed("--apps");
        for (name, binding) in &self.apps {
            feed(name);
            for id in [&binding.android, &binding.ios, &binding.web] {
                feed(id.as_deref().unwrap_or(""));
            }
        }
        format!("{hash:016x}")
    }
}

/// A popup that may appear at any moment (login prompt, rating dialog, promo):
/// whenever `trigger` is visible, the runner performs `action` and carries on.
/// Written under `Background:` as `whenever <trigger> appears, <action>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PopupRule {
    pub trigger: Selector,
    /// `Tap`, `TapPoint` or `PressBack`.
    pub action: Step,
}
impl PopupRule {
    /// The rule's English sentence.
    pub fn sentence(&self) -> String {
        self.sentence_in(Lang::EN)
    }
    pub fn sentence_in(&self, lang: Lang) -> String {
        lang.popup_sentence(&self.trigger, &self.action)
    }
    /// Parses the sentence (any language) without its Gherkin keyword.
    pub fn parse(sentence: &str) -> Option<Self> {
        let (trigger, action) = crate::lang::parse_popup(sentence.trim())?;
        Some(Self { trigger, action })
    }
}

fn is_launcher(package: &str) -> bool {
    package.contains("launcher") || package == "com.miui.home"
}
fn package_of(c: &ElementCandidate) -> Option<String> {
    c.package.clone().or_else(|| {
        c.resource_id
            .as_deref()
            .and_then(|id| id.split_once(":id/"))
            .map(|(p, _)| p.to_string())
    })
}
pub(crate) fn single_line(value: &str) -> String {
    value.replace(['\n', '\r'], " ")
}

/// A scenario as editable rows: each popup rule and step is the sentence the user
/// typed, without its Gherkin keyword (keywords follow from the step kind).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureDraft {
    pub feature: String,
    pub description: Vec<String>,
    pub title: String,
    /// `Background:` rows: popup rules and steps shared by every scenario.
    pub background: Vec<String>,
    pub steps: Vec<String>,
    /// The language rows are written in: English in files, the chosen
    /// language in the editor. Every language is read.
    pub lang: Lang,
    /// What the scenario holds besides its title and sentences.
    pub extra: ScenarioExtra,
    /// Doc string or data table of each background row, by index (see
    /// [`ScenarioExtra::arguments`]).
    pub background_arguments: Vec<Option<StepArgument>>,
}
/// What a scenario holds besides its title and step sentences, kept as read so
/// that saving loses nothing. The runner does not use it yet: a step with an
/// argument or an example value stops the run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScenarioExtra {
    /// The keyword it was written with (`Scenario`, `Example`, `Scenario Outline`).
    pub kind: ScenarioKind,
    /// Free text below the scenario title.
    pub description: Vec<String>,
    /// Doc string or data table of each step, by index. A shorter list means
    /// none for the steps past its end; see [`crate::gherkin::insert_argument`].
    pub arguments: Vec<Option<StepArgument>>,
    pub examples: Vec<Examples>,
}
impl ScenarioExtra {
    pub fn argument(&self, step: usize) -> Option<&StepArgument> {
        self.arguments.get(step).and_then(Option::as_ref)
    }
    pub fn is_outline(&self) -> bool {
        self.kind == ScenarioKind::Outline || !self.examples.is_empty()
    }
    /// Whether `sentence` holds an example value (`<name>`) of this outline.
    /// `<INPUT_1>` and other names without a column stay literal, except in an
    /// outline without examples, where any `<name>` counts.
    pub fn uses_example_value(&self, sentence: &str) -> bool {
        if !self.is_outline() {
            return false;
        }
        placeholders(sentence).any(|name| {
            if self.examples.is_empty() {
                !is_secret(name)
            } else {
                self.is_column(name)
            }
        })
    }
    /// Turns a scenario into an outline, with an Examples table to fill in
    /// (one `value` column, one empty row) if it has none.
    pub fn make_outline(&mut self) {
        self.kind = ScenarioKind::Outline;
        if self.examples.is_empty() {
            self.examples.push(Examples {
                table: vec![
                    TableRow::new(vec!["value".into()]),
                    TableRow::new(vec![String::new()]),
                ],
                ..Examples::default()
            });
        }
    }
    /// Whether some `Examples` table has a column `name`.
    pub fn is_column(&self, name: &str) -> bool {
        self.examples
            .iter()
            .any(|e| e.header().iter().any(|h| h == name))
    }
    /// One entry per example row of the outline, in file order; empty for a
    /// plain scenario. Rows with a cell count other than their header's are
    /// left out (the lint reports them).
    pub fn rows(&self) -> Vec<ExampleRow> {
        let mut rows: Vec<ExampleRow> = vec![];
        if !self.is_outline() {
            return rows;
        }
        for (e, examples) in self.examples.iter().enumerate() {
            let header = examples.header();
            for (n, row) in examples.table.iter().skip(1).enumerate() {
                if row.cells.len() != header.len() {
                    continue;
                }
                let values: Vec<(String, String)> = header
                    .iter()
                    .cloned()
                    .zip(row.cells.iter().cloned())
                    .collect();
                let mut key = row_key(&values);
                let base = key.clone();
                let mut copy = 1;
                while rows.iter().any(|r| r.key == key) {
                    copy += 1;
                    key = format!("{base}-{copy}");
                }
                rows.push(ExampleRow {
                    key,
                    tags: examples.tags.clone(),
                    examples: e,
                    number: n + 1,
                    name: examples.name.trim().to_string(),
                    values,
                    line: row.line.0,
                });
            }
        }
        rows
    }
}
/// One row of an outline's `Examples`: the values its steps are run with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExampleRow {
    /// Stable id: a hash of the row's column names and values, so reordering
    /// rows keeps their run history. Runs are stored under it.
    pub key: String,
    /// Tags above its `Examples:` table.
    pub tags: Vec<String>,
    /// Which `Examples` table of the outline, by index.
    pub examples: usize,
    /// 1-based row number within its table.
    pub number: usize,
    /// The table's name (`Examples: Wrong password`), may be empty.
    pub name: String,
    /// Column name → value, in column order.
    pub values: Vec<(String, String)>,
    /// Line in the file (1-based; 0 when not read from a file).
    pub line: usize,
}
impl ExampleRow {
    /// `Login — Wrong password #2`, with example values put into `title`.
    pub fn title(&self, title: &str) -> String {
        let title = substitute(title.trim(), &self.values);
        if self.name.is_empty() {
            format!("{title} #{}", self.number)
        } else {
            format!("{title} — {}", self.heading())
        }
    }
    /// `Wrong password #2`, or `#2` for a table without a name.
    pub fn heading(&self) -> String {
        if self.name.is_empty() {
            format!("#{}", self.number)
        } else {
            format!("{} #{}", substitute(&self.name, &self.values), self.number)
        }
    }
    /// `email=a@b.c, password=secret`, for lists.
    pub fn label(&self) -> String {
        self.values
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}
/// The names in `<name>` placeholders of `text`, in order.
pub fn placeholders(text: &str) -> impl Iterator<Item = &str> {
    static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<([^<>]+)>").unwrap());
    PLACEHOLDER
        .captures_iter(text)
        .map(|c| c.get(1).map_or("", |m| m.as_str()))
}
/// `<INPUT_1>` and the like: secrets read from the environment at run time,
/// never example values.
pub fn is_secret(name: &str) -> bool {
    name.strip_prefix("INPUT_")
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}
/// `text` with each `<column>` of `values` replaced by its value; other
/// placeholders stay as written.
pub fn substitute(text: &str, values: &[(String, String)]) -> String {
    // One pass: a value holding `<other>` is not replaced again.
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let Some(len) = rest[start + 1..].find(['<', '>']) else {
            break;
        };
        let end = start + 1 + len;
        let name = &rest[start + 1..end];
        let value = (rest.as_bytes()[end] == b'>')
            .then(|| values.iter().find(|(n, _)| n == name))
            .flatten();
        match value {
            Some((_, value)) => {
                out.push_str(&rest[..start]);
                out.push_str(value);
                rest = &rest[end + 1..];
            }
            None => {
                out.push_str(&rest[..end]);
                rest = &rest[end..];
            }
        }
    }
    out.push_str(rest);
    out
}
/// `text` with each `<old>` written as `<new>`, for a renamed column.
pub fn rename_placeholder(text: &str, old: &str, new: &str) -> String {
    substitute(text, &[(old.to_string(), format!("<{new}>"))])
}
fn row_key(values: &[(String, String)]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (name, value) in values {
        for byte in name.bytes().chain([0]).chain(value.bytes()).chain([0]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{:012x}", hash >> 16)
}
/// How a draft row reads for the runner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowCheck {
    Ok {
        keyword: &'static str,
    },
    Problem {
        keyword: &'static str,
        message: &'static str,
    },
}
impl RowCheck {
    pub fn keyword(&self) -> &'static str {
        match self {
            Self::Ok { keyword } | Self::Problem { keyword, .. } => keyword,
        }
    }
}
/// A step sentence in `lang`; a sentence no language knows is kept as written.
pub fn translate_step(sentence: &str, lang: Lang) -> String {
    match Step::parse(sentence) {
        Step::Unsupported { .. } => sentence.trim().to_string(),
        step => step.sentence_in(lang),
    }
}
/// A popup rule sentence in `lang`; an unknown one is kept as written.
pub fn translate_popup(sentence: &str, lang: Lang) -> String {
    PopupRule::parse(sentence).map_or_else(|| sentence.trim().to_string(), |r| r.sentence_in(lang))
}
/// A `Background:` row in `lang`: a popup rule, else a step sentence.
pub fn translate_background(sentence: &str, lang: Lang) -> String {
    match PopupRule::parse(sentence) {
        Some(rule) => rule.sentence_in(lang),
        None => translate_step(sentence, lang),
    }
}
impl FeatureDraft {
    /// The same draft with its rows in `lang` (English to save it).
    pub fn translated(&self, lang: Lang) -> Self {
        Self {
            background: self
                .background
                .iter()
                .map(|s| translate_background(s, lang))
                .collect(),
            steps: self.steps.iter().map(|s| translate_step(s, lang)).collect(),
            lang,
            ..self.clone()
        }
    }
    /// Reads the first scenario of a feature file (any language), keeping
    /// unrecognised sentences.
    pub fn parse(text: &str) -> Self {
        let mut draft = Self {
            lang: Lang::detect(text),
            ..Self::default()
        };
        let Some(feature) = gherkin::parse(text).document.feature else {
            return draft;
        };
        draft.feature = feature.name.clone();
        draft.description = non_empty(&feature.description);
        if let Some(background) = &feature.background {
            draft.background = background.steps.iter().map(|s| s.text.clone()).collect();
            draft.background_arguments = arguments(&background.steps);
        }
        if let Some((_, scenario)) = feature.all_scenarios().next() {
            draft.title = scenario.name.clone();
            draft.steps = scenario.steps.iter().map(|s| s.text.clone()).collect();
            draft.extra = ScenarioExtra::of(scenario);
        }
        draft
    }
    /// The keyword and any problem for each `Background:` row: a popup rule,
    /// or a step run before every scenario.
    pub fn check_background(&self) -> Vec<RowCheck> {
        let k = self.lang.keywords();
        self.background
            .iter()
            .zip(background_keywords(&self.background))
            .enumerate()
            .map(|(i, (s, keyword))| {
                let keyword = k.step(keyword);
                let argument = self
                    .background_arguments
                    .get(i)
                    .is_some_and(Option::is_some);
                match background_problem(s, argument) {
                    None => RowCheck::Ok { keyword },
                    Some(key) => RowCheck::Problem {
                        keyword,
                        message: self.lang.msg(key),
                    },
                }
            })
            .collect()
    }
    /// The keyword and any problem for each step.
    pub fn check_steps(&self) -> Vec<RowCheck> {
        let k = self.lang.keywords();
        self.steps
            .iter()
            .zip(step_keywords(&self.steps))
            .enumerate()
            .map(|(i, (s, keyword))| {
                let keyword = k.step(keyword);
                let message = if s.trim().is_empty() {
                    "empty_step"
                } else if self.extra.argument(i).is_some() {
                    "argument_not_run"
                } else if let Some(key) = outline_problem(&self.extra, s) {
                    key
                } else if self.extra.uses_example_value(s) {
                    return RowCheck::Ok { keyword };
                } else if let Step::Unsupported { .. } = Step::parse(s) {
                    "sentence_not_recognised"
                } else {
                    return RowCheck::Ok { keyword };
                };
                RowCheck::Problem {
                    keyword,
                    message: self.lang.msg(message),
                }
            })
            .collect()
    }
    /// Problems that stop the draft from being saved as a runnable scenario.
    pub fn blocking_problem(&self) -> Option<&'static str> {
        if self.title.trim().is_empty() {
            Some(self.lang.msg("title_required"))
        } else if self.steps.iter().all(|s| s.trim().is_empty()) {
            Some(self.lang.msg("no_steps"))
        } else {
            None
        }
    }
    /// The feature text, with keywords and review notes like a recorded file.
    pub fn compose(&self) -> String {
        let lang = self.lang;
        Document {
            language: Some(lang),
            feature: Some(gherkin::Feature {
                comments: vec![lang.msg("file_recorded").into()],
                name: self.feature.clone(),
                description: escaped_description(&self.description),
                background: background_node(
                    &self.background,
                    &self.background_arguments,
                    String::new(),
                    vec![],
                    lang,
                ),
                scenarios: vec![scenario_node(
                    self.title.clone(),
                    vec![],
                    &self.steps,
                    &self.extra,
                    lang,
                )],
                ..gherkin::Feature::default()
            }),
            comments: vec![],
        }
        .compose(lang)
    }
}
impl ScenarioExtra {
    /// What `scenario` holds besides its title and sentences.
    pub(crate) fn of(scenario: &gherkin::Scenario) -> Self {
        Self {
            kind: scenario.kind,
            description: scenario.description.clone(),
            arguments: arguments(&scenario.steps),
            examples: scenario.examples.clone(),
        }
    }
}
/// What stops an outline step from running: a `<name>` with no column, no
/// example rows at all, or a row whose values do not make a known step.
/// `None` for a step without example values, or a plain scenario.
fn outline_problem(extra: &ScenarioExtra, step: &str) -> Option<&'static str> {
    if !extra.is_outline() {
        return None;
    }
    let names: Vec<&str> = placeholders(step).filter(|n| !is_secret(n)).collect();
    if names.is_empty() {
        return None;
    }
    if extra.examples.is_empty() {
        return Some("outline_without_examples");
    }
    if names.iter().any(|n| !extra.is_column(n)) {
        return Some("placeholder_without_column");
    }
    extra
        .rows()
        .iter()
        .any(|row| {
            matches!(
                Step::parse(&substitute(step, &row.values)),
                Step::Unsupported { .. }
            )
        })
        .then_some("example_row_not_recognised")
}
/// Lint of an outline's `Examples`: per line, columns named like a secret,
/// columns no step uses, and rows that make an unknown step.
fn examples_problems(
    scenario: &gherkin::Scenario,
    extra: &ScenarioExtra,
) -> Vec<(usize, &'static str)> {
    let mut problems = vec![];
    if !extra.is_outline() {
        return problems;
    }
    if extra.examples.is_empty() {
        problems.push((scenario.line.0, "outline_without_examples"));
        return problems;
    }
    let used: Vec<String> = scenario
        .steps
        .iter()
        .flat_map(|s| {
            let argument = match &s.argument {
                Some(StepArgument::DocString { content, .. }) => content.clone(),
                Some(StepArgument::DataTable(rows)) => rows
                    .iter()
                    .flat_map(|r| r.cells.iter().cloned())
                    .collect::<Vec<_>>()
                    .join(" "),
                None => String::new(),
            };
            placeholders(&s.text)
                .chain(placeholders(&argument))
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .chain(placeholders(&scenario.name).map(str::to_string))
        .collect();
    for examples in &extra.examples {
        let line = examples.table.first().map_or(examples.line.0, |r| r.line.0);
        if examples.table.len() < 2 {
            problems.push((line, "examples_without_rows"));
        }
        for column in examples.header() {
            if is_secret(column) {
                problems.push((line, "column_named_input"));
            } else if !used.contains(column) {
                problems.push((line, "column_not_used"));
            }
        }
    }
    let steps: Vec<&StepNode> = scenario
        .steps
        .iter()
        .filter(|s| s.keyword != StepKeyword::Missing && s.argument.is_none())
        .collect();
    for row in extra.rows() {
        if steps.iter().any(|s| {
            extra.uses_example_value(&s.text)
                && matches!(
                    Step::parse(&substitute(&s.text, &row.values)),
                    Step::Unsupported { .. }
                )
        }) {
            problems.push((row.line, "example_row_not_recognised"));
        }
    }
    problems
}
/// The arguments of `steps`, by index, without trailing `None`s.
pub(crate) fn arguments(steps: &[StepNode]) -> Vec<Option<StepArgument>> {
    let mut args: Vec<_> = steps.iter().map(|s| s.argument.clone()).collect();
    while args.last().is_some_and(Option::is_none) {
        args.pop();
    }
    args
}
pub(crate) fn non_empty(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}
/// Description lines under the feature title; a line that would read as a
/// keyword is written as a list item.
pub(crate) fn escaped_description(description: &[String]) -> Vec<String> {
    description
        .iter()
        .map(|l| crate::gherkin::escape_description(l))
        .filter(|l| !l.is_empty())
        .collect()
}
/// Keywords that follow from each step's kind: `Given` for preconditions,
/// `When` for actions, `Then` for expected results, `And` for each following
/// step of the same kind.
pub(crate) fn step_keywords(steps: &[String]) -> Vec<StepKeyword> {
    keywords(steps, false)
}
/// Keywords of `Background:` rows: a popup rule reads as a precondition.
pub(crate) fn background_keywords(rows: &[String]) -> Vec<StepKeyword> {
    keywords(rows, true)
}
/// Why a `Background:` row would not run as intended (a message key).
pub(crate) fn background_problem(row: &str, has_argument: bool) -> Option<&'static str> {
    if row.trim().is_empty() {
        return Some("empty_step");
    }
    if PopupRule::parse(row).is_some() {
        return None;
    }
    if has_argument {
        return Some("argument_not_run");
    }
    match Step::parse(row) {
        Step::Unsupported { .. } => Some("background_not_recognised"),
        step if step.is_outcome() => Some("background_outcome"),
        _ => None,
    }
}
fn keywords(steps: &[String], popup_rules_first: bool) -> Vec<StepKeyword> {
    let mut previous: Option<u8> = None;
    steps
        .iter()
        .map(|s| {
            let step = Step::parse(s);
            let kind =
                if step.is_precondition() || (popup_rules_first && PopupRule::parse(s).is_some()) {
                    0
                } else if step.is_outcome() {
                    2
                } else {
                    1
                };
            let keyword = match (previous == Some(kind), kind) {
                (true, _) => StepKeyword::And,
                (false, 0) => StepKeyword::Given,
                (false, 1) => StepKeyword::When,
                (false, _) => StepKeyword::Then,
            };
            previous = Some(kind);
            keyword
        })
        .collect()
}
/// The `Background:` block (and its name and description, if any).
pub(crate) fn background_node(
    rows: &[String],
    arguments: &[Option<StepArgument>],
    name: String,
    description: Vec<String>,
    lang: Lang,
) -> Option<gherkin::Background> {
    let kept: Vec<(usize, String)> = rows
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.trim().is_empty())
        .map(|(i, s)| (i, single_line(s.trim())))
        .collect();
    let sentences: Vec<String> = kept.iter().map(|(_, s)| s.clone()).collect();
    let steps: Vec<StepNode> = kept
        .iter()
        .zip(background_keywords(&sentences))
        .map(|((i, row), keyword)| StepNode {
            comments: match PopupRule::parse(row) {
                Some(_) => vec![],
                None => Step::parse(row)
                    .review_note(lang)
                    .map(|note| vec![note.to_string()])
                    .unwrap_or_default(),
            },
            keyword,
            text: row.clone(),
            argument: arguments.get(*i).cloned().flatten(),
            ..StepNode::default()
        })
        .collect();
    if steps.is_empty() && name.is_empty() && description.is_empty() {
        return None;
    }
    let has_popup_rules = sentences.iter().any(|s| PopupRule::parse(s).is_some());
    Some(gherkin::Background {
        comments: if has_popup_rules {
            vec![lang.msg("popups_comment").into()]
        } else {
            vec![]
        },
        name,
        description,
        steps,
        ..gherkin::Background::default()
    })
}
/// A scenario with its steps' keywords and review notes.
pub(crate) fn scenario_node(
    title: String,
    tags: Vec<String>,
    steps: &[String],
    extra: &ScenarioExtra,
    lang: Lang,
) -> gherkin::Scenario {
    let kept: Vec<(usize, String)> = steps
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.trim().is_empty())
        .map(|(i, s)| (i, single_line(s.trim())))
        .collect();
    let sentences: Vec<String> = kept.iter().map(|(_, s)| s.clone()).collect();
    let steps = kept
        .iter()
        .zip(step_keywords(&sentences))
        .map(|((i, sentence), keyword)| StepNode {
            comments: Step::parse(sentence)
                .review_note(lang)
                .filter(|_| !extra.uses_example_value(sentence))
                .map(|note| vec![note.to_string()])
                .unwrap_or_default(),
            keyword,
            text: sentence.clone(),
            argument: extra.argument(*i).cloned(),
            ..StepNode::default()
        })
        .collect();
    gherkin::Scenario {
        tags,
        kind: extra.kind,
        name: title,
        description: extra.description.clone(),
        steps,
        examples: extra.examples.clone(),
        ..gherkin::Scenario::default()
    }
}
/// One problem found by [`Scenario::check_feature`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureProblem {
    /// 1-based line number; 0 for the whole file.
    pub line: usize,
    /// The lint key, as in the language pack's `[lint]` (`no_steps`, …).
    pub key: &'static str,
    pub message: String,
}
impl FeatureProblem {
    /// A warning does not stop a run: the scenario still runs as written
    /// (a draft without steps, a column no step uses, an empty table, or the
    /// second scenario of a recording).
    pub fn is_warning(&self) -> bool {
        matches!(
            self.key,
            "no_steps" | "column_not_used" | "examples_without_rows" | "only_first_scenario"
        )
    }
}

/// The lint behind [`Scenario::check_feature`] (`every` false: only the
/// first scenario runs) and [`Scenario::check_project_feature`] (`every`).
fn lint(text: &str, every: bool) -> Vec<FeatureProblem> {
    let lang = Lang::detect(text);
    let parsed = gherkin::parse(text);
    let mut problems: Vec<(usize, &'static str)> = Vec::new();
    let feature = parsed.document.feature.as_ref();
    for error in &parsed.errors {
        let key = match error.kind {
            ErrorKind::TextBeforeFeature => "text_before_feature",
            ErrorKind::NotAStep | ErrorKind::LooksLikeStep => "not_a_step",
            ErrorKind::SecondFeature => "second_feature",
            ErrorKind::BackgroundAfterScenario => "background_after_scenario",
            ErrorKind::ExamplesOutsideScenario => "examples_outside_scenario",
            ErrorKind::UnclosedDocString => "doc_string_unclosed",
            ErrorKind::RaggedTable => "ragged_table",
        };
        problems.push((error.line, key));
    }
    let mut whole = Vec::new();
    if let Some(feature) = feature {
        if let Some(background) = &feature.background {
            for step in background
                .steps
                .iter()
                .filter(|s| s.keyword != StepKeyword::Missing)
            {
                if let Some(key) = background_problem(&step.text, step.argument.is_some()) {
                    problems.push((step.line.0, key));
                }
            }
        }
        let mut scenarios = feature.all_scenarios().peekable();
        if scenarios.peek().is_none() {
            whole.push("no_scenario_line");
        }
        while let Some((_, first)) = scenarios.next() {
            {
                let extra = ScenarioExtra::of(first);
                problems.extend(examples_problems(first, &extra));
                let mut steps = 0;
                for step in first
                    .steps
                    .iter()
                    .filter(|s| s.keyword != StepKeyword::Missing)
                {
                    steps += 1;
                    if step.argument.is_some() {
                        problems.push((step.line.0, "argument_not_run"));
                    } else if let Some(
                        key @ ("placeholder_without_column" | "outline_without_examples"),
                    ) = outline_problem(&extra, &step.text)
                    {
                        // Rows that make an unknown step are marked on the row.
                        if key == "placeholder_without_column" {
                            problems.push((step.line.0, key));
                        }
                    } else if extra.uses_example_value(&step.text) {
                    } else if let Step::Unsupported { .. } = Step::parse(&step.text) {
                        problems.push((step.line.0, "sentence_not_recognised"));
                    }
                }
                if steps == 0 {
                    if every {
                        problems.push((first.line.0, "no_steps"));
                    } else {
                        whole.push("no_steps");
                    }
                }
            }
            if !every {
                if let Some((_, second)) = scenarios.next() {
                    problems.push((second.line.0, "only_first_scenario"));
                }
                break;
            }
        }
    } else {
        whole.push("no_scenario_line");
    }
    problems.sort_by_key(|(line, _)| *line);
    problems
        .into_iter()
        .chain(whole.into_iter().map(|key| (0, key)))
        .map(|(line, key)| FeatureProblem {
            line,
            key,
            message: lang.msg(key).into(),
        })
        .collect()
}

impl Scenario {
    /// Turns a recording into readable steps:
    /// - a tap on a launcher icon becomes `membuka aplikasi "<icon text>"`, bound to
    ///   the package of the screen that opened;
    /// - swipes followed by an action on a named element become one `scroll sampai
    ///   menemukan` that element; swipes on the launcher or at the end are dropped;
    /// - elements are named by visible text or accessibility label only.
    pub fn from_session(session: &ManualSession) -> Self {
        enum Item {
            Step(Step),
            Swipe {
                launcher: bool,
                direction: Direction,
                /// What the finger started on.
                anchor: Option<Selector>,
            },
        }
        let mut items = Vec::new();
        let mut apps = BTreeMap::new();
        let mut pending_popup: Option<Selector> = None;
        let mut binding: Option<String> = None;
        let screen = session.screen.or_else(|| {
            // Older sessions: the largest element seen spans the screen.
            let max = session
                .events
                .iter()
                .filter_map(|e| e.target.as_ref()?.bounds)
                .fold((0., 0.), |(w, h): (f32, f32), b| {
                    (w.max(b.right), h.max(b.bottom))
                });
            (max.0 > 0. && max.1 > 0.).then_some((max.0 as u32, max.1 as u32))
        });
        let point = |x: i32, y: i32| {
            screen.map(|(w, h)| Step::TapPoint {
                x: x as f32 / w as f32,
                y: y as f32 / h as f32,
            })
        };
        for event in &session.events {
            if event.dispatch == "failed" {
                continue;
            }
            let target = event.target.as_ref();
            let package = target.and_then(package_of);
            if let (Some(app), Some(package)) = (&binding, &package)
                && !is_launcher(package)
            {
                apps.entry(app.clone())
                    .or_insert_with(AppBinding::default)
                    .android = Some(package.clone());
                binding = None;
            }
            let selector = target.and_then(Selector::from_candidate);
            let step = match &event.action {
                RecordedAction::Tap { x, y } => {
                    if package.as_deref().is_some_and(is_launcher)
                        && let Some(Selector {
                            by: Match::Text | Match::Label,
                            value,
                        }) = &selector
                    {
                        binding = Some(value.clone());
                        Some(Step::OpenApp { app: value.clone() })
                    } else {
                        selector
                            .map(|target| Step::Tap { target })
                            .or_else(|| point(*x, *y))
                    }
                }
                RecordedAction::LongPress { .. } => {
                    selector.map(|target| Step::LongPress { target })
                }
                RecordedAction::Swipe { from, to, .. } => {
                    items.push(Item::Swipe {
                        launcher: package.as_deref().is_some_and(is_launcher),
                        direction: Direction::of(*from, *to),
                        anchor: selector.clone(),
                    });
                    None
                }
                RecordedAction::EnterText { parameter, value } => Some(Step::EnterText {
                    target: selector,
                    value: value.clone().unwrap_or_else(|| format!("<{parameter}>")),
                }),
                RecordedAction::Key { key } if key == "GoBack" => Some(Step::PressBack),
                RecordedAction::Key { key } if key == "GoHome" => Some(Step::PressHome),
                RecordedAction::AssertVisible => selector.map(|target| Step::Visible { target }),
                RecordedAction::OpenApp { package, app } => {
                    let app_binding = apps.entry(app.clone()).or_insert_with(AppBinding::default);
                    if session.serial.starts_with("ios:") {
                        app_binding.ios = Some(package.clone());
                    } else {
                        app_binding.android = Some(package.clone());
                    }
                    binding = None;
                    Some(Step::OpenApp { app: app.clone() })
                }
                RecordedAction::PopupTrigger => {
                    pending_popup = selector;
                    None
                }
                _ => None,
            };
            // The action that closed a marked popup becomes an optional step there.
            let step = match step {
                Some(action @ (Step::Tap { .. } | Step::TapPoint { .. } | Step::PressBack))
                    if pending_popup.is_some() =>
                {
                    Some(Step::Optional {
                        trigger: pending_popup.take().unwrap(),
                        then: Box::new(action),
                    })
                }
                step => step,
            };
            if let Some(step) = step {
                items.push(Item::Step(step));
            }
        }
        let mut steps = Vec::new();
        let mut index = 0;
        while index < items.len() {
            let Item::Swipe { .. } = items[index] else {
                if let Item::Step(step) = &items[index] {
                    steps.push(step.clone());
                }
                index += 1;
                continue;
            };
            let end = items[index..]
                .iter()
                .position(|i| matches!(i, Item::Step(_)))
                .map_or(items.len(), |p| index + p);
            let launcher = items[index..end]
                .iter()
                .all(|i| matches!(i, Item::Swipe { launcher: true, .. }));
            match items.get(end) {
                None => {}
                Some(_) if launcher => {}
                Some(Item::Step(Step::OpenApp { .. })) => {}
                Some(Item::Step(
                    Step::Tap { target }
                    | Step::LongPress { target }
                    | Step::Visible { target }
                    | Step::EnterText {
                        target: Some(target),
                        ..
                    },
                )) => {
                    // One step for the whole run of swipes: the first swipe's
                    // direction, on what its finger started on.
                    let Item::Swipe {
                        direction, anchor, ..
                    } = &items[index]
                    else {
                        unreachable!("run starts with a swipe")
                    };
                    steps.push(Step::ScrollTo {
                        direction: Some(*direction),
                        anchor: anchor.clone().filter(|a| a != target),
                        target: target.clone(),
                    })
                }
                Some(_) => steps.extend(items[index..end].iter().filter_map(|i| match i {
                    Item::Swipe { direction, .. } => Some(Step::Swipe {
                        direction: *direction,
                    }),
                    Item::Step(_) => None,
                })),
            }
            index = end;
        }
        // The same expectation asserted repeatedly in a row is one step.
        steps.dedup_by(|a, b| a.is_outcome() && a == b);
        Self {
            schema_version: 1,
            feature: single_line(&session.title),
            description: session
                .acceptance_criteria
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(Into::into)
                .collect(),
            title: single_line(&session.title),
            steps,
            apps,
            popups: Vec::new(),
            background: 0,
        }
    }

    /// The scenario as a feature file, in English (the language on disk):
    /// `Given` for preconditions, `When` for the first action, `Then` for the
    /// first expected result, `And` for each following step of the same kind.
    pub fn gherkin(&self) -> String {
        self.gherkin_in(Lang::EN)
    }
    /// The scenario's feature text in `lang`, to read or copy.
    pub fn gherkin_in(&self, lang: Lang) -> String {
        let draft = FeatureDraft {
            feature: self.feature.clone(),
            description: self.description.clone(),
            title: self.title.clone(),
            background: self
                .popups
                .iter()
                .map(|r| r.sentence_in(lang))
                .chain(
                    self.steps[..self.background]
                        .iter()
                        .map(|s| s.sentence_in(lang)),
                )
                .collect(),
            steps: self
                .own_steps()
                .iter()
                .map(|s| s.sentence_in(lang))
                .collect(),
            lang,
            ..FeatureDraft::default()
        };
        let mut out = draft.compose();
        if self.own_steps().is_empty() {
            out.push_str(&format!("    # {}\n", lang.msg("no_steps_recorded")));
        } else if !self.own_steps().iter().any(Step::is_outcome) {
            out.push_str(&format!("    # {}\n", lang.msg("add_expected_result")));
        }
        out
    }

    /// Reads the first scenario of a feature file (any language). App bindings
    /// are not part of the readable file; merge them from `scenario.json`.
    /// A step with a doc string or data table, or with an example value of an
    /// outline, is kept as [`Step::Unsupported`]: the run stops there.
    pub fn parse_feature(text: &str) -> Self {
        let mut scenario = Self {
            schema_version: 1,
            feature: String::new(),
            description: vec![],
            title: String::new(),
            steps: vec![],
            apps: BTreeMap::new(),
            popups: vec![],
            background: 0,
        };
        let Some(feature) = gherkin::parse(text).document.feature else {
            return scenario;
        };
        scenario.feature = feature.name.clone();
        scenario.description = non_empty(&feature.description);
        let Some((_, first)) = feature.all_scenarios().next() else {
            return scenario;
        };
        let extra = ScenarioExtra::of(first);
        let runnable = |s: &StepNode, outline: bool| {
            if s.argument.is_some() || (outline && extra.uses_example_value(&s.text)) {
                Step::Unsupported {
                    sentence: s.text.clone(),
                }
            } else {
                Step::parse(&s.text)
            }
        };
        // Background rows: popup rules, and steps that run first.
        for row in feature
            .background
            .iter()
            .flat_map(|b| &b.steps)
            .filter(|s| s.keyword != StepKeyword::Missing)
        {
            match PopupRule::parse(&row.text) {
                Some(rule) => scenario.popups.push(rule),
                None => scenario.steps.push(runnable(row, false)),
            }
        }
        scenario.background = scenario.steps.len();
        scenario.title = first.name.clone();
        scenario.steps.extend(
            first
                .steps
                .iter()
                .filter(|s| s.keyword != StepKeyword::Missing)
                .map(|s| runnable(s, true)),
        );
        scenario
    }
    /// Problems in an edited `.feature`, per line (1-based; 0 = whole file), that
    /// would make a replay skip or fail a step. Uses the same rules as `parse_feature`:
    /// only the first scenario runs (a recording's file).
    pub fn check_feature(text: &str) -> Vec<FeatureProblem> {
        lint(text, false)
    }
    /// Problems in a project's `features/<slug>.feature`, where every scenario
    /// runs: each one is checked, and one without steps (a draft) is a warning.
    pub fn check_project_feature(text: &str) -> Vec<FeatureProblem> {
        lint(text, true)
    }
    pub fn json(&self) -> String {
        serde_json::to_string_pretty(self).expect("serializable scenario")
    }
    /// A recording's feature file: `scenario.feature`, or `scenario.id.feature`
    /// in folders recorded before English was the base language.
    pub fn feature_path(directory: &Path) -> std::path::PathBuf {
        let path = directory.join(RECORDING_FEATURE);
        let legacy = directory.join("scenario.id.feature");
        if !path.exists() && legacy.exists() {
            legacy
        } else {
            path
        }
    }
    /// Loads a saved recording's scenario for replay. The readable
    /// `scenario.feature` is the source of truth (QA may have edited it);
    /// `scenario.json` only adds platform bindings such as app packages.
    pub fn load_dir(directory: &Path) -> crate::Result<Self> {
        let io = |e: std::io::Error| crate::InspectError::new("replay", e.to_string());
        let text = fs::read_to_string(Self::feature_path(directory)).map_err(io)?;
        let mut scenario = Self::parse_feature(&text);
        if let Ok(json) = fs::read_to_string(directory.join("scenario.json"))
            && let Ok(saved) = serde_json::from_str::<Self>(&json)
        {
            scenario.apps = saved.apps;
        }
        if scenario.own_steps().is_empty() {
            return Err(crate::InspectError::new(
                "replay",
                "Scenario has no steps to run",
            ));
        }
        Ok(scenario)
    }
    /// Saves an edited `scenario.feature` (any language; written in English) and
    /// refreshes `scenario.json` from it, keeping the app bindings recorded there.
    pub fn save_feature(directory: &Path, text: &str) -> crate::Result<Self> {
        let io = |e: std::io::Error| crate::InspectError::new("session_io", e.to_string());
        let mut scenario = Self::parse_feature(text);
        if let Ok(json) = fs::read_to_string(directory.join("scenario.json"))
            && let Ok(saved) = serde_json::from_str::<Self>(&json)
        {
            scenario.apps = saved.apps;
        }
        let text = FeatureDraft::parse(text).translated(Lang::EN).compose();
        fs::write(directory.join(RECORDING_FEATURE), text).map_err(io)?;
        let _ = fs::remove_file(directory.join("scenario.id.feature"));
        fs::write(directory.join("scenario.json"), scenario.json()).map_err(io)?;
        Ok(scenario)
    }
    /// Regenerates `scenario.feature` and `scenario.json` from `session.json`.
    pub fn rebuild_dir(directory: &Path) -> crate::Result<Self> {
        let io = |e: std::io::Error| crate::InspectError::new("session_io", e.to_string());
        let json = fs::read_to_string(directory.join("session.json")).map_err(io)?;
        let session: ManualSession = serde_json::from_str(&json)
            .map_err(|e| crate::InspectError::new("session_io", e.to_string()))?;
        let scenario = Self::from_session(&session);
        fs::write(directory.join(RECORDING_FEATURE), scenario.gherkin()).map_err(io)?;
        let _ = fs::remove_file(directory.join("scenario.id.feature"));
        fs::write(directory.join("scenario.json"), scenario.json()).map_err(io)?;
        Ok(scenario)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rect, session::ManualSession};

    #[test]
    fn feature_draft_round_trips_and_checks_rows() {
        let mut scenario = Scenario::parse_feature(
            "Fitur: Explore\n  Pengguna bisa membuka Explore Deals\n\n  Latar:\n    Diasumsikan setiap kali muncul teks \"Masuk\", pengguna tap \"Tutup\"\n\n  Skenario: Buka explore\n    Diasumsikan pengguna membuka aplikasi \"Sample App\"\n    Ketika pengguna tap tab \"Explore\"\n    Maka teks \"Explore Deals\" terlihat\n",
        );
        scenario.apps.clear();
        let text = scenario.gherkin_in(Lang::ID);
        let draft = FeatureDraft::parse(&text);
        assert_eq!(draft.lang, Lang::ID);
        assert_eq!(draft.title, "Buka explore");
        assert_eq!(draft.background.len(), 1);
        assert_eq!(draft.steps[1], "pengguna tap tab \"Explore\"");
        // Composed text reads back as the same scenario and the same draft.
        assert_eq!(draft.compose(), text);
        assert_eq!(FeatureDraft::parse(&draft.compose()), draft);
        let mut edited = draft.clone();
        edited.steps.insert(2, "pengguna menari".into());
        edited.steps.push(String::new());
        let checks = edited.check_steps();
        assert_eq!(checks[1], RowCheck::Ok { keyword: "Ketika" });
        assert!(matches!(
            checks[2],
            RowCheck::Problem { keyword: "Dan", .. }
        ));
        assert_eq!(checks[3].keyword(), "Maka");
        assert!(matches!(checks[4], RowCheck::Problem { .. }));
        // Empty rows are dropped when saved; the unknown sentence stays visible.
        let composed = edited.compose();
        assert!(composed.contains("    Dan pengguna menari\n"));
        assert_eq!(FeatureDraft::parse(&composed).steps.len(), 4);
        edited.background[0] = "kalau ada popup tutup".into();
        assert!(matches!(
            edited.check_background()[0],
            RowCheck::Problem { .. }
        ));
    }
    fn candidate(text: Option<&str>, label: Option<&str>, package: &str) -> ElementCandidate {
        ElementCandidate {
            text: text.map(Into::into),
            description: label.map(Into::into),
            resource_id: None,
            class_name: String::new(),
            bounds: Some(Rect {
                left: 0.,
                top: 0.,
                right: 720.,
                bottom: 1280.,
            }),
            unique_text: true,
            unique_description: true,
            snapshot_generation: 1,
            age_ms: 0,
            package: Some(package.into()),
            password: false,
            label_line: None,
            tab_name: None,
        }
    }
    fn session(events: Vec<(RecordedAction, Option<ElementCandidate>)>) -> ManualSession {
        let mut s = ManualSession {
            schema_version: 1,
            id: "s".into(),
            title: "Buka bahasa".into(),
            serial: String::new(),
            build: String::new(),
            acceptance_criteria: String::new(),
            initial_conditions: String::new(),
            started_unix_ms: 0,
            duration_ms: 0,
            result: String::new(),
            video_status: String::new(),
            events: vec![],
            warnings: vec![],
            screen: Some((720, 1280)),
            evidence_only: false,
            scenario: None,
        };
        for (action, target) in events {
            s.push(0, action, target, "queued", None);
        }
        s
    }
    fn swipe() -> RecordedAction {
        RecordedAction::Swipe {
            from: (400, 1000),
            to: (380, 600),
            duration_ms: 300,
        }
    }
    const LAUNCHER: &str = "com.google.android.apps.nexuslauncher";
    const SETTINGS: &str = "com.android.settings";

    #[test]
    fn recording_becomes_readable_steps_without_noise() {
        let s = session(vec![
            (RecordedAction::Checkpoint, None),
            (swipe(), Some(candidate(None, Some("Home"), LAUNCHER))),
            (
                RecordedAction::Tap { x: 480, y: 430 },
                Some(candidate(Some("Settings"), Some("Settings"), LAUNCHER)),
            ),
            (swipe(), Some(candidate(Some("Network"), None, SETTINGS))),
            (swipe(), None),
            (
                RecordedAction::Tap { x: 330, y: 1080 },
                Some(candidate(Some("System"), None, SETTINGS)),
            ),
            (RecordedAction::Tap { x: 300, y: 576 }, None),
            (swipe(), Some(candidate(Some("English"), None, SETTINGS))),
        ]);
        let scenario = Scenario::from_session(&s);
        assert_eq!(
            scenario.steps,
            vec![
                Step::OpenApp {
                    app: "Settings".into()
                },
                Step::ScrollTo {
                    // The first swipe's direction, from what the finger started on.
                    direction: Some(Direction::Up),
                    anchor: Some(Selector::text("Network")),
                    target: Selector::text("System")
                },
                Step::Tap {
                    target: Selector::text("System")
                },
                Step::TapPoint {
                    x: 300. / 720.,
                    y: 576. / 1280.
                },
            ]
        );
        assert_eq!(scenario.apps["Settings"].android.as_deref(), Some(SETTINGS));
        // English by default.
        let g = scenario.gherkin();
        assert!(g.starts_with("# language: en\n"), "{g}");
        assert!(
            g.contains("    Given the user opens the app \"Settings\"\n"),
            "{g}"
        );
        assert!(g.contains(
            "    When the user swipes \"up\" on text \"Network\" to find text \"System\"\n"
        ));
        assert!(g.contains("    And the user taps text \"System\"\n"));
        assert!(g.contains("    And the user taps position \"42%, 45%\"\n"));
        // Positions are written in whole percent; everything else reads back exactly.
        assert_eq!(Scenario::parse_feature(&g).steps[..3], scenario.steps[..3]);
        // The same recording in Indonesian.
        let g = scenario.gherkin_in(Lang::ID);
        assert!(g.contains("    Diasumsikan pengguna membuka aplikasi \"Settings\"\n"));
        assert!(g.contains("    Ketika pengguna swipe ke \"atas\" pada teks \"Network\" untuk mencari teks \"System\"\n"));
        assert!(g.contains("    Dan pengguna tap teks \"System\"\n"));
        assert!(g.contains("    Dan pengguna tap posisi \"42%, 45%\"\n"));
        assert!(
            !g.contains(SETTINGS),
            "platform ids stay out of the readable file"
        );
    }

    #[test]
    fn every_step_round_trips_through_its_sentence() {
        let steps = vec![
            Step::OpenApp {
                app: "Settings".into(),
            },
            Step::Tap {
                target: Selector::text("Lihat Semua"),
            },
            Step::Tap {
                target: Selector::label("Masuk"),
            },
            Step::LongPress {
                target: Selector::text("Foto"),
            },
            Step::ScrollTo {
                direction: None,
                anchor: None,
                target: Selector {
                    by: Match::TextContains,
                    value: "Rekomendasi".into(),
                },
            },
            Step::ScrollTo {
                direction: Some(Direction::Up),
                anchor: Some(Selector::text("Explore Deals")),
                target: Selector::text("Promo Hari Ini"),
            },
            Step::ScrollTo {
                direction: Some(Direction::Left),
                anchor: None,
                target: Selector::label("Banner"),
            },
            Step::Swipe {
                direction: Direction::Left,
            },
            Step::EnterText {
                target: Some(Selector::label("Field Nama")),
                value: "Budi".into(),
            },
            Step::EnterText {
                target: None,
                value: "<KATA_SANDI>".into(),
            },
            Step::PressBack,
            Step::PressHome,
            Step::Visible {
                target: Selector {
                    by: Match::LabelContains,
                    value: "Banner Beranda:".into(),
                },
            },
            Step::TapPoint { x: 0.5, y: 0.25 },
        ];
        // Each language writes its own sentence, and either one reads back.
        let optional = Step::Optional {
            trigger: Selector::text("Promo"),
            then: Box::new(Step::PressBack),
        };
        for step in steps.into_iter().chain([optional]) {
            for lang in Lang::all() {
                let sentence = step.sentence_in(lang);
                assert_eq!(Step::parse(&sentence), step, "{sentence}");
            }
            assert_ne!(step.sentence_in(Lang::EN), step.sentence_in(Lang::ID));
        }
    }

    #[test]
    fn english_is_the_base_and_indonesian_files_keep_their_language() {
        let english = r#"# language: en
Feature: Classroom
  Teachers can open the classroom

  Background:
    Given whenever text "Promo" appears, the user presses the back button

  Scenario: Open the classroom
    Given the user opens the app "Sample App"
    When the user taps the tab "Explore"
    And the user enters "Budi" into the field "Name"
    Then the page "Explore" is shown
    And an element containing text "Rekomendasi" is visible
"#;
        let s = Scenario::parse_feature(english);
        assert_eq!(
            (s.feature.as_str(), s.title.as_str()),
            ("Classroom", "Open the classroom")
        );
        assert_eq!(s.description, ["Teachers can open the classroom"]);
        assert_eq!(s.popups.len(), 1);
        assert!(
            !s.steps
                .iter()
                .any(|st| matches!(st, Step::Unsupported { .. })),
            "{:?}",
            s.steps
        );
        assert_eq!(
            s.steps[1],
            Step::Tap {
                target: Selector {
                    by: Match::Tab,
                    value: "Explore".into()
                }
            }
        );
        assert!(Scenario::check_feature(english).is_empty());
        // The Indonesian view reads back as the same steps and fingerprint.
        let text = s.gherkin_in(Lang::ID);
        assert!(
            text.starts_with("# language: id\n")
                && text.contains("  Skenario: Open the classroom\n"),
            "{text}"
        );
        let back = Scenario::parse_feature(&text);
        assert_eq!((&back.steps, &back.popups), (&s.steps, &s.popups));
        assert_eq!(back.fingerprint(), s.fingerprint());
        // Runs stored before English was the base keep matching.
        assert_ne!(s.legacy_fingerprint(), s.fingerprint());
        // The editor shows a draft in Indonesian and saves it in English.
        let draft = FeatureDraft::parse(english);
        assert_eq!(draft.lang, Lang::EN);
        assert_eq!(draft.check_steps()[0].keyword(), "Given");
        assert!(
            draft
                .compose()
                .contains("\n  Background:\n    Given whenever")
        );
        let shown = draft.translated(Lang::ID);
        assert_eq!(shown.check_steps()[0].keyword(), "Diasumsikan");
        assert_eq!(shown.steps[1], "pengguna tap tab \"Explore\"");
        assert_eq!(shown.translated(Lang::EN), draft.translated(Lang::EN));
        assert_eq!(
            draft.translated(Lang::EN).steps[3],
            "text \"Explore\" is visible",
            "hand-written forms are saved in the standard form"
        );
        // Files without a language line: by their first keyword, else English.
        assert_eq!(Lang::detect("Feature: A\n"), Lang::EN);
        assert_eq!(Lang::detect("Fitur: A\n"), Lang::ID);
        assert_eq!(Lang::detect(""), Lang::EN);
        assert_eq!(Lang::detect("#language: en\nFitur: A"), Lang::EN);
    }

    #[test]
    fn parses_hand_written_standard_sentences() {
        let feature = r#"
# language: id
Fitur: Explore
  Skenario: Pengguna tap menu Explore
    Diasumsikan sudah melakukan login dengan menggunakan "USER_QA"
    Ketika pengguna tap menu teks "Explore" pada tab bar
    Dan pengguna tap tombol dengan teks "Lihat Semua"
    Maka halaman list "Explore" tampil
    Dan elemen yang mengandung teks "Rekomendasi" terlihat
"#;
        let s = Scenario::parse_feature(feature);
        assert_eq!(s.feature, "Explore");
        assert_eq!(s.title, "Pengguna tap menu Explore");
        assert!(matches!(&s.steps[0], Step::Unsupported { .. }));
        assert_eq!(
            s.steps[1],
            Step::Tap {
                target: Selector::text("Explore")
            }
        );
        assert_eq!(
            s.steps[2],
            Step::Tap {
                target: Selector::text("Lihat Semua")
            }
        );
        assert_eq!(
            s.steps[3],
            Step::Visible {
                target: Selector::text("Explore")
            }
        );
        assert_eq!(
            s.steps[4],
            Step::Visible {
                target: Selector {
                    by: Match::TextContains,
                    value: "Rekomendasi".into()
                }
            }
        );

        // Sentences from an existing hand-written automation suite.
        let suite = |sentence: &str| Step::parse(sentence);
        assert_eq!(
            suite("pengguna tap menu navbar dengan teks \"Explore\""),
            Step::Tap {
                target: Selector::text("Explore")
            }
        );
        assert_eq!(
            suite("halaman dengan teks \"Cari produk\" terlihat"),
            Step::Visible {
                target: Selector::text("Cari produk")
            }
        );
        assert_eq!(
            suite("pengguna tap tab dengan teks \"Materi\""),
            Step::Tap {
                target: Selector::text("Materi")
            }
        );
        assert_eq!(
            suite(
                "pengguna swipe ke \"atas\" pada \"Layanan yang Tersedia\" untuk mencari teks \"Perangkat Ajar\""
            ),
            Step::ScrollTo {
                direction: Some(Direction::Up),
                anchor: Some(Selector::label("Layanan yang Tersedia")),
                target: Selector::text("Perangkat Ajar"),
            }
        );
        assert_eq!(
            suite("tombol mengandung \"Hapus\" terlihat"),
            Step::Visible {
                target: Selector {
                    by: Match::LabelContains,
                    value: "Hapus".into()
                }
            }
        );
        assert_eq!(
            suite("pengguna tap posisi \"50%, 25%\""),
            Step::TapPoint { x: 0.5, y: 0.25 }
        );
    }

    #[test]
    fn generated_feature_parses_back_to_the_same_steps() {
        let s = session(vec![
            (
                RecordedAction::Tap { x: 1, y: 1 },
                Some(candidate(Some("Settings"), None, LAUNCHER)),
            ),
            (
                RecordedAction::Tap { x: 1, y: 1 },
                Some(candidate(Some("Email"), None, SETTINGS)),
            ),
            (
                RecordedAction::EnterText {
                    parameter: "INPUT_1".into(),
                    value: Some("budi@example.com".into()),
                },
                Some(candidate(Some("Email"), None, SETTINGS)),
            ),
            (
                RecordedAction::Key {
                    key: "GoBack".into(),
                },
                None,
            ),
            (
                RecordedAction::AssertVisible,
                Some(candidate(Some("Akun"), None, SETTINGS)),
            ),
        ]);
        let scenario = Scenario::from_session(&s);
        assert_eq!(
            Scenario::parse_feature(&scenario.gherkin()).steps,
            scenario.steps
        );
    }

    #[test]
    fn failed_input_and_unquotable_text_are_not_emitted() {
        let mut s = session(vec![]);
        s.push(
            0,
            RecordedAction::Tap { x: 0, y: 0 },
            Some(candidate(Some("Unread"), None, SETTINGS)),
            "failed",
            None,
        );
        assert!(Scenario::from_session(&s).steps.is_empty());
        assert!(
            Selector::from_candidate(&candidate(Some("A\"\nMaka x"), None, SETTINGS)).is_none()
        );
    }

    #[test]
    fn acceptance_criteria_sit_under_the_feature_and_never_become_steps() {
        let mut s = session(vec![(
            RecordedAction::Tap { x: 1, y: 1 },
            Some(candidate(Some("System"), None, SETTINGS)),
        )]);
        s.acceptance_criteria =
            "Bahasa sistem bisa dibuka dari Settings\nKetika bahasa diganti, UI berubah\n".into();
        let scenario = Scenario::from_session(&s);
        let g = scenario.gherkin_in(Lang::ID);
        assert!(g.contains("Fitur: Buka bahasa\n  Bahasa sistem bisa dibuka dari Settings\n  - Ketika bahasa diganti, UI berubah\n\n  Skenario:"));
        let parsed = Scenario::parse_feature(&g);
        assert_eq!(parsed.steps, scenario.steps);
        assert_eq!(
            parsed.description[0],
            "Bahasa sistem bisa dibuka dari Settings"
        );
    }
    #[test]
    fn check_feature_flags_lines_the_runner_cannot_use() {
        let text = "Fitur: Bahasa\n  Skenario: Ganti\n    Ketika pengguna tap teks \"System\"\n    Maka sesuatu yang aneh\n    tap Language\n";
        let problems = Scenario::check_feature(text);
        let lines: Vec<usize> = problems.iter().map(|p| p.line).collect();
        assert_eq!(lines, vec![4, 5], "{problems:?}");
        assert!(
            Scenario::check_feature(&Scenario::parse_feature(text).gherkin())
                .iter()
                .all(|p| p.line != 3)
        );
        assert_eq!(Scenario::check_feature("Fitur: x\n")[0].line, 0);
    }
    #[test]
    fn multi_line_labels_use_a_unique_line() {
        use crate::{Hierarchy, Rect, UiNode};
        // Some frameworks merge a card's texts into one label (a grid card, a tab).
        let node = |id, desc: &str| UiNode {
            id,
            parent: None,
            children: vec![],
            depth: 0,
            bounds: Some(Rect {
                left: 0.,
                top: id as f32 * 100.,
                right: 720.,
                bottom: id as f32 * 100. + 90.,
            }),
            attributes: [("content-desc".to_string(), desc.to_string())].into(),
        };
        let tree = Hierarchy {
            nodes: vec![
                node(0, "Explore\nExplore\nTab 2 dari 4"),
                node(1, "Explore Shops\nFind shops near you"),
                node(2, "Daily Picks\nCurated for you"),
                node(3, "Saved Items"),
            ],
            roots: vec![0, 1, 2, 3],
            rotation: None,
        };
        let sentence = |id| {
            let c = ElementCandidate::from_node(&tree, id, 1, 0).unwrap();
            Step::Visible {
                target: Selector::from_candidate(&c).unwrap(),
            }
            .sentence_in(Lang::ID)
        };
        // Visible texts are `teks "…"` even when the app exposes them only as a label.
        assert_eq!(sentence(2), "teks \"Daily Picks\" terlihat");
        assert_eq!(sentence(1), "teks \"Explore Shops\" terlihat");
        // A tab is named by its visible name, not the screen-reader position line.
        assert_eq!(sentence(0), "teks \"Explore\" terlihat");
        let Step::Visible { target: text } = Step::parse("teks \"Explore\" terlihat") else {
            panic!("text phrase parses");
        };
        assert_eq!(
            text.rank("", "Explore\nExplore\nTab 2 dari 4"),
            Some(0),
            "the tab's only text"
        );
        assert_eq!(
            text.rank("", "Explore\nShops"),
            Some(1),
            "a grid item starting with it"
        );
        assert_eq!(text.rank("Explore", ""), Some(0), "native text");
        assert_eq!(text.rank("", "Explore"), Some(0), "whole label");
        assert_eq!(text.rank("", "Explore Shops\nFind shops"), None);
        assert!(!text.matches("", "Tab 2 dari 4\nBeranda"));
        let Step::Visible { target: pos } = Step::parse("teks \"Tab 2 dari 4\" terlihat") else {
            panic!();
        };
        assert!(
            !pos.matches("", "Explore\nTab 2 dari 4"),
            "position line is not visible text"
        );
        // Older files: `tab "…"` still finds the tab.
        let Step::Visible { target: tab } = Step::parse("tab \"Explore\" terlihat") else {
            panic!("tab phrase parses");
        };
        assert_eq!(tab.by, Match::Tab);
        assert!(tab.matches("", "Explore\nExplore\nTab 2 dari 4"));
        assert!(!tab.matches("", "Explore\nShops"), "not a tab");
        // Two tabs with the same name: still the visible name.
        let mut twins = tree.clone();
        twins.nodes[3] = node(3, "Explore\nTab 4 dari 4");
        let c = ElementCandidate::from_node(&twins, 0, 1, 0).unwrap();
        assert_eq!(
            Selector::from_candidate(&c).unwrap().phrase(),
            "text \"Explore\""
        );
        let parsed = Step::parse(&sentence(2));
        assert!(
            matches!(parsed, Step::Visible { ref target } if target.matches("", "Daily Picks\nCurated for you"))
        );
    }
    #[test]
    fn popup_rules_round_trip_under_latar() {
        let rule = PopupRule {
            trigger: Selector::text("Nikmati promo spesial hari ini"),
            action: Step::PressBack,
        };
        assert_eq!(
            rule.sentence_in(Lang::ID),
            "setiap kali muncul teks \"Nikmati promo spesial hari ini\", pengguna menekan tombol kembali"
        );
        assert_eq!(
            rule.sentence(),
            "whenever text \"Nikmati promo spesial hari ini\" appears, the user presses the back button"
        );
        assert_eq!(PopupRule::parse(&rule.sentence()).as_ref(), Some(&rule));
        assert_eq!(PopupRule::parse(&rule.sentence()), Some(rule.clone()));
        let tap = PopupRule {
            trigger: Selector::label("Popup, promo"),
            action: Step::Tap {
                target: Selector::label("Tutup"),
            },
        };
        assert_eq!(PopupRule::parse(&tap.sentence()), Some(tap.clone()));
        // A rule must close something.
        assert_eq!(
            PopupRule::parse("setiap kali muncul teks \"A\", pengguna ketik teks \"x\""),
            None
        );
        let scenario = Scenario {
            schema_version: 1,
            background: 0,
            feature: "Explore".into(),
            description: vec!["Explore Shops tampil".into()],
            title: "Buka Explore Shops".into(),
            steps: vec![Step::Tap {
                target: Selector::text("Explore"),
            }],
            apps: BTreeMap::new(),
            popups: vec![rule, tap],
        };
        let text = scenario.gherkin_in(Lang::ID);
        assert!(
            text.contains("  Latar:\n    Diasumsikan setiap kali muncul"),
            "{text}"
        );
        let parsed = Scenario::parse_feature(&text);
        assert_eq!(parsed.popups, scenario.popups);
        assert_eq!(parsed.description, scenario.description);
        assert_eq!(parsed.steps, scenario.steps);
        assert!(
            Scenario::check_feature(&text).is_empty(),
            "{:?}",
            Scenario::check_feature(&text)
        );
        let broken = text.replace("pengguna menekan tombol kembali", "pengguna senyum");
        assert_eq!(Scenario::check_feature(&broken).len(), 1);
    }

    #[test]
    fn app_chosen_before_recording_opens_it_with_its_package() {
        let session = session(vec![
            (RecordedAction::Checkpoint, None),
            (
                RecordedAction::OpenApp {
                    package: "com.example.app.qa".into(),
                    app: "[Profile] Sample App".into(),
                },
                None,
            ),
            (
                RecordedAction::Tap { x: 1, y: 1 },
                Some(candidate(Some("Explore"), None, "com.example.app.qa")),
            ),
        ]);
        let scenario = Scenario::from_session(&session);
        assert_eq!(
            scenario.steps[0],
            Step::OpenApp {
                app: "[Profile] Sample App".into()
            }
        );
        assert_eq!(
            scenario.apps["[Profile] Sample App"].android.as_deref(),
            Some("com.example.app.qa")
        );
    }
    #[test]
    fn ios_recording_keeps_bundle_binding_when_rebuilt() {
        let mut recording = session(vec![(
            RecordedAction::OpenApp {
                package: "com.apple.Preferences".into(),
                app: "Settings".into(),
            },
            None,
        )]);
        recording.serial = "ios:DC734379-87CC-42F7-9F55-3106F8D86D42".into();
        let scenario = Scenario::from_session(&recording);
        assert_eq!(
            scenario.apps["Settings"].ios.as_deref(),
            Some("com.apple.Preferences")
        );
        assert!(scenario.apps["Settings"].android.is_none());
        assert_eq!(
            Scenario::parse_feature(&scenario.gherkin()).steps,
            scenario.steps
        );
    }
    #[test]
    fn recorded_popup_close_becomes_an_optional_step() {
        let session = session(vec![
            (
                RecordedAction::PopupTrigger,
                Some(candidate(Some("Nikmati promo spesial"), None, "id.app")),
            ),
            (
                RecordedAction::Tap { x: 1, y: 1 },
                Some(candidate(Some("Tutup"), None, "id.app")),
            ),
            (
                RecordedAction::Tap { x: 1, y: 1 },
                Some(candidate(Some("Explore"), None, "id.app")),
            ),
        ]);
        let scenario = Scenario::from_session(&session);
        assert!(scenario.popups.is_empty());
        let optional = Step::Optional {
            trigger: Selector::text("Nikmati promo spesial"),
            then: Box::new(Step::Tap {
                target: Selector::text("Tutup"),
            }),
        };
        assert_eq!(
            scenario.steps,
            vec![
                optional.clone(),
                Step::Tap {
                    target: Selector::text("Explore")
                }
            ]
        );
        assert_eq!(
            optional.sentence(),
            "the user taps text \"Tutup\" if text \"Nikmati promo spesial\" appears"
        );
        assert_eq!(Step::parse(&optional.sentence()), optional);
        let sentence = optional.sentence_in(Lang::ID);
        assert_eq!(
            sentence,
            "pengguna tap teks \"Tutup\" jika teks \"Nikmati promo spesial\" muncul"
        );
        assert_eq!(Step::parse(&sentence), optional);
        assert!(
            scenario
                .gherkin()
                .contains(&format!("    When {}\n", optional.sentence()))
        );
        let back = Step::parse("pengguna menekan tombol kembali jika teks \"Promo\" muncul");
        assert!(matches!(back, Step::Optional { ref then, .. } if **then == Step::PressBack));
        // Only closing actions can be optional.
        assert!(matches!(
            Step::parse("pengguna ketik teks \"a\" jika teks \"b\" muncul"),
            Step::Unsupported { .. }
        ));
    }
}
