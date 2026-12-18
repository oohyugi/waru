//! Language packs: Gherkin keywords, element phrases, step sentences and
//! messages as data (`crates/waru-core/lang/<code>.toml`).
//!
//! English is the base language: feature files on disk, run reports and step
//! fingerprints always use it. Another pack only changes how steps read inside
//! waru. (editor rows, recording output, run results). Every pack is accepted
//! when reading, so a sentence typed in any language becomes the same [`Step`].
//! Adding a language is adding a pack file to [`BUILT_IN`].
use crate::{
    gherkin::StepKeyword,
    scenario::{Direction, Match, Selector, Step},
};
use regex::{Captures, Regex};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{collections::HashMap, sync::LazyLock};

/// Built-in packs; English first.
const BUILT_IN: [&str; 2] = [
    include_str!("../lang/en.toml"),
    include_str!("../lang/id.toml"),
];

/// A language: an index into the loaded packs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Lang(usize);

impl Lang {
    /// English, the base language of files on disk.
    pub const EN: Self = Self(0);
    /// Bahasa Indonesia.
    pub const ID: Self = Self(1);
    pub fn all() -> impl Iterator<Item = Self> {
        (0..PACKS.len()).map(Self)
    }
    fn pack(self) -> &'static Pack {
        &PACKS[self.0]
    }
    /// Gherkin `# language:` code.
    pub fn code(self) -> &'static str {
        &self.pack().code
    }
    /// The language's own name, for pickers.
    pub fn name(self) -> &'static str {
        &self.pack().name
    }
    pub fn from_code(code: &str) -> Option<Self> {
        Self::all().find(|l| l.code().eq_ignore_ascii_case(code.trim()))
    }
    /// The language a feature text is written in: its `# language:` line, else
    /// its first section keyword; English when it has neither.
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
        Self::EN
    }
    pub fn keywords(self) -> &'static Keywords {
        &self.pack().keywords
    }
    /// A message or file note; English when this pack lacks it.
    pub fn msg(self, key: &str) -> &'static str {
        self.pack()
            .messages
            .get(key)
            .or_else(|| Self::EN.pack().messages.get(key))
            .map_or("", String::as_str)
    }
    /// How `target` reads in this language (`text "Login"`).
    pub fn phrase(self, target: &Selector) -> String {
        let pack = self.pack();
        pack.targets[kind_index(target.by)][0].replace("{v}", &target.value)
    }
    fn direction(self, direction: Direction) -> &'static str {
        let d = &self.pack().directions;
        match direction {
            Direction::Up => &d.up,
            Direction::Down => &d.down,
            Direction::Left => &d.left,
            Direction::Right => &d.right,
        }
    }
    /// The step's sentence in this language, without its Gherkin keyword.
    pub fn sentence(self, step: &Step) -> String {
        let pack = self.pack();
        let mut v = Values::default();
        let kind = match step {
            Step::OpenApp { app } => {
                v.app = Some(app.clone());
                Kind::OpenApp
            }
            Step::Tap { target } => {
                v.target = Some(self.phrase(target));
                Kind::Tap
            }
            Step::LongPress { target } => {
                v.target = Some(self.phrase(target));
                Kind::LongPress
            }
            Step::ScrollTo {
                direction: None,
                target,
                ..
            } => {
                v.target = Some(self.phrase(target));
                Kind::ScrollTo
            }
            Step::ScrollTo {
                direction: Some(d),
                anchor,
                target,
            } => {
                v.direction = Some(self.direction(*d).into());
                v.anchor = anchor.as_ref().map(|a| self.phrase(a));
                v.target = Some(self.phrase(target));
                Kind::SwipeToFind
            }
            Step::Swipe { direction } => {
                v.direction = Some(self.direction(*direction).into());
                Kind::Swipe
            }
            Step::EnterText {
                target: Some(t),
                value,
            } => {
                v.target = Some(self.phrase(t));
                v.value = Some(value.clone());
                Kind::EnterText
            }
            Step::EnterText {
                target: None,
                value,
            } => {
                v.value = Some(value.clone());
                Kind::TypeText
            }
            Step::PressBack => Kind::Back,
            Step::PressHome => Kind::Home,
            Step::Visible { target } => {
                v.target = Some(self.phrase(target));
                Kind::Visible
            }
            Step::TapPoint { x, y } => {
                v.x = Some(format!("{:.0}", x * 100.));
                v.y = Some(format!("{:.0}", y * 100.));
                Kind::TapPoint
            }
            Step::Optional { trigger, then } => {
                v.action = Some(self.sentence(then));
                v.trigger = Some(self.phrase(trigger));
                Kind::Optional
            }
            Step::Unsupported { sentence } => return sentence.clone(),
        };
        write(&pack.steps[kind as usize][0], &v)
    }
    /// A popup rule's sentence: whenever `trigger` appears, `action`.
    pub fn popup_sentence(self, trigger: &Selector, action: &Step) -> String {
        let v = Values {
            trigger: Some(self.phrase(trigger)),
            action: Some(self.sentence(action)),
            ..Values::default()
        };
        write(&self.pack().steps[Kind::Popup as usize][0], &v)
    }
}
impl Serialize for Lang {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.code())
    }
}
impl<'de> Deserialize<'de> for Lang {
    /// An unknown code reads as English.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let code = String::deserialize(d)?;
        Ok(Self::from_code(&code).unwrap_or_default())
    }
}

