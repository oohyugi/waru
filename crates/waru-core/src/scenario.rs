//! Platform-neutral scenarios in the QA Gherkin standard (`.id.feature`).
//!
//! A scenario is a list of [`Step`]s. Every step has exactly one sentence in the
//! step vocabulary ([`Step::sentence`]) and every sentence in the vocabulary parses
//! back to the same step ([`Step::parse`]). Recordings are turned into steps
//! ([`Scenario::from_session`]); the saved `.id.feature` file, possibly edited by QA,
//! is parsed back and replayed by [`crate::replay`] on any platform driver.
//!
//! Elements are found only by what a user or a screen reader perceives: the text on
//! screen (`teks "…"`) or the accessibility label (`"…"`: Android content-desc, web
//! aria-label, iOS accessibilityLabel). Platform ids live in the `apps` bindings of
//! `scenario.json`, never in the readable steps.
use crate::session::{ElementCandidate, ManualSession, RecordedAction};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path, sync::LazyLock};

/// Language of a feature file: its Gherkin keywords and step sentences.
/// English is the base; Indonesian is the other built-in language. The parser
/// reads both in any file; writers use the file's language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    En,
    Id,
}
impl Lang {
    pub const ALL: [Self; 2] = [Self::En, Self::Id];
    /// Gherkin `# language:` code.
    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Id => "id",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Id => "Bahasa Indonesia",
        }
    }
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|l| l.code().eq_ignore_ascii_case(code.trim()))
    }
    /// Files and settings written before English existed are Indonesian.
    pub fn legacy() -> Self {
        Self::Id
    }
    /// The language a feature file is written in: its `# language:` line, else
    /// its first section keyword; Indonesian for older files with neither.
    pub fn detect(text: &str) -> Self {
        for line in text.lines().map(str::trim) {
            if let Some(comment) = line.strip_prefix('#') {
                if let Some(lang) = comment
                    .trim()
                    .strip_prefix("language:")
                    .and_then(Self::from_code)
                {
                    return lang;
                }
            } else if let Some((_, _, lang)) = section(line) {
                return lang;
            }
        }
        Self::legacy()
    }
    pub(crate) fn keywords(self) -> &'static Keywords {
        match self {
            Self::En => &EN_KEYWORDS,
            Self::Id => &ID_KEYWORDS,
        }
    }
    /// `en` or `id` text, for messages and notes written into files.
    pub(crate) fn pick(self, en: &'static str, id: &'static str) -> &'static str {
        match self {
            Self::En => en,
            Self::Id => id,
        }
    }
    fn pick_owned(self, en: &str, id: &str) -> String {
        match self {
            Self::En => en.into(),
            Self::Id => id.into(),
        }
    }
}
/// Gherkin keywords of one language.
pub(crate) struct Keywords {
    pub feature: &'static str,
    pub background: &'static str,
    pub scenario: &'static str,
    pub given: &'static str,
    pub when: &'static str,
    pub then: &'static str,
    pub and: &'static str,
}
static EN_KEYWORDS: Keywords = Keywords {
    feature: "Feature",
    background: "Background",
    scenario: "Scenario",
    given: "Given",
    when: "When",
    then: "Then",
    and: "And",
};
static ID_KEYWORDS: Keywords = Keywords {
    feature: "Fitur",
    background: "Latar",
    scenario: "Skenario",
    given: "Diasumsikan",
    when: "Ketika",
    then: "Maka",
    and: "Dan",
};
/// A section header, in either language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    Feature,
    Background,
    Scenario,
}
/// `Feature: Login` → (Feature, "Login", En); `Fitur: Login` → (…, Id).
pub(crate) fn section(line: &str) -> Option<(Section, &str, Lang)> {
    for lang in Lang::ALL {
        let k = lang.keywords();
        for (section, word) in [
            (Section::Feature, k.feature),
            (Section::Background, k.background),
            (Section::Scenario, k.scenario),
        ] {
            if let Some(rest) = line.strip_prefix(word).and_then(|r| r.strip_prefix(':')) {
                return Some((section, rest.trim(), lang));
            }
        }
    }
    None
}
/// A step line in either language: the sentence after its keyword.
pub(crate) fn step_sentence(line: &str) -> Option<&str> {
    static KEYWORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^(?:Diasumsikan|Dengan|Ketika|Maka|Dan|Tapi|Given|When|Then|And|But|\*)\s+(.*)$",
        )
        .unwrap()
    });
    KEYWORD.captures(line).map(|c| c.get(1).unwrap().as_str())
}
/// Description lines that would read as a keyword are written as list items.
static RESERVED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:Diasumsikan|Dengan|Ketika|Maka|Dan|Tapi|Skenario|Fitur|Latar|Dasar|Contoh|Setelah|Given|When|Then|And|But|Scenario|Feature|Background|Examples|Rule|\*|#|@)").unwrap()
});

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
        self.phrase_in(Lang::En)
    }
    pub fn phrase_in(&self, lang: Lang) -> String {
        let v = &self.value;
        match (self.by, lang) {
            (Match::Text, Lang::En) => format!("text \"{v}\""),
            (Match::Text, Lang::Id) => format!("teks \"{v}\""),
            (Match::TextContains, Lang::En) => format!("an element containing text \"{v}\""),
            (Match::TextContains, Lang::Id) => format!("elemen yang mengandung teks \"{v}\""),
            (Match::Label, _) => format!("\"{v}\""),
            (Match::LabelContains, Lang::En) => format!("an element containing \"{v}\""),
            (Match::LabelContains, Lang::Id) => format!("elemen yang mengandung \"{v}\""),
            (Match::Tab, _) => format!("tab \"{v}\""),
        }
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
    fn word(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Up, Lang::En) => "up",
            (Self::Down, Lang::En) => "down",
            (Self::Left, Lang::En) => "left",
            (Self::Right, Lang::En) => "right",
            (Self::Up, Lang::Id) => "atas",
            (Self::Down, Lang::Id) => "bawah",
            (Self::Left, Lang::Id) => "kiri",
            (Self::Right, Lang::Id) => "kanan",
        }
    }
    /// A direction word in either language.
    fn from_word(word: &str) -> Option<Self> {
        Some(match word {
            "atas" | "up" => Self::Up,
            "bawah" | "down" => Self::Down,
            "kiri" | "left" => Self::Left,
            "kanan" | "right" => Self::Right,
            _ => return None,
        })
    }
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

