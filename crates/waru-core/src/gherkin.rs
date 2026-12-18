//! Gherkin documents: one parser, one tree, one writer.
//!
//! [`parse`] reads a `.feature` text in any language pack into a [`Document`]:
//! `Feature`, `Rule`, `Background`, `Scenario` / `Example` / `Scenario Outline`,
//! `Examples`, steps with their doc string or data table, tags, descriptions and
//! comments, each with its line number. [`Document::compose`] writes it back in
//! one language. For any valid file, `parse → compose → parse` gives the same
//! tree, so nothing a person wrote is lost when waru. saves the file.
//!
//! The feature model ([`crate::feature::FeatureDoc`]), the scenario editor
//! ([`crate::scenario::FeatureDraft`]) and the runner
//! ([`crate::scenario::Scenario`]) all read files through this module.
//!
//! Text that is not valid Gherkin is kept where waru. kept it before (a line in a
//! scenario that has no step keyword stays a step without one) and reported as
//! a [`ParseError`].
use crate::{
    lang::{Lang, Section, reserved, section, step_line},
    scenario::{PopupRule, Step, single_line},
};

/// A line number (1-based). Equal to every other line number, so trees compare
/// by content: a file whose lines moved still holds the same tree.
#[derive(Clone, Copy, Debug, Default)]
pub struct Line(pub usize);
impl PartialEq for Line {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl Eq for Line {}

/// The keyword in front of a step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepKeyword {
    #[default]
    Given,
    When,
    Then,
    And,
    But,
    /// `*`
    Star,
    /// A line in a scenario without a step keyword (not valid Gherkin; kept).
    Missing,
}

/// Which scenario keyword a scenario was written with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScenarioKind {
    #[default]
    Scenario,
    /// `Example:`, the other name of `Scenario:`.
    Example,
    /// `Scenario Outline:` / `Scenario Template:`.
    Outline,
}

/// The fence of a doc string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fence {
    /// `"""`
    #[default]
    Quotes,
    /// ```` ``` ````
    Backticks,
}
impl Fence {
    pub fn text(self) -> &'static str {
        match self {
            Self::Quotes => "\"\"\"",
            Self::Backticks => "```",
        }
    }
    fn escaped(self) -> &'static str {
        match self {
            Self::Quotes => "\\\"\\\"\\\"",
            Self::Backticks => "\\`\\`\\`",
        }
    }
    fn of(line: &str) -> Option<Self> {
        [Self::Quotes, Self::Backticks]
            .into_iter()
            .find(|f| line.starts_with(f.text()))
    }
}

/// A row of a data table or of an `Examples` table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableRow {
    pub comments: Vec<String>,
    pub cells: Vec<String>,
    pub line: Line,
}
impl TableRow {
    pub fn new(cells: Vec<String>) -> Self {
        Self {
            cells,
            ..Self::default()
        }
    }
}