/// Reads a step sentence in any language. `None` when no pack knows it.
pub(crate) fn parse_step(sentence: &str) -> Option<Step> {
    PACKS.iter().find_map(|pack| {
        pack.rules
            .iter()
            .find_map(|(kind, re)| re.captures(sentence).and_then(|c| build(*kind, pack, &c)))
    })
}
/// Reads a popup rule sentence in any language.
pub(crate) fn parse_popup(sentence: &str) -> Option<(Selector, Step)> {
    PACKS.iter().find_map(|pack| {
        let c = pack.popup.iter().find_map(|re| re.captures(sentence))?;
        let action = closing_action(&c["action"])?;
        Some((element(pack, &c, "trigger")?, action))
    })
}
/// A direction word in any language.
pub(crate) fn direction_from_word(word: &str) -> Option<Direction> {
    PACKS.iter().find_map(|p| {
        let d = &p.directions;
        [
            (&d.up, Direction::Up),
            (&d.down, Direction::Down),
            (&d.left, Direction::Left),
            (&d.right, Direction::Right),
        ]
        .into_iter()
        .find(|(w, _)| w.as_str() == word)
        .map(|(_, d)| d)
    })
}

/// Gherkin keywords of one language; the first of each is written.
#[derive(Deserialize)]
pub struct Keywords {
    pub feature: Vec<String>,
    pub background: Vec<String>,
    pub scenario: Vec<String>,
    /// `Example`, the other name of `Scenario`; a pack without its own writes `Example`.
    #[serde(default)]
    pub example: Vec<String>,
    /// `Scenario Outline` and `Scenario Template`.
    #[serde(default)]
    pub outline: Vec<String>,
    /// `Examples` and `Scenarios`.
    #[serde(default)]
    pub examples: Vec<String>,
    #[serde(default)]
    pub rule: Vec<String>,
    pub given: Vec<String>,
    pub when: Vec<String>,
    pub then: Vec<String>,
    pub and: Vec<String>,
    pub but: Vec<String>,
    /// Other words that must not start a description line.
    #[serde(default)]
    pub other: Vec<String>,
}
impl Keywords {
    pub fn feature(&self) -> &str {
        &self.feature[0]
    }
    pub fn background(&self) -> &str {
        &self.background[0]
    }
    pub fn scenario(&self) -> &str {
        &self.scenario[0]
    }
    pub fn example(&self) -> &str {
        self.example.first().map_or("Example", String::as_str)
    }
    pub fn outline(&self) -> &str {
        self.outline
            .first()
            .map_or("Scenario Outline", String::as_str)
    }
    pub fn examples(&self) -> &str {
        self.examples.first().map_or("Examples", String::as_str)
    }
    pub fn rule(&self) -> &str {
        self.rule.first().map_or("Rule", String::as_str)
    }
    pub fn given(&self) -> &str {
        &self.given[0]
    }
    pub fn when(&self) -> &str {
        &self.when[0]
    }
    pub fn then(&self) -> &str {
        &self.then[0]
    }
    pub fn and(&self) -> &str {
        &self.and[0]
    }
    pub fn but(&self) -> &str {
        &self.but[0]
    }
    /// The written word of a step keyword; `*` for [`StepKeyword::Star`],
    /// nothing for a line without one.
    pub fn step(&self, keyword: StepKeyword) -> &str {
        match keyword {
            StepKeyword::Given => self.given(),
            StepKeyword::When => self.when(),
            StepKeyword::Then => self.then(),
            StepKeyword::And => self.and(),
            StepKeyword::But => self.but(),
            StepKeyword::Star => "*",
            StepKeyword::Missing => "",
        }
    }
    fn steps(&self) -> impl Iterator<Item = &String> {
        [&self.given, &self.when, &self.then, &self.and, &self.but]
            .into_iter()
            .flatten()
    }
    fn sections(&self) -> impl Iterator<Item = (Section, &String)> {
        [
            (Section::Feature, &self.feature),
            (Section::Background, &self.background),
            (Section::Scenario, &self.scenario),
            (Section::Example, &self.example),
            (Section::Outline, &self.outline),
            (Section::Examples, &self.examples),
            (Section::Rule, &self.rule),
        ]
        .into_iter()
        .flat_map(|(s, words)| words.iter().map(move |w| (s, w)))
    }
}