fn target(c: &regex::Captures) -> Option<Selector> {
    named_target(c, "by", "v")
}
/// The words before the quote decide the search, as in the Apps Gherkin Standard:
/// `containing text` / `mengandung teks` → text contains, `text` / `teks` → text,
/// `containing` / `mengandung` → label contains, nothing → label.
fn named_target(c: &regex::Captures, by: &str, value: &str) -> Option<Selector> {
    let words = c.name(by).map_or("", |m| m.as_str());
    Some(Selector {
        by: if words.contains("mengandung teks") || words.contains("containing text") {
            Match::TextContains
        } else if words.contains("mengandung") || words.contains("containing") {
            Match::LabelContains
        } else if words.contains("teks") || words.contains("text") {
            Match::Text
        } else if words.trim_start_matches("the ").starts_with("tab") {
            Match::Tab
        } else {
            Match::Label
        },
        value: c.name(value)?.as_str().to_string(),
    })
}
type Rule = (Regex, fn(&regex::Captures) -> Option<Step>);
/// English step sentences: `the user taps text "Login"`, `text "Home" is visible`.
static EN_RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    const BY: &str = r"(?:an? )?(?:element )?containing text |(?:an? )?(?:element )?containing |(?:with )?(?:the )?text |(?:the )?tab ";
    let t = |by: &str, v: &str| format!(r#"(?P<{by}>{BY})?"(?P<{v}>[^"]*)""#);
    let target_phrase = t("by", "v");
    let anchor_phrase = t("aby", "av");
    #[allow(non_snake_case)]
    let T = target_phrase.as_str();
    // Element kinds QA may name before the target (`the button`, `menu`); they do
    // not change the search.
    const KIND: &str = r"(?:[a-z-]+ )*?";
    let rule = |pattern: String| Regex::new(&format!("^{pattern}$")).expect("valid step rule");
    vec![
        (
            rule(r#"(?P<a>the user .*) if (?P<t>.*") appears"#.into()),
            |c| {
                let Step::Visible { target: trigger } =
                    Step::parse(&format!("{} is visible", &c["t"]))
                else {
                    return None;
                };
                let then = Step::parse(&c["a"]);
                matches!(
                    then,
                    Step::Tap { .. } | Step::TapPoint { .. } | Step::PressBack
                )
                .then(|| Step::Optional {
                    trigger,
                    then: Box::new(then),
                })
            },
        ),
        (
            rule(r#"the user taps (?:the )?position "(?P<x>\d+)%, (?P<y>\d+)%""#.into()),
            |c| {
                Some(Step::TapPoint {
                    x: c["x"].parse::<f32>().ok()? / 100.,
                    y: c["y"].parse::<f32>().ok()? / 100.,
                })
            },
        ),
        (
            rule(r#"the user opens (?:the )?app "(?P<v>[^"]*)""#.into()),
            |c| Some(Step::OpenApp { app: c["v"].into() }),
        ),
        (rule(format!("the user taps {KIND}{T}(?: on .*)?")), |c| {
            Some(Step::Tap { target: target(c)? })
        }),
        (rule(format!("the user long[- ]presses {KIND}{T}")), |c| {
            Some(Step::LongPress { target: target(c)? })
        }),
        (rule(format!("the user scrolls to {KIND}{T}")), |c| {
            Some(Step::ScrollTo {
                direction: None,
                anchor: None,
                target: target(c)?,
            })
        }),
        (
            rule(format!(
                r#"the user swipes "(?P<d>[^"]*)"(?: on {KIND}{anchor_phrase})? to find {KIND}{T}"#
            )),
            |c| {
                Some(Step::ScrollTo {
                    direction: Some(Direction::from_word(&c["d"])?),
                    anchor: c.name("av").and_then(|_| named_target(c, "aby", "av")),
                    target: target(c)?,
                })
            },
        ),
        (
            rule(r#"the user swipes the screen "(?P<v>[^"]*)""#.into()),
            |c| {
                Some(Step::Swipe {
                    direction: Direction::from_word(&c["v"])?,
                })
            },
        ),
        (
            rule(format!(
                r#"the user enters "(?P<value>[^"]*)" into {KIND}{T}"#
            )),
            |c| {
                Some(Step::EnterText {
                    target: Some(target(c)?),
                    value: c["value"].into(),
                })
            },
        ),
        (rule(r#"the user types "(?P<value>[^"]*)""#.into()), |c| {
            Some(Step::EnterText {
                target: None,
                value: c["value"].into(),
            })
        }),
        (rule("the user presses the back button".into()), |_| {
            Some(Step::PressBack)
        }),
        (rule("the user presses the home button".into()), |_| {
            Some(Step::PressHome)
        }),
        (rule(format!("{KIND}{T} is visible")), |c| {
            Some(Step::Visible { target: target(c)? })
        }),
        // "Then the page "Classroom" is shown": the page shows its title.
        (
            rule(r#"(?:the )?page (?:list )?"(?P<v>[^"]*)" is shown"#.into()),
            |c| {
                Some(Step::Visible {
                    target: Selector::text(&c["v"]),
                })
            },
        ),
    ]
});
/// Indonesian step sentences: `pengguna tap teks "Masuk"`, `teks "Beranda" terlihat`.
static ID_RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    // A target phrase: optional identifier, then one quoted value.
    const BY: &str = r"(?:elemen )?(?:yang )?mengandung teks |(?:elemen )?(?:yang )?mengandung |(?:dengan )?teks |tab ";
    let t = |by: &str, v: &str| format!(r#"(?P<{by}>{BY})?"(?P<{v}>[^"]*)""#);
    let target_phrase = t("by", "v");
    let anchor_phrase = t("aby", "av");
    #[allow(non_snake_case)]
    let T = target_phrase.as_str();
    // Element kinds QA may name before the target (`menu navbar`, `tombol`,
    // `halaman`, `fitur` …); they do not change the search.
    const KIND: &str = r"(?:[a-z-]+ )*?";
    let rule = |pattern: String| Regex::new(&format!("^{pattern}$")).expect("valid step rule");
    vec![
        // An optional popup step, before the plain action it wraps.
        (
            rule(r#"(?P<a>pengguna .*) jika (?P<t>.*") muncul"#.into()),
            |c| {
                let Step::Visible { target: trigger } =
                    Step::parse(&format!("{} terlihat", &c["t"]))
                else {
                    return None;
                };
                let then = Step::parse(&c["a"]);
                matches!(
                    then,
                    Step::Tap { .. } | Step::TapPoint { .. } | Step::PressBack
                )
                .then(|| Step::Optional {
                    trigger,
                    then: Box::new(then),
                })
            },
        ),
        // Before `tap`: "posisi" would read as an element kind.
        (
            rule(r#"pengguna tap posisi "(?P<x>\d+)%, (?P<y>\d+)%""#.into()),
            |c| {
                Some(Step::TapPoint {
                    x: c["x"].parse::<f32>().ok()? / 100.,
                    y: c["y"].parse::<f32>().ok()? / 100.,
                })
            },
        ),
        (
            rule(r#"pengguna membuka aplikasi "(?P<v>[^"]*)""#.into()),
            |c| Some(Step::OpenApp { app: c["v"].into() }),
        ),
        (rule(format!("pengguna tap {KIND}{T}(?: pada .*)?")), |c| {
            Some(Step::Tap { target: target(c)? })
        }),
        (rule(format!("pengguna tekan lama {KIND}{T}")), |c| {
            Some(Step::LongPress { target: target(c)? })
        }),
        (
            rule(format!("pengguna scroll sampai menemukan {KIND}{T}")),
            |c| {
                Some(Step::ScrollTo {
                    direction: None,
                    anchor: None,
                    target: target(c)?,
                })
            },
        ),
        (
            rule(format!(
                r#"pengguna swipe ke "(?P<d>[^"]*)"(?: pada {KIND}{anchor_phrase})? untuk mencari {KIND}{T}"#
            )),
            |c| {
                Some(Step::ScrollTo {
                    direction: Some(Direction::from_word(&c["d"])?),
                    anchor: c.name("av").and_then(|_| named_target(c, "aby", "av")),
                    target: target(c)?,
                })
            },
        ),
        (
            rule(r#"pengguna geser layar ke "(?P<v>[^"]*)""#.into()),
            |c| {
                Some(Step::Swipe {
                    direction: Direction::from_word(&c["v"])?,
                })
            },
        ),
        (
            rule(format!(
                r#"pengguna isi {KIND}{T} dengan teks "(?P<value>[^"]*)""#
            )),
            |c| {
                Some(Step::EnterText {
                    target: Some(target(c)?),
                    value: c["value"].into(),
                })
            },
        ),
        (
            rule(r#"pengguna ketik teks "(?P<value>[^"]*)""#.into()),
            |c| {
                Some(Step::EnterText {
                    target: None,
                    value: c["value"].into(),
                })
            },
        ),
        (rule("pengguna menekan tombol kembali".into()), |_| {
            Some(Step::PressBack)
        }),
        (rule("pengguna menekan tombol home".into()), |_| {
            Some(Step::PressHome)
        }),
        (rule(format!("{KIND}{T} terlihat")), |c| {
            Some(Step::Visible { target: target(c)? })
        }),
        // "Maka halaman "Explore" tampil": the page shows its title.
        (
            rule(r#"halaman (?:list )?"(?P<v>[^"]*)" tampil"#.into()),
            |c| {
                Some(Step::Visible {
                    target: Selector::text(&c["v"]),
                })
            },
        ),
    ]
});

impl Step {
    /// The step's English sentence, without its Gherkin keyword.
    pub fn sentence(&self) -> String {
        self.sentence_in(Lang::En)
    }
    /// The step's sentence in `lang`, without its Gherkin keyword.
    pub fn sentence_in(&self, lang: Lang) -> String {
        match lang {
            Lang::En => self.english(),
            Lang::Id => self.indonesian(),
        }
    }
    fn english(&self) -> String {
        let l = Lang::En;
        match self {
            Self::OpenApp { app } => format!("the user opens the app \"{app}\""),
            Self::Tap { target } => format!("the user taps {}", target.phrase_in(l)),
            Self::LongPress { target } => {
                format!("the user long-presses {}", target.phrase_in(l))
            }
            Self::ScrollTo {
                direction: None,
                target,
                ..
            } => format!("the user scrolls to {}", target.phrase_in(l)),
            Self::ScrollTo {
                direction: Some(d),
                anchor,
                target,
            } => format!(
                "the user swipes \"{}\"{} to find {}",
                d.word(l),
                anchor
                    .as_ref()
                    .map(|a| format!(" on {}", a.phrase_in(l)))
                    .unwrap_or_default(),
                target.phrase_in(l)
            ),
            Self::Swipe { direction } => {
                format!("the user swipes the screen \"{}\"", direction.word(l))
            }
            Self::EnterText {
                target: Some(t),
                value,
            } => format!("the user enters \"{value}\" into {}", t.phrase_in(l)),
            Self::EnterText {
                target: None,
                value,
            } => format!("the user types \"{value}\""),
            Self::PressBack => "the user presses the back button".into(),
            Self::PressHome => "the user presses the home button".into(),
            Self::Visible { target } => format!("{} is visible", target.phrase_in(l)),
            Self::TapPoint { x, y } => {
                format!(
                    "the user taps position \"{:.0}%, {:.0}%\"",
                    x * 100.,
                    y * 100.
                )
            }
            Self::Optional { trigger, then } => {
                format!("{} if {} appears", then.english(), trigger.phrase_in(l))
            }
            Self::Unsupported { sentence } => sentence.clone(),
        }
    }
    fn indonesian(&self) -> String {
        let l = Lang::Id;
        match self {
            Self::OpenApp { app } => format!("pengguna membuka aplikasi \"{app}\""),
            Self::Tap { target } => format!("pengguna tap {}", target.phrase_in(l)),
            Self::LongPress { target } => format!("pengguna tekan lama {}", target.phrase_in(l)),
            Self::ScrollTo {
                direction: None,
                target,
                ..
            } => format!("pengguna scroll sampai menemukan {}", target.phrase_in(l)),
            Self::ScrollTo {
                direction: Some(d),
                anchor,
                target,
            } => format!(
                "pengguna swipe ke \"{}\"{} untuk mencari {}",
                d.word(l),
                anchor
                    .as_ref()
                    .map(|a| format!(" pada {}", a.phrase_in(l)))
                    .unwrap_or_default(),
                target.phrase_in(l)
            ),
            Self::Swipe { direction } => {
                format!("pengguna geser layar ke \"{}\"", direction.word(l))
            }
            Self::EnterText {
                target: Some(t),
                value,
            } => format!("pengguna isi {} dengan teks \"{value}\"", t.phrase_in(l)),
            Self::EnterText {
                target: None,
                value,
            } => format!("pengguna ketik teks \"{value}\""),
            Self::PressBack => "pengguna menekan tombol kembali".into(),
            Self::PressHome => "pengguna menekan tombol home".into(),
            Self::Visible { target } => format!("{} terlihat", target.phrase_in(l)),
            Self::TapPoint { x, y } => {
                format!("pengguna tap posisi \"{:.0}%, {:.0}%\"", x * 100., y * 100.)
            }
            Self::Optional { trigger, then } => {
                format!("{} jika {} muncul", then.indonesian(), trigger.phrase_in(l))
            }
            Self::Unsupported { sentence } => sentence.clone(),
        }
    }
    /// Parses a sentence (keyword already removed). Unknown sentences become
    /// [`Step::Unsupported`] instead of guessing.
    pub fn parse(sentence: &str) -> Self {
        let sentence = sentence.trim();
        EN_RULES
            .iter()
            .chain(ID_RULES.iter())
            .find_map(|(re, build)| re.captures(sentence).and_then(|c| build(&c)))
            .unwrap_or_else(|| Self::Unsupported {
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
        Some(match self {
            Self::TapPoint { .. } => lang.pick(
                "Review: this element has no text or accessibility label; the position is relative to the screen.",
                "Perlu review: elemen ini tidak punya teks atau label aksesibilitas; posisinya relatif terhadap layar.",
            ),
            Self::Swipe { .. } => lang.pick(
                "Review: a screen swipe without a target element; swipe to find an element instead where possible.",
                "Perlu review: geser layar tanpa elemen tujuan; ganti dengan scroll sampai menemukan elemen bila bisa.",
            ),
            Self::ScrollTo {
                direction: Some(_),
                anchor: None,
                ..
            } => lang.pick(
                "Review: add on text \"…\" (text visible in the swiped area) if the automation needs an area.",
                "Perlu review: tambahkan pada teks \"…\" (teks yang terlihat di area yang digeser) bila automation-nya butuh area.",
            ),
            Self::Unsupported { .. } => lang.pick(
                "No mapping for this sentence yet.",
                "Belum ada mapping untuk kalimat ini.",
            ),
            _ => return None,
        })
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
    /// Language the scenario is written and reported in.
    #[serde(default = "Lang::legacy")]
    pub lang: Lang,
}
impl Scenario {
    /// What a run of this scenario depends on: its steps, popup rules and app
    /// ids (not its titles). Stored with each run, so a later edit shows the
    /// run as outdated. Stable across builds (FNV-1a, 64 bit).
    pub fn fingerprint(&self) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |text: &str| {
            for byte in text.bytes().chain([0u8]) {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        };
        // One canonical form whatever the file's language (Indonesian, the form
        // older runs were stored with), so translating a file keeps its results.
        for step in &self.steps {
            feed(&step.sentence_in(Lang::Id));
        }
        feed("--popups");
        for rule in &self.popups {
            feed(&rule.sentence_in(Lang::Id));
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
/// Written under `Latar:` as `setiap kali muncul <trigger>, <action>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PopupRule {
    pub trigger: Selector,
    /// `Tap`, `TapPoint` or `PressBack`.
    pub action: Step,
}
impl PopupRule {
    /// The rule's English sentence.
    pub fn sentence(&self) -> String {
        self.sentence_in(Lang::En)
    }
    pub fn sentence_in(&self, lang: Lang) -> String {
        match lang {
            Lang::En => format!(
                "whenever {} appears, {}",
                self.trigger.phrase_in(lang),
                self.action.sentence_in(lang)
            ),
            Lang::Id => format!(
                "setiap kali muncul {}, {}",
                self.trigger.phrase_in(lang),
                self.action.sentence_in(lang)
            ),
        }
    }
    /// Parses the sentence (either language) without its Gherkin keyword.
    pub fn parse(sentence: &str) -> Option<Self> {
        static EN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"^whenever (?P<t>.*?") appears, (?P<a>the user .*)$"#).unwrap()
        });
        static ID: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"^setiap kali muncul (?P<t>.*?"), (?P<a>pengguna .*)$"#).unwrap()
        });
        let sentence = sentence.trim();
        let (c, visible) = match EN.captures(sentence) {
            Some(c) => (c, "is visible"),
            None => (ID.captures(sentence)?, "terlihat"),
        };
        let Step::Visible { target: trigger } = Step::parse(&format!("{} {visible}", &c["t"]))
        else {
            return None;
        };
        let action = Step::parse(&c["a"]);
        matches!(
            action,
            Step::Tap { .. } | Step::TapPoint { .. } | Step::PressBack
        )
        .then_some(Self { trigger, action })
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
    pub popups: Vec<String>,
    pub steps: Vec<String>,
    /// Keywords and notes are written in this language.
    pub lang: Lang,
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
impl FeatureDraft {
    /// Reads the first scenario of a feature file (either language), keeping
    /// unrecognised sentences.
    pub fn parse(text: &str) -> Self {
        let mut draft = Self {
            lang: Lang::detect(text),
            ..Self::default()
        };
        let (mut in_scenario, mut in_background) = (false, false);
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
                continue;
            }
            if let Some((section, name, _)) = section(line) {
                match section {
                    Section::Feature => draft.feature = name.into(),
                    Section::Background => in_background = !in_scenario,
                    Section::Scenario => {
                        if in_scenario {
                            break;
                        }
                        in_scenario = true;
                        in_background = false;
                        draft.title = name.into();
                    }
                }
            } else if in_background {
                draft
                    .popups
                    .push(step_sentence(line).unwrap_or(line).into());
            } else if in_scenario {
                draft.steps.push(step_sentence(line).unwrap_or(line).into());
            } else if !draft.feature.is_empty() {
                draft.description.push(line.into());
            }
        }
        draft
    }
    /// The keyword and any problem for each popup rule.
    pub fn check_popups(&self) -> Vec<RowCheck> {
        self.popups
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let k = self.lang.keywords();
                let keyword = if i == 0 { k.given } else { k.and };
                if PopupRule::parse(s).is_some() {
                    RowCheck::Ok { keyword }
                } else {
                    RowCheck::Problem {
                        keyword,
                        message: self.lang.pick(
                            "Popup rule not recognised: whenever \"…\" appears, the user taps \"…\" (or presses the back button)",
                            "Aturan popup tidak dikenali: setiap kali muncul \"…\", pengguna tap \"…\" (atau menekan tombol kembali)",
                        ),
                    }
                }
            })
            .collect()
    }
    /// The keyword and any problem for each step.
    pub fn check_steps(&self) -> Vec<RowCheck> {
        let mut previous: Option<u8> = None;
        self.steps
            .iter()
            .map(|s| {
                let step = Step::parse(s);
                let kind = if step.is_precondition() {
                    0
                } else if step.is_outcome() {
                    2
                } else {
                    1
                };
                let k = self.lang.keywords();
                let keyword = match (previous == Some(kind), kind) {
                    (true, _) => k.and,
                    (false, 0) => k.given,
                    (false, 1) => k.when,
                    (false, _) => k.then,
                };
                previous = Some(kind);
                if s.trim().is_empty() {
                    RowCheck::Problem {
                        keyword,
                        message: self.lang.pick("Empty step", "Langkah kosong"),
                    }
                } else if let Step::Unsupported { .. } = step {
                    RowCheck::Problem {
                        keyword,
                        message: self.lang.pick(
                            "Sentence not recognised; the run will fail at this step",
                            "Kalimat tidak dikenali; runner akan gagal di langkah ini",
                        ),
                    }
                } else {
                    RowCheck::Ok { keyword }
                }
            })
            .collect()
    }
    /// Problems that stop the draft from being saved as a runnable scenario.
    pub fn blocking_problem(&self) -> Option<&'static str> {
        if self.title.trim().is_empty() {
            Some(
                self.lang
                    .pick("Scenario title is required", "Judul skenario wajib diisi"),
            )
        } else if self.steps.iter().all(|s| s.trim().is_empty()) {
            Some(
                self.lang
                    .pick("Scenario has no steps", "Skenario belum punya langkah"),
            )
        } else {
            None
        }
    }
    /// The feature text, with keywords and review notes like a recorded file.
    pub fn compose(&self) -> String {
        let k = self.lang.keywords();
        let mut out = format!(
            "# language: {}\n# {}\n{}: {}\n",
            self.lang.code(),
            self.lang.pick(
                "Written by waru. from a recording. Review it before use; replay it with Run in waru.",
                "Dibuat oleh waru dari rekaman. Tinjau sebelum dipakai; jalankan ulang dengan Run scenario di waru.",
            ),
            k.feature,
            single_line(&self.feature)
        );
        push_description(&mut out, &self.description);
        push_popups(&mut out, &self.popups, self.lang);
        out.push_str(&format!(
            "\n  {}: {}\n",
            k.scenario,
            single_line(self.title.trim())
        ));
        push_steps(&mut out, &self.steps, self.lang);
        out
    }
}
/// Description lines under the feature title; a line that would read as a
/// keyword is written as a list item.
pub(crate) fn push_description(out: &mut String, description: &[String]) {
    for line in description {
        let line = single_line(line.trim());
        if line.is_empty() {
            continue;
        }
        if RESERVED.is_match(&line) {
            out.push_str(&format!("  - {line}\n"));
        } else {
            out.push_str(&format!("  {line}\n"));
        }
    }
}
/// The background block of popup rules, if there are any.
pub(crate) fn push_popups(out: &mut String, popups: &[String], lang: Lang) {
    let popups: Vec<_> = popups.iter().filter(|s| !s.trim().is_empty()).collect();
    if !popups.is_empty() {
        let k = lang.keywords();
        out.push_str(&format!(
            "\n  # {}\n  {}:\n",
            lang.pick(
                "Popups that may appear at any time; the runner closes them whenever they show.",
                "Popup yang bisa muncul kapan saja; runner menutupnya setiap kali terlihat.",
            ),
            k.background
        ));
        for (i, rule) in popups.iter().enumerate() {
            let keyword = if i == 0 { k.given } else { k.and };
            out.push_str(&format!("    {keyword} {}\n", single_line(rule.trim())));
        }
    }
}
/// A scenario's steps with their keywords and review notes.
pub(crate) fn push_steps(out: &mut String, steps: &[String], lang: Lang) {
    let steps = FeatureDraft {
        steps: steps
            .iter()
            .filter(|s| !s.trim().is_empty())
            .map(|s| single_line(s.trim()))
            .collect(),
        lang,
        ..FeatureDraft::default()
    };
    for (sentence, check) in steps.steps.iter().zip(steps.check_steps()) {
        if let Some(note) = Step::parse(sentence).review_note(lang) {
            out.push_str(&format!("    # {note}\n"));
        }
        out.push_str(&format!("    {} {sentence}\n", check.keyword()));
    }
}
/// One problem found by [`Scenario::check_feature`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureProblem {
    /// 1-based line number; 0 for the whole file.
    pub line: usize,
    pub message: String,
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
            lang: Lang::default(),
        }
    }

    /// The scenario in the QA Gherkin standard, in its language: `Given` for
    /// preconditions, `When` for the first action, `Then` for the first expected
    /// result, `And` for each following step of the same kind.
    pub fn gherkin(&self) -> String {
        let draft = FeatureDraft {
            feature: self.feature.clone(),
            description: self.description.clone(),
            title: self.title.clone(),
            popups: self
                .popups
                .iter()
                .map(|r| r.sentence_in(self.lang))
                .collect(),
            steps: self
                .steps
                .iter()
                .map(|s| s.sentence_in(self.lang))
                .collect(),
            lang: self.lang,
        };
        let mut out = draft.compose();
        if self.steps.is_empty() {
            out.push_str(&format!(
                "    # {}\n",
                self.lang
                    .pick("No steps recorded yet.", "Belum ada langkah yang terekam.")
            ));
        } else if !self.steps.iter().any(Step::is_outcome) {
            out.push_str(&format!(
                "    # {}\n",
                self.lang.pick(
                    "Add an expected result, for example: Then text \"…\" is visible",
                    "Tambahkan hasil yang diharapkan, misalnya: Maka teks \"…\" terlihat",
                )
            ));
        }
        out
    }

    /// Reads the first scenario of a feature file (either language). App bindings
    /// are not part of the readable file; merge them from `scenario.json`.
    pub fn parse_feature(text: &str) -> Self {
        let mut scenario = Self {
            schema_version: 1,
            feature: String::new(),
            description: vec![],
            title: String::new(),
            steps: vec![],
            apps: BTreeMap::new(),
            popups: vec![],
            lang: Lang::detect(text),
        };
        let mut in_scenario = false;
        let mut in_background = false;
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
                continue;
            }
            if let Some((section, name, _)) = section(line) {
                match section {
                    Section::Feature => scenario.feature = name.into(),
                    Section::Background => in_background = !in_scenario,
                    Section::Scenario => {
                        if in_scenario {
                            break;
                        }
                        in_scenario = true;
                        in_background = false;
                        scenario.title = name.into();
                    }
                }
            } else if in_background {
                if let Some(rule) = step_sentence(line).and_then(PopupRule::parse) {
                    scenario.popups.push(rule);
                }
            } else if in_scenario && let Some(sentence) = step_sentence(line) {
                scenario.steps.push(Step::parse(sentence));
            } else if !in_scenario && !scenario.feature.is_empty() {
                scenario.description.push(line.into());
            }
        }
        scenario
    }
    /// Problems in an edited `.id.feature`, per line (1-based; 0 = whole file), that
    /// would make a replay skip or fail a step. Uses the same rules as `parse_feature`.
    pub fn check_feature(text: &str) -> Vec<FeatureProblem> {
        let lang = Lang::detect(text);
        let mut problems = Vec::new();
        let mut problem = |line: usize, en: &str, id: &str| {
            problems.push(FeatureProblem {
                line,
                message: lang.pick_owned(en, id),
            })
        };
        let (mut scenarios, mut steps, mut feature, mut background) = (0, 0, false, false);
        for (index, line) in text.lines().map(str::trim).enumerate() {
            let line_no = index + 1;
            if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
                continue;
            }
            match section(line).map(|(s, ..)| s) {
                Some(Section::Feature) => feature = true,
                Some(Section::Background) => background = scenarios == 0,
                Some(Section::Scenario) => {
                    background = false;
                    scenarios += 1;
                    if scenarios == 2 {
                        problem(
                            line_no,
                            "Only the first Scenario is run",
                            "Hanya Skenario pertama yang dijalankan",
                        );
                    }
                }
                None if background => {
                    if step_sentence(line).and_then(PopupRule::parse).is_none() {
                        problem(
                            line_no,
                            "Popup rule not recognised: write whenever \"…\" appears, the user taps \"…\" (or presses the back button)",
                            "Aturan popup tidak dikenali: tulis setiap kali muncul \"…\", pengguna tap \"…\" (atau menekan tombol kembali)",
                        );
                    }
                }
                None if scenarios == 0 => {
                    if !feature {
                        problem(
                            line_no,
                            "Text before Feature: is ignored",
                            "Teks sebelum Fitur: diabaikan",
                        );
                    }
                }
                None if scenarios == 1 => match step_sentence(line) {
                    Some(sentence) => {
                        steps += 1;
                        if let Step::Unsupported { .. } = Step::parse(sentence) {
                            problem(
                                line_no,
                                "Sentence not recognised; the run will fail at this step",
                                "Kalimat tidak dikenali; runner akan gagal di langkah ini",
                            );
                        }
                    }
                    None => problem(
                        line_no,
                        "Not a step: start it with Given, When, Then, And or But (this line is ignored)",
                        "Bukan langkah: awali dengan Diasumsikan, Ketika, Maka, Dan atau Tapi (baris ini diabaikan)",
                    ),
                },
                None => {}
            }
        }
        if scenarios == 0 {
            problem(0, "No Scenario: line", "Tidak ada baris Skenario:");
        } else if steps == 0 {
            problem(0, "Scenario has no steps", "Skenario belum punya langkah");
        }
        problems
    }
    pub fn json(&self) -> String {
        serde_json::to_string_pretty(self).expect("serializable scenario")
    }
    /// Loads a saved recording's scenario for replay. The readable
    /// `scenario.id.feature` is the source of truth (QA may have edited it);
    /// `scenario.json` only adds platform bindings such as app packages.
    pub fn load_dir(directory: &Path) -> crate::Result<Self> {
        let io = |e: std::io::Error| crate::InspectError::new("replay", e.to_string());
        let text = fs::read_to_string(directory.join("scenario.id.feature")).map_err(io)?;
        let mut scenario = Self::parse_feature(&text);
        if let Ok(json) = fs::read_to_string(directory.join("scenario.json"))
            && let Ok(saved) = serde_json::from_str::<Self>(&json)
        {
            scenario.apps = saved.apps;
        }
        if scenario.steps.is_empty() {
            return Err(crate::InspectError::new(
                "replay",
                "Scenario has no steps to run",
            ));
        }
        Ok(scenario)
    }
    /// Saves an edited `scenario.id.feature` and refreshes `scenario.json` from it,
    /// keeping the app bindings recorded there.
    pub fn save_feature(directory: &Path, text: &str) -> crate::Result<Self> {
        let io = |e: std::io::Error| crate::InspectError::new("session_io", e.to_string());
        let mut scenario = Self::parse_feature(text);
        if let Ok(json) = fs::read_to_string(directory.join("scenario.json"))
            && let Ok(saved) = serde_json::from_str::<Self>(&json)
        {
            scenario.apps = saved.apps;
        }
        fs::write(directory.join("scenario.id.feature"), text).map_err(io)?;
        fs::write(directory.join("scenario.json"), scenario.json()).map_err(io)?;
        Ok(scenario)
    }
    /// Regenerates `scenario.id.feature` and `scenario.json` from `session.json`.
    pub fn rebuild_dir(directory: &Path) -> crate::Result<Self> {
        let io = |e: std::io::Error| crate::InspectError::new("session_io", e.to_string());
        let json = fs::read_to_string(directory.join("session.json")).map_err(io)?;
        let session: ManualSession = serde_json::from_str(&json)
            .map_err(|e| crate::InspectError::new("session_io", e.to_string()))?;
        let scenario = Self::from_session(&session);
        fs::write(directory.join("scenario.id.feature"), scenario.gherkin()).map_err(io)?;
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
        let text = scenario.gherkin();
        let draft = FeatureDraft::parse(&text);
        assert_eq!(draft.title, "Buka explore");
        assert_eq!(draft.popups.len(), 1);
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
        edited.popups[0] = "kalau ada popup tutup".into();
        assert!(matches!(edited.check_popups()[0], RowCheck::Problem { .. }));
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
        let mut scenario = scenario;
        scenario.lang = Lang::Id;
        let g = scenario.gherkin();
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
            for lang in Lang::ALL {
                let sentence = step.sentence_in(lang);
                assert_eq!(Step::parse(&sentence), step, "{sentence}");
            }
            assert_ne!(step.sentence_in(Lang::En), step.sentence_in(Lang::Id));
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
        assert_eq!(s.lang, Lang::En);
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
        // Translating a file keeps its steps and its run fingerprint.
        let mut indonesian = s.clone();
        indonesian.lang = Lang::Id;
        let text = indonesian.gherkin();
        assert!(
            text.starts_with("# language: id\n")
                && text.contains("  Skenario: Open the classroom\n"),
            "{text}"
        );
        let back = Scenario::parse_feature(&text);
        assert_eq!(
            (back.lang, &back.steps, &back.popups),
            (Lang::Id, &s.steps, &s.popups)
        );
        assert_eq!(back.fingerprint(), s.fingerprint());
        // The draft editor keeps the file's language.
        let draft = FeatureDraft::parse(english);
        assert_eq!(draft.lang, Lang::En);
        assert_eq!(draft.check_steps()[0].keyword(), "Given");
        assert!(
            draft
                .compose()
                .contains("\n  Background:\n    Given whenever")
        );
        // Files without a language line: by their first keyword, else Indonesian.
        assert_eq!(Lang::detect("Feature: A\n"), Lang::En);
        assert_eq!(Lang::detect("Fitur: A\n"), Lang::Id);
        assert_eq!(Lang::detect(""), Lang::Id);
        assert_eq!(Lang::detect("#language: en\nFitur: A"), Lang::En);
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
        let mut scenario = Scenario::from_session(&s);
        scenario.lang = Lang::Id;
        let g = scenario.gherkin();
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
            .sentence_in(Lang::Id)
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
            rule.sentence_in(Lang::Id),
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
            feature: "Explore".into(),
            description: vec!["Explore Shops tampil".into()],
            title: "Buka Explore Shops".into(),
            steps: vec![Step::Tap {
                target: Selector::text("Explore"),
            }],
            apps: BTreeMap::new(),
            popups: vec![rule, tap],
            lang: Lang::Id,
        };
        let text = scenario.gherkin();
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
        let sentence = optional.sentence_in(Lang::Id);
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