/// What a step carries below its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepArgument {
    DocString {
        fence: Fence,
        /// Written right after the opening fence (`"""json`); may be empty.
        media_type: String,
        /// Lines joined by `\n`, without the step's indentation.
        content: String,
    },
    DataTable(Vec<TableRow>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepNode {
    pub comments: Vec<String>,
    pub keyword: StepKeyword,
    /// The sentence after the keyword (the whole line for [`StepKeyword::Missing`]).
    pub text: String,
    pub argument: Option<StepArgument>,
    pub line: Line,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Examples {
    pub comments: Vec<String>,
    pub tags: Vec<String>,
    pub name: String,
    pub description: Vec<String>,
    /// The header row first, then one row per example.
    pub table: Vec<TableRow>,
    pub line: Line,
}
impl Examples {
    /// Column names (the header row).
    pub fn header(&self) -> &[String] {
        self.table.first().map_or(&[], |r| &r.cells)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scenario {
    pub comments: Vec<String>,
    pub tags: Vec<String>,
    pub kind: ScenarioKind,
    pub name: String,
    pub description: Vec<String>,
    pub steps: Vec<StepNode>,
    pub examples: Vec<Examples>,
    /// Comments written after the steps (waru.'s own notes, such as the draft
    /// note). Only written: a parsed comment belongs to the node after it.
    pub trailing: Vec<String>,
    pub line: Line,
}
impl Scenario {
    /// An outline: written as one, or holding examples.
    pub fn is_outline(&self) -> bool {
        self.kind == ScenarioKind::Outline || !self.examples.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Background {
    pub comments: Vec<String>,
    pub name: String,
    pub description: Vec<String>,
    pub steps: Vec<StepNode>,
    pub line: Line,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rule {
    pub comments: Vec<String>,
    pub tags: Vec<String>,
    pub name: String,
    pub description: Vec<String>,
    pub background: Option<Background>,
    pub scenarios: Vec<Scenario>,
    pub line: Line,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Feature {
    pub comments: Vec<String>,
    pub tags: Vec<String>,
    pub name: String,
    pub description: Vec<String>,
    pub background: Option<Background>,
    /// Scenarios outside any rule; Gherkin puts them before the first rule.
    pub scenarios: Vec<Scenario>,
    pub rules: Vec<Rule>,
    pub line: Line,
}
impl Feature {
    /// Every scenario in file order, with the index of its rule.
    pub fn all_scenarios(&self) -> impl Iterator<Item = (Option<usize>, &Scenario)> {
        self.scenarios.iter().map(|s| (None, s)).chain(
            self.rules
                .iter()
                .enumerate()
                .flat_map(|(i, r)| r.scenarios.iter().map(move |s| (Some(i), s))),
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Document {
    /// From a `# language:` line; written back when set.
    pub language: Option<Lang>,
    pub feature: Option<Feature>,
    /// Comments after the last node.
    pub comments: Vec<String>,
}

/// What is wrong with a line; the parser keeps going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// Text before `Feature:` (ignored).
    TextBeforeFeature,
    /// A second `Feature:` (ignored).
    SecondFeature,
    /// `Background:` after a scenario (ignored; the lines below stay in the scenario).
    BackgroundAfterScenario,
    /// `Examples:` outside a scenario (ignored).
    ExamplesOutsideScenario,
    /// A line in a scenario without a step keyword (kept as a step without one).
    NotAStep,
    /// A description line below `Background:` or `Scenario:` that reads as a
    /// known step: probably a step whose keyword is missing.
    LooksLikeStep,
    /// A doc string without its closing fence (read to the end of the file).
    UnclosedDocString,
    /// A table row with another number of cells than the first row.
    RaggedTable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub kind: ErrorKind,
}

/// A parsed text and the problems found in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub document: Document,
    pub errors: Vec<ParseError>,
}

/// Reads a feature text in any language.
pub fn parse(text: &str) -> Parsed {
    let mut p = Parser::default();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        let line = raw.trim();
        let no = i + 1;
        i += 1;
        if line.is_empty() {
            if p.open_description {
                p.description_line(String::new());
            }
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            let comment = comment.trim();
            if p.doc.feature.is_none()
                && p.doc.language.is_none()
                && let Some(lang) = comment.strip_prefix("language:").and_then(Lang::from_code)
            {
                p.doc.language = Some(lang);
            } else {
                p.comments.push(comment.to_string());
            }
            continue;
        }
        if line.starts_with('@') {
            p.tags.extend(
                line.split_whitespace()
                    .take_while(|w| !w.starts_with('#'))
                    .filter(|w| w.starts_with('@') && w.len() > 1)
                    .map(str::to_string),
            );
            p.open_description = false;
            p.after_step = false;
            continue;
        }
        if let Some((section, name, _)) = section(line) {
            p.header(section, name, no);
            continue;
        }
        if let Some(fence) = Fence::of(line) {
            let indent = raw.len() - raw.trim_start().len();
            let media_type = line[fence.text().len()..].trim().to_string();
            let mut content = Vec::new();
            let mut closed = false;
            let mut taken = vec![line];
            while i < lines.len() {
                let inner = lines[i];
                i += 1;
                taken.push(inner.trim());
                if inner.trim() == fence.text() {
                    closed = true;
                    break;
                }
                let strip = inner
                    .char_indices()
                    .take(indent)
                    .take_while(|(_, c)| c.is_whitespace())
                    .last()
                    .map_or(0, |(at, c)| at + c.len_utf8());
                content.push(inner[strip..].replace(fence.escaped(), fence.text()));
            }
            if !closed {
                p.error(no, ErrorKind::UnclosedDocString);
            }
            let argument = StepArgument::DocString {
                fence,
                media_type,
                content: content.join("\n"),
            };
            if !p.attach(argument) {
                for (offset, text) in taken.into_iter().enumerate() {
                    p.stray(text, no + offset);
                }
            }
            continue;
        }
        if line.starts_with('|') {
            p.row(line, no);
            continue;
        }
        if let Some((keyword, text)) = step_line(line) {
            p.step(keyword, text, line, no);
            continue;
        }
        p.stray(line, no);
    }
    p.finish()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum At {
    #[default]
    Start,
    Feature,
    Rule,
    Background,
    Scenario,
    Examples,
}

#[derive(Default)]
struct Parser {
    doc: Document,
    errors: Vec<ParseError>,
    comments: Vec<String>,
    tags: Vec<String>,
    at: At,
    in_rule: bool,
    /// Free text below the last header reads as its description.
    open_description: bool,
    /// The last node was a step (or its table): a table or doc string belongs to it.
    after_step: bool,
}
impl Parser {
    fn error(&mut self, line: usize, kind: ErrorKind) {
        self.errors.push(ParseError { line, kind });
    }
    fn take_comments(&mut self) -> Vec<String> {
        std::mem::take(&mut self.comments)
    }
    /// The feature's or the current rule's background and scenarios.
    fn container(&mut self) -> Option<(&mut Option<Background>, &mut Vec<Scenario>)> {
        let in_rule = self.in_rule;
        let feature = self.doc.feature.as_mut()?;
        if in_rule && !feature.rules.is_empty() {
            let rule = feature.rules.last_mut().unwrap();
            return Some((&mut rule.background, &mut rule.scenarios));
        }
        Some((&mut feature.background, &mut feature.scenarios))
    }
    fn scenario(&mut self) -> Option<&mut Scenario> {
        self.container()?.1.last_mut()
    }
    fn steps(&mut self) -> Option<&mut Vec<StepNode>> {
        match self.at {
            At::Background => Some(&mut self.container()?.0.as_mut()?.steps),
            At::Scenario | At::Examples => Some(&mut self.scenario()?.steps),
            _ => None,
        }
    }
    fn description(&mut self) -> Option<&mut Vec<String>> {
        match self.at {
            At::Start => None,
            At::Feature => Some(&mut self.doc.feature.as_mut()?.description),
            At::Rule => Some(&mut self.doc.feature.as_mut()?.rules.last_mut()?.description),
            At::Background => Some(&mut self.container()?.0.as_mut()?.description),
            At::Scenario => Some(&mut self.scenario()?.description),
            At::Examples => Some(&mut self.scenario()?.examples.last_mut()?.description),
        }
    }
    fn description_line(&mut self, text: String) {
        if let Some(d) = self.description()
            && (!text.is_empty() || !d.is_empty())
        {
            d.push(text);
        }
    }
    fn header(&mut self, section: Section, name: &str, no: usize) {
        let comments = self.take_comments();
        let tags = std::mem::take(&mut self.tags);
        let name = name.to_string();
        let line = Line(no);
        self.after_step = false;
        if section == Section::Feature {
            if self.doc.feature.is_some() {
                self.error(no, ErrorKind::SecondFeature);
                return;
            }
            self.doc.feature = Some(Feature {
                comments,
                tags,
                name,
                line,
                ..Feature::default()
            });
            self.at = At::Feature;
            self.open_description = true;
            return;
        }
        if self.doc.feature.is_none() {
            self.error(no, ErrorKind::TextBeforeFeature);
            return;
        }
        match section {
            Section::Feature => unreachable!(),
            Section::Rule => {
                let feature = self.doc.feature.as_mut().unwrap();
                feature.rules.push(Rule {
                    comments,
                    tags,
                    name,
                    line,
                    ..Rule::default()
                });
                self.in_rule = true;
                self.at = At::Rule;
                self.open_description = true;
            }
            Section::Background => {
                let (background, scenarios) = self.container().unwrap();
                if background.is_none() && scenarios.is_empty() {
                    *background = Some(Background {
                        comments,
                        name,
                        line,
                        ..Background::default()
                    });
                    self.at = At::Background;
                    self.open_description = true;
                } else {
                    self.error(no, ErrorKind::BackgroundAfterScenario);
                    self.open_description = false;
                }
            }
            Section::Scenario | Section::Example | Section::Outline => {
                let kind = match section {
                    Section::Example => ScenarioKind::Example,
                    Section::Outline => ScenarioKind::Outline,
                    _ => ScenarioKind::Scenario,
                };
                self.container().unwrap().1.push(Scenario {
                    comments,
                    tags,
                    kind,
                    name,
                    line,
                    ..Scenario::default()
                });
                self.at = At::Scenario;
                self.open_description = true;
            }
            Section::Examples => {
                let examples = Examples {
                    comments,
                    tags,
                    name,
                    line,
                    ..Examples::default()
                };
                match self.at {
                    At::Scenario | At::Examples => {
                        self.scenario().unwrap().examples.push(examples);
                        self.at = At::Examples;
                        self.open_description = true;
                    }
                    _ => self.error(no, ErrorKind::ExamplesOutsideScenario),
                }
            }
        }
    }
    /// Puts a doc string or table under the last step; false when there is none.
    fn attach(&mut self, argument: StepArgument) -> bool {
        if !self.after_step {
            return false;
        }
        let Some(step) = self.steps().and_then(|s| s.last_mut()) else {
            return false;
        };
        if step.argument.is_some() {
            return false;
        }
        step.argument = Some(argument);
        self.after_step = false;
        true
    }
    fn row(&mut self, line: &str, no: usize) {
        let comments = self.take_comments();
        let row = TableRow {
            comments,
            cells: cells(line),
            line: Line(no),
        };
        // The table of the step above, or its next row.
        if self.after_step
            && let Some(step) = self.steps().and_then(|s| s.last_mut())
        {
            match &mut step.argument {
                Some(StepArgument::DataTable(rows)) => return rows.push(row),
                None => {
                    step.argument = Some(StepArgument::DataTable(vec![row]));
                    return;
                }
                Some(StepArgument::DocString { .. }) => {}
            }
        } else if self.at == At::Examples
            && let Some(examples) = self.scenario().and_then(|s| s.examples.last_mut())
        {
            examples.table.push(row);
            self.open_description = false;
            return;
        }
        self.comments = row.comments;
        self.stray(line, no);
    }
    fn step(&mut self, keyword: StepKeyword, text: &str, line: &str, no: usize) {
        if !matches!(self.at, At::Background | At::Scenario | At::Examples) {
            return self.stray(line, no);
        }
        let comments = self.take_comments();
        let node = StepNode {
            comments,
            keyword,
            text: text.trim().to_string(),
            argument: None,
            line: Line(no),
        };
        if let Some(steps) = self.steps() {
            steps.push(node);
        }
        self.open_description = false;
        self.after_step = true;
    }
    /// A line that is no header, step or argument of a step: description text
    /// where one may be, else a step without a keyword.
    fn stray(&mut self, line: &str, no: usize) {
        self.after_step = false;
        match self.at {
            At::Start => self.error(no, ErrorKind::TextBeforeFeature),
            At::Feature | At::Rule => self.description_line(line.to_string()),
            _ if self.open_description => {
                if matches!(self.at, At::Background | At::Scenario) && known_sentence(line) {
                    self.error(no, ErrorKind::LooksLikeStep);
                }
                self.description_line(line.to_string());
            }
            _ => {
                let comments = self.take_comments();
                self.error(no, ErrorKind::NotAStep);
                if let Some(steps) = self.steps() {
                    steps.push(StepNode {
                        comments,
                        keyword: StepKeyword::Missing,
                        text: line.to_string(),
                        argument: None,
                        line: Line(no),
                    });
                }
            }
        }
    }
    fn finish(mut self) -> Parsed {
        self.doc.comments = std::mem::take(&mut self.comments);
        if let Some(feature) = &mut self.doc.feature {
            let mut errors = Vec::new();
            tidy_feature(feature, &mut errors);
            self.errors.extend(errors);
        }
        self.errors.sort_by_key(|e| e.line);
        Parsed {
            document: self.doc,
            errors: self.errors,
        }
    }
}

fn known_sentence(line: &str) -> bool {
    !matches!(Step::parse(line), Step::Unsupported { .. }) || PopupRule::parse(line).is_some()
}

/// Drops blank lines at the end of descriptions; reports ragged tables.
fn tidy_feature(feature: &mut Feature, errors: &mut Vec<ParseError>) {
    fn trim(description: &mut Vec<String>) {
        while description.last().is_some_and(String::is_empty) {
            description.pop();
        }
    }
    fn ragged(rows: &[TableRow], errors: &mut Vec<ParseError>) {
        let width = rows.first().map_or(0, |r| r.cells.len());
        for row in rows.iter().filter(|r| r.cells.len() != width) {
            errors.push(ParseError {
                line: row.line.0,
                kind: ErrorKind::RaggedTable,
            });
        }
    }
    fn steps(steps: &[StepNode], errors: &mut Vec<ParseError>) {
        for step in steps {
            if let Some(StepArgument::DataTable(rows)) = &step.argument {
                ragged(rows, errors);
            }
        }
    }
    fn background(b: &mut Option<Background>, errors: &mut Vec<ParseError>) {
        if let Some(b) = b {
            trim(&mut b.description);
            steps(&b.steps, errors);
        }
    }
    fn scenarios(list: &mut [Scenario], errors: &mut Vec<ParseError>) {
        for s in list {
            trim(&mut s.description);
            steps(&s.steps, errors);
            for e in &mut s.examples {
                trim(&mut e.description);
                ragged(&e.table, errors);
            }
        }
    }
    trim(&mut feature.description);
    background(&mut feature.background, errors);
    scenarios(&mut feature.scenarios, errors);
    for rule in &mut feature.rules {
        trim(&mut rule.description);
        background(&mut rule.background, errors);
        scenarios(&mut rule.scenarios, errors);
    }
}

/// `| a | b\|c |` → `["a", "b|c"]`. Text after the last `|` is ignored.
fn cells(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = line.strip_prefix('|').unwrap_or(line).chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('|') => cell.push('|'),
                Some('\\') => cell.push('\\'),
                Some('n') => cell.push('\n'),
                Some(other) => {
                    cell.push('\\');
                    cell.push(other);
                }
                None => cell.push('\\'),
            },
            '|' => cells.push(std::mem::take(&mut cell).trim().to_string()),
            c => cell.push(c),
        }
    }
    cells
}
fn escape_cell(cell: &str) -> String {
    cell.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('\n', "\\n")
}

/// Writes a document. Layout: sections two spaces deeper than their parent,
/// a blank line before each section below the feature, table columns aligned.
struct Writer {
    out: String,
    lang: Lang,
}
impl Writer {
    fn line(&mut self, indent: usize, text: &str) {
        if text.is_empty() {
            self.out.push('\n');
        } else {
            self.out.push_str(&" ".repeat(indent));
            self.out.push_str(text);
            self.out.push('\n');
        }
    }
    fn comments(&mut self, indent: usize, comments: &[String]) {
        for c in comments {
            if c.is_empty() {
                self.line(indent, "#");
            } else {
                self.line(indent, &format!("# {c}"));
            }
        }
    }
    fn tags(&mut self, indent: usize, tags: &[String]) {
        if !tags.is_empty() {
            self.line(indent, &tags.join(" "));
        }
    }
    fn header(&mut self, indent: usize, keyword: &str, name: &str) {
        let name = single_line(name.trim());
        if name.is_empty() {
            self.line(indent, &format!("{keyword}:"));
        } else {
            self.line(indent, &format!("{keyword}: {name}"));
        }
    }
    /// `steps_follow`: a step keyword at the start of a line would read as a step.
    fn description(&mut self, indent: usize, lines: &[String], steps_follow: bool) {
        for line in lines {
            let line = single_line(line.trim());
            let escape = line.starts_with(['#', '@', '|'])
                || Fence::of(&line).is_some()
                || section(&line).is_some()
                || (steps_follow && step_line(&line).is_some());
            if escape {
                self.line(indent, &format!("- {line}"));
            } else {
                self.line(indent, &line);
            }
        }
    }
    fn table(&mut self, indent: usize, rows: &[TableRow]) {
        let rows_text: Vec<Vec<String>> = rows
            .iter()
            .map(|r| r.cells.iter().map(|c| escape_cell(c)).collect())
            .collect();
        let columns = rows_text.iter().map(Vec::len).max().unwrap_or(0);
        let widths: Vec<usize> = (0..columns)
            .map(|c| {
                rows_text
                    .iter()
                    .filter_map(|r| r.get(c))
                    .map(|cell| cell.chars().count())
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        for (row, cells) in rows.iter().zip(&rows_text) {
            self.comments(indent, &row.comments);
            let mut text = String::from("|");
            for (cell, width) in cells.iter().zip(&widths) {
                let pad = width - cell.chars().count();
                text.push_str(&format!(" {cell}{} |", " ".repeat(pad)));
            }
            self.line(indent, &text);
        }
    }
    fn steps(&mut self, indent: usize, steps: &[StepNode]) {
        let k = self.lang.keywords();
        for step in steps {
            self.comments(indent, &step.comments);
            let text = single_line(step.text.trim());
            match step.keyword {
                StepKeyword::Missing => self.line(indent, &text),
                keyword => self.line(indent, &format!("{} {text}", k.step(keyword))),
            }
            match &step.argument {
                None => {}
                Some(StepArgument::DataTable(rows)) => self.table(indent + 2, rows),
                Some(StepArgument::DocString {
                    fence,
                    media_type,
                    content,
                }) => {
                    self.line(indent + 2, &format!("{}{media_type}", fence.text()));
                    if !content.is_empty() {
                        for line in content.split('\n') {
                            self.line(indent + 2, &line.replace(fence.text(), fence.escaped()));
                        }
                    }
                    self.line(indent + 2, fence.text());
                }
            }
        }
    }
    fn background(&mut self, indent: usize, b: &Background) {
        self.out.push('\n');
        self.comments(indent, &b.comments);
        self.header(indent, self.lang.keywords().background(), &b.name);
        self.description(indent + 2, &b.description, true);
        self.steps(indent + 2, &b.steps);
    }
    fn scenario(&mut self, indent: usize, s: &Scenario) {
        let k = self.lang.keywords();
        self.out.push('\n');
        self.comments(indent, &s.comments);
        self.tags(indent, &s.tags);
        let keyword = match s.kind {
            ScenarioKind::Scenario => k.scenario(),
            ScenarioKind::Example => k.example(),
            ScenarioKind::Outline => k.outline(),
        };
        self.header(indent, keyword, &s.name);
        self.description(indent + 2, &s.description, true);
        self.steps(indent + 2, &s.steps);
        self.comments(indent + 2, &s.trailing);
        for e in &s.examples {
            self.out.push('\n');
            self.comments(indent + 2, &e.comments);
            self.tags(indent + 2, &e.tags);
            self.header(indent + 2, k.examples(), &e.name);
            self.description(indent + 4, &e.description, true);
            self.table(indent + 4, &e.table);
        }
    }
}

impl Document {
    /// The text in `lang`'s keywords. Sentences, names and tables are written
    /// as they are; translating them is up to the caller.
    pub fn compose(&self, lang: Lang) -> String {
        let mut w = Writer {
            out: String::new(),
            lang,
        };
        if self.language.is_some() {
            w.line(0, &format!("# language: {}", lang.code()));
        }
        if let Some(f) = &self.feature {
            let k = lang.keywords();
            w.comments(0, &f.comments);
            w.tags(0, &f.tags);
            w.header(0, k.feature(), &f.name);
            w.description(2, &f.description, false);
            if let Some(b) = &f.background {
                w.background(2, b);
            }
            for s in &f.scenarios {
                w.scenario(2, s);
            }
            for r in &f.rules {
                w.out.push('\n');
                w.comments(2, &r.comments);
                w.tags(2, &r.tags);
                w.header(2, k.rule(), &r.name);
                w.description(4, &r.description, false);
                if let Some(b) = &r.background {
                    w.background(4, b);
                }
                for s in &r.scenarios {
                    w.scenario(4, s);
                }
            }
        }
        w.comments(if self.feature.is_some() { 2 } else { 0 }, &self.comments);
        w.out
    }
}

/// A description line that would read as Gherkin, written as a list item
/// (`- Given …`), as waru. has always written acceptance criteria.
pub(crate) fn escape_description(line: &str) -> String {
    let line = single_line(line.trim());
    if reserved(&line) {
        format!("- {line}")
    } else {
        line
    }
}

/// Inserts a `None` argument at `index` of a list kept beside a list of steps
/// (shorter lists mean `None` for the missing steps).
pub fn insert_argument(arguments: &mut Vec<Option<StepArgument>>, index: usize) {
    if index < arguments.len() {
        arguments.insert(index, None);
    }
}
/// Removes the argument of step `index`; see [`insert_argument`].
pub fn remove_argument(arguments: &mut Vec<Option<StepArgument>>, index: usize) {
    if index < arguments.len() {
        arguments.remove(index);
    }
}
/// Swaps the arguments of steps `a` and `b`; see [`insert_argument`].
pub fn swap_arguments(arguments: &mut Vec<Option<StepArgument>>, a: usize, b: usize) {
    let needed = a.max(b) + 1;
    if arguments.len() < needed {
        if arguments.iter().all(Option::is_none) {
            return;
        }
        arguments.resize(needed, None);
    }
    arguments.swap(a, b);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(text: &str) -> Document {
        let first = parse(text);
        let composed = first.document.compose(Lang::EN);
        let second = parse(&composed);
        assert_eq!(first.document, second.document, "tree changed:\n{composed}");
        assert_eq!(
            second.document.compose(Lang::EN),
            composed,
            "writing is not stable"
        );
        first.document
    }

    #[test]
    fn reads_every_construct() {
        let doc = round_trip(
            "# language: en\n@web\nFeature: Shop\n  Buyers pay.\n\n  More text.\n\n  Background:\n    Given the user opens the app \"Shop\"\n\n  @smoke\n  Example: Pay\n    Paying works.\n    When the user taps text \"Pay\"\n      | a | b\\|c |\n      | 1 | 2   |\n    * the user types \"x\"\n      \"\"\"json\n      {\"a\": 1}\n        indented\n      \"\"\"\n\n  Rule: Limits\n    Only three.\n\n    Background:\n      Given the user opens the app \"Shop\"\n\n    Scenario Outline: Too many <n>\n      When the user enters \"<n>\" into text \"Qty\"\n\n      @slow\n      Examples: big\n        | n  |\n        # a comment\n        | 10 |\n",
        );
        let f = doc.feature.unwrap();
        assert_eq!(doc.language, Some(Lang::EN));
        assert_eq!(f.tags, ["@web"]);
        assert_eq!(f.description, ["Buyers pay.", "", "More text."]);
        assert_eq!(f.background.unwrap().steps.len(), 1);
        let pay = &f.scenarios[0];
        assert_eq!(pay.kind, ScenarioKind::Example);
        assert_eq!(pay.description, ["Paying works."]);
        let Some(StepArgument::DataTable(rows)) = &pay.steps[0].argument else {
            panic!("table")
        };
        assert_eq!(rows[0].cells, ["a", "b|c"]);
        assert_eq!(pay.steps[1].keyword, StepKeyword::Star);
        assert_eq!(
            pay.steps[1].argument,
            Some(StepArgument::DocString {
                fence: Fence::Quotes,
                media_type: "json".into(),
                content: "{\"a\": 1}\n  indented".into()
            })
        );
        let rule = &f.rules[0];
        assert_eq!(rule.description, ["Only three."]);
        assert!(rule.background.is_some());
        let outline = &rule.scenarios[0];
        assert!(outline.is_outline());
        assert_eq!(outline.examples[0].tags, ["@slow"]);
        assert_eq!(outline.examples[0].header(), ["n"]);
        assert_eq!(outline.examples[0].table[1].comments, ["a comment"]);
    }

    #[test]
    fn keeps_invalid_lines_where_they_were() {
        let parsed = parse(
            "stray\nFeature: F\n  Scenario: S\n    Given the user presses the back button\n    the user presses the home button\n  Background:\n    When x\n",
        );
        let kinds: Vec<_> = parsed.errors.iter().map(|e| (e.line, e.kind)).collect();
        assert_eq!(
            kinds,
            [
                (1, ErrorKind::TextBeforeFeature),
                (5, ErrorKind::NotAStep),
                (6, ErrorKind::BackgroundAfterScenario)
            ]
        );
        let s = &parsed.document.feature.unwrap().scenarios[0];
        let texts: Vec<_> = s
            .steps
            .iter()
            .map(|s| (s.keyword, s.text.as_str()))
            .collect();
        assert_eq!(
            texts,
            [
                (StepKeyword::Given, "the user presses the back button"),
                (StepKeyword::Missing, "the user presses the home button"),
                (StepKeyword::When, "x"),
            ]
        );
    }

    #[test]
    fn doc_strings_escape_their_fence_and_report_unclosed() {
        let doc = round_trip(
            "Feature: F\n  Scenario: S\n    Given the user types \"x\"\n      ```\n      a \\`\\`\\` b\n\n      \"\"\"\n      ```\n",
        );
        let s = &doc.feature.unwrap().scenarios[0];
        assert_eq!(
            s.steps[0].argument,
            Some(StepArgument::DocString {
                fence: Fence::Backticks,
                media_type: String::new(),
                content: "a ``` b\n\n\"\"\"".into()
            })
        );
        let parsed = parse("Feature: F\n  Scenario: S\n    Given x\n      \"\"\"\n      open\n");
        assert_eq!(parsed.errors[0].kind, ErrorKind::UnclosedDocString);
    }

    #[test]
    fn reads_indonesian_keywords() {
        let doc = round_trip(
            "Fitur: F\n  Aturan: R\n    Skenario Konsep: S\n      Dengan pengguna mengetik \"<x>\"\n      Contoh:\n        | x |\n        | 1 |\n",
        );
        let f = doc.feature.unwrap();
        assert_eq!(f.rules[0].scenarios[0].kind, ScenarioKind::Outline);
        assert_eq!(f.rules[0].scenarios[0].examples.len(), 1);
        let id = parse(&doc_with_language()).document.compose(Lang::ID);
        assert!(id.contains("Skenario Konsep: S"), "{id}");
        assert!(id.contains("Contoh:"), "{id}");
    }
    fn doc_with_language() -> String {
        "Feature: F\n  Scenario Outline: S\n    Given the user types \"<x>\"\n    Examples:\n      | x |\n".into()
    }

    #[test]
    fn ragged_tables_are_reported_and_kept() {
        let parsed =
            parse("Feature: F\n  Scenario: S\n    Given x\n      | a | b |\n      | 1 |\n");
        assert_eq!(parsed.errors[0].kind, ErrorKind::RaggedTable);
        assert_eq!(parsed.errors[0].line, 5);
        let composed = parsed.document.compose(Lang::EN);
        assert!(composed.contains("      | 1 |\n"), "{composed}");
    }

    #[test]
    fn argument_lists_follow_their_steps() {
        let doc = Some(StepArgument::DataTable(vec![]));
        let mut args = vec![None, doc.clone()];
        insert_argument(&mut args, 0);
        assert_eq!(args, [None, None, doc.clone()]);
        swap_arguments(&mut args, 2, 3);
        assert_eq!(args, [None, None, None, doc.clone()]);
        remove_argument(&mut args, 0);
        assert_eq!(args, [None, None, doc]);
        let mut empty = vec![];
        swap_arguments(&mut empty, 0, 1);
        assert!(empty.is_empty());
    }
}