/// A section header, in any language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    Feature,
    Background,
    Scenario,
    Example,
    Outline,
    Examples,
    Rule,
}
/// `Feature: Login` → (Feature, "Login", EN); `Fitur: Login` → (…, ID).
pub(crate) fn section(line: &str) -> Option<(Section, &str, Lang)> {
    Lang::all().find_map(|lang| {
        lang.keywords().sections().find_map(|(section, word)| {
            let rest = line.strip_prefix(word.as_str())?.strip_prefix(':')?;
            Some((section, rest.trim(), lang))
        })
    })
}
/// A step line in any language: its keyword and the sentence after it.
pub(crate) fn step_line(line: &str) -> Option<(StepKeyword, &str)> {
    static KEYWORD: LazyLock<Regex> = LazyLock::new(|| {
        let words = alternation(PACKS.iter().flat_map(|p| p.keywords.steps()));
        Regex::new(&format!(r"^({words}|\*)\s+(.*)$")).unwrap()
    });
    let c = KEYWORD.captures(line)?;
    let word = c.get(1).unwrap().as_str();
    let keyword = if word == "*" {
        StepKeyword::Star
    } else {
        PACKS.iter().find_map(|p| {
            let k = &p.keywords;
            [
                (&k.given, StepKeyword::Given),
                (&k.when, StepKeyword::When),
                (&k.then, StepKeyword::Then),
                (&k.and, StepKeyword::And),
                (&k.but, StepKeyword::But),
            ]
            .into_iter()
            .find(|(words, _)| words.iter().any(|w| w == word))
            .map(|(_, keyword)| keyword)
        })?
    };
    Some((keyword, c.get(2).unwrap().as_str()))
}
/// Whether a description line would read as Gherkin and must be escaped.
pub(crate) fn reserved(line: &str) -> bool {
    static RESERVED: LazyLock<Regex> = LazyLock::new(|| {
        let words = alternation(PACKS.iter().flat_map(|p| {
            let k = &p.keywords;
            k.steps()
                .chain(k.sections().map(|(_, w)| w))
                .chain(&k.other)
        }));
        Regex::new(&format!(r"^(?:{words}|\*|#|@)")).unwrap()
    });
    RESERVED.is_match(line)
}
fn alternation<'a>(words: impl Iterator<Item = &'a String>) -> String {
    let mut words: Vec<_> = words.map(|w| regex::escape(w)).collect();
    // Longer first, so `Scenario Outline` wins over `Scenario`.
    words.sort_by_key(|w| std::cmp::Reverse(w.len()));
    words.join("|")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Optional,
    TapPoint,
    OpenApp,
    Tap,
    LongPress,
    ScrollTo,
    SwipeToFind,
    Swipe,
    EnterText,
    TypeText,
    Back,
    Home,
    Visible,
    Popup,
}
/// Kinds in reading order: an optional step before the action it wraps, a
/// position before a plain tap (`position` would read as an element kind).
const READ_ORDER: [Kind; 13] = [
    Kind::Optional,
    Kind::TapPoint,
    Kind::OpenApp,
    Kind::Tap,
    Kind::LongPress,
    Kind::ScrollTo,
    Kind::SwipeToFind,
    Kind::Swipe,
    Kind::EnterText,
    Kind::TypeText,
    Kind::Back,
    Kind::Home,
    Kind::Visible,
];
const MATCH_ORDER: [Match; 5] = [
    Match::Text,
    Match::TextContains,
    Match::Label,
    Match::LabelContains,
    Match::Tab,
];
fn kind_index(by: Match) -> usize {
    MATCH_ORDER.iter().position(|m| *m == by).unwrap()
}

struct Pack {
    code: String,
    name: String,
    keywords: Keywords,
    /// Templates per [`MATCH_ORDER`].
    targets: [Vec<String>; 5],
    /// The words before the quote of each target template, per [`MATCH_ORDER`].
    prefixes: [Vec<Regex>; 5],
    directions: Directions,
    /// Templates per [`Kind`].
    steps: Vec<Vec<String>>,
    rules: Vec<(Kind, Regex)>,
    popup: Vec<Regex>,
    messages: HashMap<String, String>,
}
#[derive(Deserialize)]
struct Directions {
    up: String,
    down: String,
    left: String,
    right: String,
}
#[derive(Deserialize)]
struct PackFile {
    code: String,
    name: String,
    keywords: Keywords,
    targets: Targets,
    directions: Directions,
    steps: Steps,
    #[serde(default)]
    messages: HashMap<String, String>,
}
#[derive(Deserialize)]
struct Targets {
    text: Vec<String>,
    text_contains: Vec<String>,
    label: Vec<String>,
    label_contains: Vec<String>,
    tab: Vec<String>,
}
#[derive(Deserialize)]
struct Steps {
    optional: Vec<String>,
    tap_point: Vec<String>,
    open_app: Vec<String>,
    tap: Vec<String>,
    long_press: Vec<String>,
    scroll_to: Vec<String>,
    swipe_to_find: Vec<String>,
    swipe: Vec<String>,
    enter_text: Vec<String>,
    type_text: Vec<String>,
    back: Vec<String>,
    home: Vec<String>,
    visible: Vec<String>,
    popup: Vec<String>,
}

static PACKS: LazyLock<Vec<Pack>> = LazyLock::new(|| {
    BUILT_IN
        .iter()
        .map(|text| {
            let file: PackFile = toml::from_str(text).expect("valid language pack");
            Pack::new(file)
        })
        .collect()
});

impl Pack {
    fn new(f: PackFile) -> Self {
        let t = f.targets;
        let targets = [t.text, t.text_contains, t.label, t.label_contains, t.tab];
        let prefixes = targets.clone().map(|templates| {
            templates
                .iter()
                .filter_map(|t| {
                    let prefix = t.strip_suffix("\"{v}\"").expect("target ends with \"{v}\"");
                    (!prefix.is_empty())
                        .then(|| Regex::new(&format!("^(?:{})$", pattern(prefix, ""))).unwrap())
                })
                .collect()
        });
        let s = f.steps;
        let steps = vec![
            s.optional,
            s.tap_point,
            s.open_app,
            s.tap,
            s.long_press,
            s.scroll_to,
            s.swipe_to_find,
            s.swipe,
            s.enter_text,
            s.type_text,
            s.back,
            s.home,
            s.visible,
            s.popup,
        ];
        assert!(
            steps.iter().all(|t| !t.is_empty()),
            "every step has a template"
        );
        // Every target prefix, longest first.
        let mut all: Vec<&String> = targets.iter().flatten().collect();
        all.sort_by_key(|t| std::cmp::Reverse(t.len()));
        let by = all
            .iter()
            .filter_map(|t| t.strip_suffix("\"{v}\"").filter(|p| !p.is_empty()))
            .map(|p| pattern(p, ""))
            .collect::<Vec<_>>()
            .join("|");
        let compile = |template: &str| {
            Regex::new(&format!("^{}$", pattern(template, &by))).expect("valid step template")
        };
        let rules = READ_ORDER
            .iter()
            .flat_map(|kind| steps[*kind as usize].iter().map(move |t| (*kind, t)))
            .map(|(kind, t)| (kind, compile(t)))
            .collect();
        let popup = steps[Kind::Popup as usize]
            .iter()
            .map(|t| compile(t))
            .collect();
        Self {
            code: f.code,
            name: f.name,
            keywords: f.keywords,
            targets,
            prefixes,
            directions: f.directions,
            steps,
            rules,
            popup,
            messages: f.messages,
        }
    }
}

/// Element kinds QA may name before a target (`the button`, `menu navbar`);
/// they do not change the search.
const KIND_WORDS: &str = r"(?:[\p{Ll}-]+ )*?";

/// A template as a regular expression; `by` is the alternation of every target
/// prefix of the pack.
fn pattern(template: &str, by: &str) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(c) = rest.chars().next() {
        if c == '{'
            && let Some(end) = rest.find('}')
        {
            let name = &rest[1..end];
            out.push_str(&match name {
                "target" | "anchor" | "trigger" => {
                    format!(r#"{KIND_WORDS}(?P<{name}_by>{by})?"(?P<{name}>[^"]*)""#)
                }
                "x" | "y" => format!(r"(?P<{name}>\d+)"),
                "action" => "(?P<action>.*)".into(),
                _ => format!(r#"(?P<{name}>[^"]*)"#),
            });
            rest = &rest[end + 1..];
            continue;
        }
        match c {
            '[' => out.push_str("(?:"),
            ']' => out.push_str(")?"),
            '…' => out.push_str(".*"),
            c => out.push_str(&regex::escape(&c.to_string())),
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[derive(Default)]
struct Values {
    target: Option<String>,
    anchor: Option<String>,
    trigger: Option<String>,
    app: Option<String>,
    value: Option<String>,
    direction: Option<String>,
    x: Option<String>,
    y: Option<String>,
    action: Option<String>,
}
impl Values {
    fn get(&self, name: &str) -> Option<&str> {
        match name {
            "target" => &self.target,
            "anchor" => &self.anchor,
            "trigger" => &self.trigger,
            "app" => &self.app,
            "value" | "text" => &self.value,
            "direction" => &self.direction,
            "x" => &self.x,
            "y" => &self.y,
            "action" => &self.action,
            _ => &None,
        }
        .as_deref()
    }
}
/// Fills a template. An optional `[…]` part is written only when every value
/// in it is known (and never when it holds none).
fn write(template: &str, v: &Values) -> String {
    fn fill(part: &str, v: &Values) -> Option<String> {
        let mut out = String::new();
        let mut rest = part;
        let mut filled = false;
        while let Some(start) = rest.find('{') {
            let end = rest[start..].find('}')? + start;
            out.push_str(&rest[..start]);
            out.push_str(v.get(&rest[start + 1..end])?);
            filled = true;
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        Some(if filled { out } else { String::new() })
    }
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('[') {
        out.push_str(&fill_required(&rest[..start], v));
        let end = rest[start..].find(']').map_or(rest.len(), |e| e + start);
        out.push_str(&fill(&rest[start + 1..end], v).unwrap_or_default());
        rest = rest.get(end + 1..).unwrap_or("");
    }
    out.push_str(&fill_required(rest, v));
    out
}
fn fill_required(part: &str, v: &Values) -> String {
    let mut out = String::new();
    let mut rest = part;
    while let Some(start) = rest.find('{') {
        let Some(end) = rest[start..].find('}').map(|e| e + start) else {
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str(v.get(&rest[start + 1..end]).unwrap_or(""));
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The element captured as `name` (and `name_by`).
fn element(pack: &Pack, c: &Captures, name: &str) -> Option<Selector> {
    let value = c.name(name)?.as_str().to_string();
    let words = c.name(&format!("{name}_by")).map_or("", |m| m.as_str());
    let by = if words.is_empty() {
        Match::Label
    } else {
        // The most specific kind that reads these words.
        [
            Match::TextContains,
            Match::LabelContains,
            Match::Text,
            Match::Tab,
        ]
        .into_iter()
        .find(|by| {
            pack.prefixes[kind_index(*by)]
                .iter()
                .any(|re| re.is_match(words))
        })?
    };
    Some(Selector { by, value })
}
/// A step that can close a popup.
fn closing_action(sentence: &str) -> Option<Step> {
    let action = parse_step(sentence)?;
    matches!(
        action,
        Step::Tap { .. } | Step::TapPoint { .. } | Step::PressBack
    )
    .then_some(action)
}
fn build(kind: Kind, pack: &Pack, c: &Captures) -> Option<Step> {
    let target = || element(pack, c, "target");
    let text = |name: &str| c.name(name).map(|m| m.as_str().to_string());
    Some(match kind {
        Kind::Optional => Step::Optional {
            trigger: element(pack, c, "trigger")?,
            then: Box::new(closing_action(&c["action"])?),
        },
        Kind::TapPoint => Step::TapPoint {
            x: c["x"].parse::<f32>().ok()? / 100.,
            y: c["y"].parse::<f32>().ok()? / 100.,
        },
        Kind::OpenApp => Step::OpenApp { app: text("app")? },
        Kind::Tap => Step::Tap { target: target()? },
        Kind::LongPress => Step::LongPress { target: target()? },
        Kind::ScrollTo => Step::ScrollTo {
            direction: None,
            anchor: None,
            target: target()?,
        },
        Kind::SwipeToFind => Step::ScrollTo {
            direction: Some(direction_from_word(&c["direction"])?),
            anchor: c.name("anchor").and_then(|_| element(pack, c, "anchor")),
            target: target()?,
        },
        Kind::Swipe => Step::Swipe {
            direction: direction_from_word(&c["direction"])?,
        },
        Kind::EnterText => Step::EnterText {
            target: Some(target()?),
            value: text("value")?,
        },
        Kind::TypeText => Step::EnterText {
            target: None,
            value: text("value")?,
        },
        Kind::Back => Step::PressBack,
        Kind::Home => Step::PressHome,
        // `the page "Home" is shown`: the page shows its title.
        Kind::Visible => match text("text") {
            Some(title) => Step::Visible {
                target: Selector::text(title),
            },
            None => Step::Visible { target: target()? },
        },
        Kind::Popup => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_load_and_templates_write_what_they_read() {
        assert_eq!(Lang::EN.code(), "en");
        assert_eq!(Lang::ID.code(), "id");
        assert_eq!(Lang::from_code("ID"), Some(Lang::ID));
        for lang in Lang::all() {
            let pack = lang.pack();
            // The written form of every template list is also read.
            for (kind, templates) in READ_ORDER.iter().zip(&pack.steps) {
                assert!(
                    pack.rules.iter().any(|(k, _)| k == kind),
                    "{} {kind:?}",
                    lang.code()
                );
                assert!(!templates[0].contains('…'), "{}", templates[0]);
            }
            for key in Lang::EN.pack().messages.keys() {
                assert!(!lang.msg(key).is_empty(), "{} {key}", lang.code());
            }
        }
    }

    #[test]
    fn optional_words_are_written_only_with_their_value() {
        let t = r#"the user swipes "{direction}"[ on {anchor}] to find {target}[ on …]"#;
        let mut v = Values {
            direction: Some("up".into()),
            target: Some("text \"B\"".into()),
            ..Values::default()
        };
        assert_eq!(write(t, &v), r#"the user swipes "up" to find text "B""#);
        v.anchor = Some("text \"A\"".into());
        assert_eq!(
            write(t, &v),
            r#"the user swipes "up" on text "A" to find text "B""#
        );
    }
}
