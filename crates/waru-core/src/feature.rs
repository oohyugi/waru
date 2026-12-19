//! Features: one `.feature` file per feature, holding several scenarios.
//!
//! A project keeps its features in `features/<slug>.feature`, with the app
//! bindings of all its scenarios in `features/<slug>.json`. Each `Skenario:` is
//! tagged `@id-…`, so results in `runs/<id>/<unix ms>.json` stay linked to it when
//! it is renamed or moved. A scenario without steps is a draft: planned, not yet
//! recorded or written.
//!
//! The runner and the scenario editor work on one scenario at a time: a feature
//! hands out one as a [`Scenario`] ([`FeatureFile::runnable`]) or a
//! [`FeatureDraft`] ([`FeatureDoc::draft`]) and takes edits back with
//! [`FeatureDoc::apply_draft`].
use crate::{
    InspectError, Result,
    gherkin::{self, Document, StepArgument},
    project::Project,
    scenario::{
        AppBinding, ExampleRow, FeatureDraft, Lang, Scenario, ScenarioExtra, background_node,
        escaped_description, non_empty, scenario_node, substitute, translate_background,
        translate_step,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

pub const FEATURE_EXT: &str = ".feature";
/// Extension of feature files written before English was the base language.
const LEGACY_EXT: &str = ".id.feature";
const ID_TAG: &str = "@id-";

fn io(e: impl std::fmt::Display) -> InspectError {
    InspectError::new("feature_io", e.to_string())
}
fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    fs::write(&temp, content).map_err(io)?;
    fs::rename(&temp, path).map_err(io)
}
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
/// A short random id such as `3f9a2c1d`.
fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
        ^ (u64::from(std::process::id()) << 32)
        ^ COUNTER.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
    // splitmix64 finaliser.
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    format!("{:08x}", (z ^ (z >> 31)) as u32)
}

/// A platform a feature is tested on. Steps are platform-neutral (elements are
/// found by visible text or accessibility label); app ids per platform live in
/// the feature's bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Android,
    Ios,
    Web,
}
impl Platform {
    pub const ALL: [Self; 3] = [Self::Android, Self::Ios, Self::Web];
    /// Gherkin tag and folder name: `android`, `ios`, `web`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
            Self::Web => "web",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Android => "Android",
            Self::Ios => "iOS",
            Self::Web => "Web",
        }
    }
    /// One letter for compact status: `A`, `i`, `W`.
    pub fn short(self) -> &'static str {
        match self {
            Self::Android => "A",
            Self::Ios => "i",
            Self::Web => "W",
        }
    }
    fn from_tag(tag: &str) -> Option<Self> {
        let key = tag.strip_prefix('@')?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|p| p.key() == key)
    }
}
/// Sorted, without repeats.
fn normalized(platforms: &[Platform]) -> Vec<Platform> {
    let mut platforms = platforms.to_vec();
    platforms.sort();
    platforms.dedup();
    platforms
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScenarioDoc {
    /// Stable id, written as the `@id-…` tag above `Skenario:`.
    pub id: String,
    pub title: String,
    /// Sentences without their Gherkin keyword, as in [`FeatureDraft`].
    pub steps: Vec<String>,
    /// Platform tags (`@android`, `@ios`, `@web`): the scenario runs only there.
    /// Empty: on every platform of the feature.
    pub platforms: Vec<Platform>,
    /// Other tags (`@smoke`, …), kept as written.
    pub tags: Vec<String>,
    /// Kind, description, step arguments and examples.
    pub extra: ScenarioExtra,
    /// The index of its [`FeatureExtra::rules`] entry, if it is under a `Rule:`.
    pub rule: Option<usize>,
}
impl ScenarioDoc {
    pub fn is_draft(&self) -> bool {
        self.steps.iter().all(|s| s.trim().is_empty())
    }
    /// Where this scenario is tested: its own platform tags, else the feature's.
    pub fn targets(&self, feature: &[Platform]) -> Vec<Platform> {
        if self.platforms.is_empty() {
            normalized(feature)
        } else {
            self.platforms.clone()
        }
    }
}

/// A whole `.feature`: the feature, its popup rules and every scenario. Steps
/// are held and written in English; a file in another language is read and
/// written back in English.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureDoc {
    pub feature: String,
    /// Acceptance criteria, one entry per line.
    pub description: Vec<String>,
    /// `Background:` rows, shared by every scenario: popup rules (handled
    /// whenever they show) and steps (run before each scenario's own steps).
    pub background: Vec<String>,
    pub scenarios: Vec<ScenarioDoc>,
    /// Everything else the file holds, kept as read.
    pub extra: FeatureExtra,
}
/// What a feature holds besides its title, acceptance criteria, popup rules and
/// scenarios. The runner does not use it yet; it is kept so saving loses nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureExtra {
    /// Tags above `Feature:`.
    pub tags: Vec<String>,
    pub background_name: String,
    pub background_description: Vec<String>,
    /// Doc string or data table of each background row, by index.
    pub background_arguments: Vec<Option<StepArgument>>,
    /// `Rule:` sections; their scenarios point here with [`ScenarioDoc::rule`].
    pub rules: Vec<RuleHead>,
}
/// A `Rule:` without its scenarios. Steps of its background are in English.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuleHead {
    pub comments: Vec<String>,
    pub tags: Vec<String>,
    pub name: String,
    pub description: Vec<String>,
    pub background: Option<gherkin::Background>,
}
impl FeatureDoc {
    pub fn new(title: &str, acceptance_criteria: &str) -> Self {
        Self {
            feature: title.trim().into(),
            description: lines(acceptance_criteria),
            ..Self::default()
        }
    }
    /// Reads every scenario (any language). One without an `@id-…` tag gets a
    /// new id, which is written at the next save.
    pub fn parse(text: &str) -> Self {
        let mut doc = Self::default();
        let Some(feature) = gherkin::parse(text).document.feature else {
            return doc;
        };
        doc.feature = feature.name.clone();
        doc.description = non_empty(&feature.description);
        doc.extra.tags = feature.tags.clone();
        if let Some(background) = &feature.background {
            doc.background = background
                .steps
                .iter()
                .map(|s| translate_background(&s.text, Lang::EN))
                .collect();
            doc.extra.background_arguments = crate::scenario::arguments(&background.steps);
            doc.extra.background_name = background.name.clone();
            doc.extra.background_description = background.description.clone();
        }
        doc.extra.rules = feature
            .rules
            .iter()
            .map(|r| RuleHead {
                comments: r.comments.clone(),
                tags: r.tags.clone(),
                name: r.name.clone(),
                description: r.description.clone(),
                background: r.background.clone().map(|mut b| {
                    for step in &mut b.steps {
                        step.text = translate_step(&step.text, Lang::EN);
                    }
                    b
                }),
            })
            .collect();
        for (rule, scenario) in feature.all_scenarios() {
            let (mut id, mut platforms, mut others) = (None, vec![], vec![]);
            for tag in &scenario.tags {
                if let Some(value) = tag.strip_prefix(ID_TAG).filter(|v| !v.is_empty()) {
                    id = Some(value.to_string());
                } else if let Some(platform) = Platform::from_tag(tag) {
                    platforms.push(platform);
                } else if !others.contains(tag) {
                    others.push(tag.clone());
                }
            }
            let id = id
                .filter(|id| doc.scenarios.iter().all(|s| s.id != *id))
                .unwrap_or_else(|| doc.unused_id());
            doc.scenarios.push(ScenarioDoc {
                id,
                title: scenario.name.clone(),
                steps: scenario
                    .steps
                    .iter()
                    .map(|s| translate_step(&s.text, Lang::EN))
                    .collect(),
                platforms: normalized(&platforms),
                tags: others,
                extra: ScenarioExtra::of(scenario),
                rule,
            });
        }
        doc
    }
    /// The file text, always in English.
    pub fn compose(&self) -> String {
        self.compose_in(Lang::EN)
    }
    /// The feature in `lang`, to read or share; only English is saved.
    pub fn compose_in(&self, lang: Lang) -> String {
        let background: Vec<_> = self
            .background
            .iter()
            .map(|s| translate_background(s, lang))
            .collect();
        let mut feature = gherkin::Feature {
            comments: vec![lang.msg("file_managed").into()],
            tags: self.extra.tags.clone(),
            name: self.feature.trim().into(),
            description: escaped_description(&self.description),
            background: background_node(
                &background,
                &self.extra.background_arguments,
                self.extra.background_name.clone(),
                self.extra.background_description.clone(),
                lang,
            ),
            rules: self
                .extra
                .rules
                .iter()
                .map(|r| gherkin::Rule {
                    comments: r.comments.clone(),
                    tags: r.tags.clone(),
                    name: r.name.clone(),
                    description: r.description.clone(),
                    background: r.background.clone().map(|mut b| {
                        for step in &mut b.steps {
                            step.text = translate_step(&step.text, lang);
                        }
                        b
                    }),
                    ..gherkin::Rule::default()
                })
                .collect(),
            ..gherkin::Feature::default()
        };
        for scenario in &self.scenarios {
            let mut tags = vec![format!("{ID_TAG}{}", scenario.id)];
            tags.extend(scenario.platforms.iter().map(|p| format!("@{}", p.key())));
            tags.extend(scenario.tags.iter().cloned());
            let steps: Vec<_> = scenario
                .steps
                .iter()
                .map(|s| translate_step(s, lang))
                .collect();
            let mut node = scenario_node(
                scenario.title.trim().into(),
                tags,
                &steps,
                &scenario.extra,
                lang,
            );
            if scenario.is_draft() {
                node.trailing = vec![lang.msg("draft_comment").into()];
            }
            match scenario.rule.and_then(|r| feature.rules.get_mut(r)) {
                Some(rule) => rule.scenarios.push(node),
                None => feature.scenarios.push(node),
            }
        }
        Document {
            language: Some(lang),
            feature: Some(feature),
            comments: vec![],
        }
        .compose(lang)
    }
    fn unused_id(&self) -> String {
        loop {
            let id = new_id();
            if self.scenarios.iter().all(|s| s.id != id) {
                return id;
            }
        }
    }
    /// Every tag scenario `s` carries: the feature's, its rule's, its platform
    /// tags and its own, without repeats (not the `@id-…` tag).
    pub fn tags_of(&self, s: &ScenarioDoc) -> Vec<String> {
        let rule = s.rule.and_then(|r| self.extra.rules.get(r));
        let mut tags: Vec<String> = vec![];
        let all = self
            .extra
            .tags
            .iter()
            .cloned()
            .chain(rule.into_iter().flat_map(|r| r.tags.iter().cloned()))
            .chain(s.platforms.iter().map(|p| format!("@{}", p.key())))
            .chain(s.tags.iter().cloned());
        for tag in all {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        tags
    }
    pub fn get(&self, id: &str) -> Option<&ScenarioDoc> {
        self.scenarios.iter().find(|s| s.id == id)
    }
    fn index(&self, id: &str) -> Result<usize> {
        self.scenarios
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| InspectError::new("feature", format!("No scenario {id}")))
    }
    /// Adds an empty (draft) scenario at the end; returns its id.
    pub fn add_scenario(&mut self, title: &str) -> Result<String> {
        let title = clean_title(title)?;
        let id = self.unused_id();
        // Gherkin puts scenarios outside a rule before the first rule, so a new
        // scenario at the end joins the last scenario's rule.
        let rule = self.scenarios.last().and_then(|s| s.rule);
        self.scenarios.push(ScenarioDoc {
            id: id.clone(),
            title,
            steps: vec![],
            platforms: vec![],
            tags: vec![],
            extra: ScenarioExtra::default(),
            rule,
        });
        Ok(id)
    }
    /// Limits scenario `id` to `platforms`; empty means every platform of the feature.
    pub fn set_scenario_platforms(&mut self, id: &str, platforms: &[Platform]) -> Result<()> {
        let index = self.index(id)?;
        self.scenarios[index].platforms = normalized(platforms);
        Ok(())
    }
    /// Replaces the scenario's own tags (`@smoke`, …); see [`parse_tags`].
    pub fn set_scenario_tags(&mut self, id: &str, tags: &[String]) -> Result<()> {
        let index = self.index(id)?;
        self.scenarios[index].tags = tags.to_vec();
        Ok(())
    }
    pub fn rename_scenario(&mut self, id: &str, title: &str) -> Result<()> {
        let title = clean_title(title)?;
        let index = self.index(id)?;
        self.scenarios[index].title = title;
        Ok(())
    }
    /// Copies a scenario right after itself as `<title> (copy)`; returns its id.
    pub fn duplicate_scenario(&mut self, id: &str) -> Result<String> {
        let index = self.index(id)?;
        let mut copy = self.scenarios[index].clone();
        copy.id = self.unused_id();
        copy.title = format!("{} (copy)", copy.title);
        let new = copy.id.clone();
        self.scenarios.insert(index + 1, copy);
        Ok(new)
    }
    pub fn remove_scenario(&mut self, id: &str) -> Result<ScenarioDoc> {
        let index = self.index(id)?;
        Ok(self.scenarios.remove(index))
    }
    /// One scenario as the single-scenario draft the editor works on, in
    /// English; see [`FeatureDraft::translated`].
    pub fn draft(&self, id: &str) -> Option<FeatureDraft> {
        let scenario = self.get(id)?;
        Some(FeatureDraft {
            feature: self.feature.clone(),
            description: self.description.clone(),
            title: scenario.title.clone(),
            background: self.background.clone(),
            steps: scenario.steps.clone(),
            lang: Lang::EN,
            extra: scenario.extra.clone(),
            background_arguments: self.extra.background_arguments.clone(),
        })
    }
    /// Takes an edited draft back (any language; kept in English): its title and
    /// steps go to scenario `id`; the feature name, acceptance criteria and
    /// popup rules are shared by all.
    pub fn apply_draft(&mut self, id: &str, draft: &FeatureDraft) -> Result<()> {
        let draft = &draft.translated(Lang::EN);
        let index = self.index(id)?;
        self.feature = draft.feature.trim().into();
        self.description = draft.description.clone();
        self.background = draft.background.clone();
        self.extra.background_arguments = draft.background_arguments.clone();
        let scenario = &mut self.scenarios[index];
        scenario.title = draft.title.trim().into();
        scenario.steps = draft.steps.clone();
        scenario.extra = draft.extra.clone();
        Ok(())
    }
}
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}
fn clean_title(title: &str) -> Result<String> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return Err(InspectError::new("feature", "Title is empty"));
    }
    Ok(title)
}
/// `Login User (QA)!` → `login-user-qa`.
pub fn slugify(title: &str) -> String {
    let mut slug = String::new();
    for c in title.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_end_matches('-').chars().take(60).collect();
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "fitur".into()
    } else {
        slug.into()
    }
}

fn default_platforms() -> Vec<Platform> {
    vec![Platform::Android]
}
#[derive(Debug, Serialize, Deserialize)]
struct FeatureJson {
    schema_version: u32,
    /// Platforms the feature is tested on.
    #[serde(default = "default_platforms")]
    platforms: Vec<Platform>,
    /// App name as the user sees it → platform ids, for every scenario.
    #[serde(default)]
    apps: BTreeMap<String, AppBinding>,
}

/// A feature file and its app bindings.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureFile {
    pub path: PathBuf,
    pub doc: FeatureDoc,
    /// Platforms the feature is tested on; never empty.
    pub platforms: Vec<Platform>,
    pub apps: BTreeMap<String, AppBinding>,
}
impl FeatureFile {
    /// Loads the feature at `path`, applies `change`, and saves it when `change`
    /// succeeds.
    pub fn update<T>(path: &Path, change: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let mut file = Self::load(path)?;
        let value = change(&mut file)?;
        file.save()?;
        Ok(value)
    }
    /// Sets the feature's title, acceptance criteria and platforms (at least one).
    pub fn edit(
        &mut self,
        title: &str,
        acceptance_criteria: &str,
        platforms: &[Platform],
    ) -> Result<()> {
        if platforms.is_empty() {
            return Err(InspectError::new("feature", "Choose at least one platform"));
        }
        self.doc.feature = clean_title(title)?;
        self.doc.description = lines(acceptance_criteria);
        self.platforms = normalized(platforms);
        Ok(())
    }
    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path)
            .map_err(|e| InspectError::new("feature", format!("{}: {e}", path.display())))?;
        let json = fs::read_to_string(json_path(path))
            .ok()
            .and_then(|t| serde_json::from_str::<FeatureJson>(&t).ok());
        let (platforms, apps) = match json {
            Some(j) => (j.platforms, j.apps),
            None => (default_platforms(), BTreeMap::new()),
        };
        let platforms = normalized(&platforms);
        Ok(Self {
            path: path.to_path_buf(),
            doc: FeatureDoc::parse(&text),
            platforms: if platforms.is_empty() {
                default_platforms()
            } else {
                platforms
            },
            apps,
        })
    }
    pub fn save(&self) -> Result<()> {
        write_atomic(&self.path, &self.doc.compose())?;
        if self.platforms.is_empty() {
            return Err(InspectError::new(
                "feature",
                "A feature needs at least one platform",
            ));
        }
        let json = serde_json::to_string_pretty(&FeatureJson {
            schema_version: 1,
            platforms: normalized(&self.platforms),
            apps: self.apps.clone(),
        })
        .map_err(io)?;
        write_atomic(&json_path(&self.path), &(json + "\n"))
    }
    /// `login-user` for `features/login-user.feature`.
    pub fn slug(&self) -> String {
        slug_of(&self.path)
    }
    /// Where scenario `id` is tested; empty for an unknown id.
    pub fn targets(&self, id: &str) -> Vec<Platform> {
        self.doc
            .get(id)
            .map(|s| s.targets(&self.platforms))
            .unwrap_or_default()
    }
    /// Scenario `id` ready for the runner, with the feature's app bindings.
    /// `None` for an unknown id, a draft (Background steps alone are not
    /// a scenario) or an outline, which runs row by row ([`Self::runnable_row`]).
    pub fn runnable(&self, id: &str) -> Option<Scenario> {
        let draft = self.doc.draft(id)?;
        if draft.extra.is_outline() {
            return None;
        }
        self.runnable_draft(&draft)
    }
    /// Example row `key` of outline `id`, as a scenario of its own: each
    /// `<column>` in its steps, their arguments and the title holds the row's
    /// value. `None` for an unknown id or row, or an outline without steps.
    pub fn runnable_row(&self, id: &str, key: &str) -> Option<Scenario> {
        let mut draft = self.doc.draft(id)?;
        let row = draft.extra.rows().into_iter().find(|r| r.key == key)?;
        draft.title = row.title(&draft.title);
        draft.steps = draft
            .steps
            .iter()
            .map(|s| substitute(s, &row.values))
            .collect();
        for argument in draft.extra.arguments.iter_mut().flatten() {
            match argument {
                StepArgument::DocString { content, .. } => {
                    *content = substitute(content, &row.values)
                }
                StepArgument::DataTable(rows) => {
                    for cell in rows.iter_mut().flat_map(|r| &mut r.cells) {
                        *cell = substitute(cell, &row.values);
                    }
                }
            }
        }
        draft.extra.kind = gherkin::ScenarioKind::Scenario;
        draft.extra.examples.clear();
        self.runnable_draft(&draft)
    }
    /// Every run of scenario `id`: one for a plain scenario (row `None`),
    /// one per example row for an outline.
    pub fn runnables(&self, id: &str) -> Vec<(Option<ExampleRow>, Scenario)> {
        let Some(doc) = self.doc.get(id) else {
            return vec![];
        };
        if !doc.extra.is_outline() {
            return self.runnable(id).map(|s| (None, s)).into_iter().collect();
        }
        doc.extra
            .rows()
            .into_iter()
            .filter_map(|row| Some((self.runnable_row(id, &row.key)?, row)))
            .map(|(s, row)| (Some(row), s))
            .collect()
    }
    fn runnable_draft(&self, draft: &FeatureDraft) -> Option<Scenario> {
        let mut scenario = Scenario::parse_feature(&draft.compose());
        if scenario.own_steps().is_empty() {
            return None;
        }
        scenario.apps = self.apps.clone();
        Some(scenario)
    }
}
fn json_path(feature: &Path) -> PathBuf {
    feature.with_file_name(format!("{}.json", slug_of(feature)))
}
fn slug_of(feature: &Path) -> String {
    let name = feature
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.strip_suffix(FEATURE_EXT).unwrap_or(&name).to_string()
}

/// Where a scenario stands, from its steps and its newest run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScenarioStatus {
    /// No steps yet.
    Draft,
    /// Has steps, never run.
    Ready,
    Passed,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunSummary {
    pub path: PathBuf,
    pub started_unix_ms: u64,
    pub passed: bool,
    /// 1-based step that failed or stopped the run.
    pub stopped_at: Option<usize>,
    /// [`Scenario::fingerprint`] of what was run; absent in older reports.
    pub fingerprint: Option<String>,
}
/// A scenario's status on one platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformStatus {
    pub platform: Platform,
    pub status: ScenarioStatus,
    pub last_run: Option<RunSummary>,
    /// The steps changed since the last run: its result is outdated.
    pub changed: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScenarioSummary {
    pub id: String,
    pub title: String,
    pub steps: usize,
    /// Own tags (`@smoke`, …), not the id or platform tags.
    pub tags: Vec<String>,
    /// Whether the scenario has its own platform tags.
    pub tagged: bool,
    /// One entry per platform the scenario is tested on. For an outline:
    /// all its rows together (passed when every row passed).
    pub platforms: Vec<PlatformStatus>,
    /// Written as a `Scenario Outline` (it runs row by row).
    pub outline: bool,
    /// Every tag it carries, inherited ones included: what tag expressions
    /// match ([`FeatureDoc::tags_of`]).
    pub all_tags: Vec<String>,
    /// An outline's example rows, each with its own status.
    pub rows: Vec<RowSummary>,
}
/// One example row of an outline, with its status per platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowSummary {
    pub key: String,
    /// `Wrong password #2` (table name and row number).
    pub name: String,
    /// `email=a@b.c, password=secret`.
    pub label: String,
    /// The outline's tags and those of the row's `Examples` table.
    pub tags: Vec<String>,
    pub platforms: Vec<PlatformStatus>,
}
impl RowSummary {
    pub fn on(&self, platform: Platform) -> Option<&PlatformStatus> {
        self.platforms.iter().find(|p| p.platform == platform)
    }
}
impl ScenarioSummary {
    pub fn is_draft(&self) -> bool {
        self.steps == 0
    }
    /// Has something to run: steps, and for an outline at least one row.
    pub fn is_runnable(&self) -> bool {
        !self.is_draft() && (!self.outline || !self.rows.is_empty())
    }
    pub fn on(&self, platform: Platform) -> Option<&PlatformStatus> {
        self.platforms.iter().find(|p| p.platform == platform)
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureSummary {
    pub path: PathBuf,
    pub slug: String,
    pub title: String,
    pub platforms: Vec<Platform>,
    pub scenarios: Vec<ScenarioSummary>,
    /// Set when the file could not be read; the feature is still listed.
    pub error: Option<String>,
    /// Things in the file worth a look that do not stop it from running.
    pub notes: Vec<String>,
}
impl FeatureSummary {
    /// On `platform`: scenarios whose newest run passed on their current
    /// steps, and scenarios tested there.
    pub fn tally(&self, platform: Platform) -> (usize, usize) {
        let on: Vec<_> = self
            .scenarios
            .iter()
            .filter_map(|s| s.on(platform))
            .collect();
        let passed = on
            .iter()
            .filter(|p| p.status == ScenarioStatus::Passed && !p.changed)
            .count();
        (passed, on.len())
    }
}

#[derive(Deserialize)]
struct RunHead {
    #[serde(default)]
    started_unix_ms: u64,
    passed: bool,
    #[serde(default)]
    fingerprint: Option<String>,
    #[serde(default)]
    steps: Vec<RunStep>,
}
#[derive(Deserialize)]
struct RunStep {
    index: usize,
    outcome: String,
}

impl Project {
    pub fn features_dir(&self) -> PathBuf {
        self.root.join("features")
    }
    pub fn runs_dir(&self) -> PathBuf {
        self.root.join("runs")
    }
    /// Rewrites older `<slug>.id.feature` files as English `<slug>.feature`.
    /// Steps, scenario ids and runs are kept; a file whose new name is taken is
    /// left as it is.
    fn migrate_legacy_features(&self) {
        let Ok(entries) = fs::read_dir(self.features_dir()) else {
            return;
        };
        for path in entries.filter_map(|e| Some(e.ok()?.path())) {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            let Some(slug) = name.as_deref().and_then(|n| n.strip_suffix(LEGACY_EXT)) else {
                continue;
            };
            let target = path.with_file_name(format!("{slug}{FEATURE_EXT}"));
            if target.exists() {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            if write_atomic(&target, &FeatureDoc::parse(&text).compose()).is_ok() {
                let _ = fs::remove_file(&path);
            }
        }
    }
    /// Every feature, by title; each scenario with its status.
    pub fn features(&self) -> Vec<FeatureSummary> {
        self.migrate_legacy_features();
        let Ok(entries) = fs::read_dir(self.features_dir()) else {
            return vec![];
        };
        let mut features: Vec<FeatureSummary> = entries
            .filter_map(|e| {
                let path = e.ok()?.path();
                let name = path.file_name()?.to_string_lossy();
                (name.ends_with(FEATURE_EXT) && !name.ends_with(LEGACY_EXT)).then_some(path)
            })
            .map(|path| match FeatureFile::load(&path) {
                Ok(file) => FeatureSummary {
                    slug: file.slug(),
                    title: file.doc.feature.clone(),
                    scenarios: file
                        .doc
                        .scenarios
                        .iter()
                        .map(|s| self.summarize(&file, s))
                        .collect(),
                    notes: feature_notes(&file),
                    platforms: file.platforms,
                    path,
                    error: None,
                },
                Err(e) => FeatureSummary {
                    slug: slug_of(&path),
                    title: slug_of(&path),
                    platforms: vec![],
                    scenarios: vec![],
                    path,
                    error: Some(e.to_string()),
                    notes: vec![],
                },
            })
            .collect();
        features.sort_by(|a, b| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.slug.cmp(&b.slug))
        });
        features
    }
    fn summarize(&self, file: &FeatureFile, s: &ScenarioDoc) -> ScenarioSummary {
        let steps = s.steps.iter().filter(|l| !l.trim().is_empty()).count();
        let targets = s.targets(&file.platforms);
        let status = |row: Option<&str>, current: Option<&Scenario>| -> Vec<PlatformStatus> {
            let current = current.map(|r| (r.fingerprint(), r.legacy_fingerprint()));
            targets
                .iter()
                .map(|&platform| {
                    let last_run = self.last_run(&s.id, row, platform);
                    PlatformStatus {
                        platform,
                        status: match (&last_run, steps) {
                            (_, 0) => ScenarioStatus::Draft,
                            (None, _) => ScenarioStatus::Ready,
                            (Some(r), _) if r.passed => ScenarioStatus::Passed,
                            (Some(_), _) => ScenarioStatus::Failed,
                        },
                        // Runs stored before English was the base carry the
                        // older fingerprint of the same steps.
                        changed: match (&last_run, &current) {
                            (Some(r), Some((now, legacy))) => r
                                .fingerprint
                                .as_ref()
                                .is_some_and(|then| then != now && then != legacy),
                            _ => false,
                        },
                        last_run,
                    }
                })
                .collect()
        };
        let outline = s.extra.is_outline();
        let all_tags = file.doc.tags_of(s);
        let (platforms, rows) = if outline {
            let rows: Vec<RowSummary> = s
                .extra
                .rows()
                .into_iter()
                .map(|row| RowSummary {
                    platforms: status(Some(&row.key), file.runnable_row(&s.id, &row.key).as_ref()),
                    name: row.heading(),
                    label: row.label(),
                    tags: with_tags(&all_tags, &row.tags),
                    key: row.key,
                })
                .collect();
            (outline_status(&targets, steps, &rows), rows)
        } else {
            (status(None, file.runnable(&s.id).as_ref()), vec![])
        };
        ScenarioSummary {
            id: s.id.clone(),
            title: s.title.clone(),
            steps,
            tags: s.tags.clone(),
            tagged: !s.platforms.is_empty(),
            platforms,
            outline,
            all_tags,
            rows,
        }
    }
    /// What `waru run` and Run all run: every scenario (each row of an
    /// outline) with steps that `filter` picks, by feature title, in file order.
    pub fn plan_run(&self, filter: &RunFilter) -> Vec<PlannedRun> {
        let mut planned = vec![];
        for feature in self.features() {
            if feature.error.is_some()
                || filter
                    .feature
                    .as_ref()
                    .is_some_and(|slug| *slug != feature.slug)
            {
                continue;
            }
            let Ok(file) = FeatureFile::load(&feature.path) else {
                continue;
            };
            for s in &file.doc.scenarios {
                if !s.targets(&file.platforms).contains(&filter.platform)
                    || !filter.picks_scenario(s)
                {
                    continue;
                }
                let tags = file.doc.tags_of(s);
                for (number, (row, scenario)) in file.runnables(&s.id).into_iter().enumerate() {
                    match &row {
                        Some(row) if !filter.picks_row(number + 1, row) => continue,
                        // A plain scenario has no rows to pick from.
                        None if filter.row.is_some() => continue,
                        _ => {}
                    }
                    let row_tags = match &row {
                        Some(row) => with_tags(&tags, &row.tags),
                        None => tags.clone(),
                    };
                    if filter.tags.as_ref().is_some_and(|e| !e.matches(&row_tags)) {
                        continue;
                    }
                    planned.push(PlannedRun {
                        feature: feature.path.clone(),
                        feature_title: feature.title.clone(),
                        id: s.id.clone(),
                        row: row.map(|r| r.key),
                        title: scenario.title.clone(),
                        scenario,
                    });
                }
            }
        }
        planned
    }
    /// A new feature file with no scenarios, named after its title, tested on
    /// `platforms` (at least one).
    pub fn create_feature(
        &self,
        title: &str,
        acceptance_criteria: &str,
        platforms: &[Platform],
    ) -> Result<FeatureFile> {
        let title = clean_title(title)?;
        if platforms.is_empty() {
            return Err(InspectError::new("feature", "Choose at least one platform"));
        }
        let dir = self.features_dir();
        fs::create_dir_all(&dir).map_err(io)?;
        let base = slugify(&title);
        let mut slug = base.clone();
        let mut n = 1;
        while dir.join(format!("{slug}{FEATURE_EXT}")).exists() {
            n += 1;
            slug = format!("{base}-{n}");
        }
        let file = FeatureFile {
            path: dir.join(format!("{slug}{FEATURE_EXT}")),
            doc: FeatureDoc::new(&title, acceptance_criteria),
            platforms: normalized(platforms),
            apps: BTreeMap::new(),
        };
        file.save()?;
        Ok(file)
    }
    /// Copies a feature as `<title> (copy)`; its scenarios get new ids and no runs.
    pub fn duplicate_feature(&self, path: &Path) -> Result<FeatureFile> {
        let original = FeatureFile::load(path)?;
        let mut copy = self.create_feature(
            &format!("{} (copy)", original.doc.feature),
            "",
            &original.platforms,
        )?;
        copy.doc.description = original.doc.description.clone();
        copy.doc.background = original.doc.background.clone();
        for scenario in &original.doc.scenarios {
            let id = copy.doc.unused_id();
            copy.doc.scenarios.push(ScenarioDoc {
                id,
                ..scenario.clone()
            });
        }
        copy.apps = original.apps;
        copy.save()?;
        Ok(copy)
    }
    /// Moves a feature (its file, bindings and the runs of its scenarios) into
    /// `<trash>/<slug>/`, where Finder can restore it. Returns that folder.
    pub fn trash_feature(&self, path: &Path, trash: &Path) -> Result<PathBuf> {
        let file = FeatureFile::load(path)?;
        let slug = file.slug();
        let mut target = trash.join(format!("{slug} (waru feature)"));
        let mut n = 1;
        while target.exists() {
            n += 1;
            target = trash.join(format!("{slug} (waru feature) {n}"));
        }
        fs::create_dir_all(target.join("runs")).map_err(io)?;
        let moved = |from: &Path, to: PathBuf| -> Result<()> {
            if from.exists() {
                fs::rename(from, to).map_err(|e| {
                    InspectError::new(
                        "feature_io",
                        format!("Cannot move {} to the Trash: {e}", from.display()),
                    )
                })?;
            }
            Ok(())
        };
        moved(path, target.join(path.file_name().unwrap_or_default()))?;
        let json = json_path(path);
        moved(&json, target.join(json.file_name().unwrap_or_default()))?;
        for scenario in &file.doc.scenarios {
            moved(
                &self.runs_dir().join(&scenario.id),
                target.join("runs").join(&scenario.id),
            )?;
        }
        Ok(target)
    }
    /// Where runs of scenario `id` (or of its example row `row`) on `platform`
    /// are kept: `runs/<id>/<platform>/`, and `<row key>/` below it for a row.
    fn run_dir(&self, id: &str, row: Option<&str>, platform: Platform) -> PathBuf {
        let dir = self.runs_dir().join(id).join(platform.key());
        match row {
            Some(key) => dir.join(key),
            None => dir,
        }
    }
    /// Saves a run report (see [`crate::replay::report_json`]) of scenario `id`
    /// (or its example row `row`) on `platform`, as
    /// `runs/<id>/<platform>/[<row key>/]<started ms>.json`.
    pub fn record_run(
        &self,
        id: &str,
        row: Option<&str>,
        platform: Platform,
        started_unix_ms: u64,
        report: &str,
    ) -> Result<PathBuf> {
        let dir = self.run_dir(id, row, platform);
        fs::create_dir_all(&dir).map_err(io)?;
        let path = dir.join(format!("{started_unix_ms}.json"));
        write_atomic(&path, report)?;
        Ok(path)
    }
    /// The newest run of scenario `id` (or its example row `row`) on `platform`.
    pub fn last_run(&self, id: &str, row: Option<&str>, platform: Platform) -> Option<RunSummary> {
        let (stamp, path) = fs::read_dir(self.run_dir(id, row, platform))
            .ok()?
            .filter_map(|e| {
                let path = e.ok()?.path();
                let stamp: u64 = path
                    .file_name()?
                    .to_str()?
                    .strip_suffix(".json")?
                    .parse()
                    .ok()?;
                Some((stamp, path))
            })
            .max()?;
        let head: RunHead = serde_json::from_str(&fs::read_to_string(&path).ok()?).ok()?;
        Some(RunSummary {
            started_unix_ms: if head.started_unix_ms == 0 {
                stamp
            } else {
                head.started_unix_ms
            },
            passed: head.passed,
            stopped_at: head
                .steps
                .iter()
                .find(|s| s.outcome != "passed")
                .map(|s| s.index),
            fingerprint: head.fingerprint,
            path,
        })
    }
}
/// Which scenarios to run: on `platform`, of one feature (by slug) or all,
/// one scenario or all, one example row or all, and those whose tags match.
#[derive(Clone, Debug)]
pub struct RunFilter {
    pub platform: Platform,
    pub feature: Option<String>,
    /// A scenario by its title (any case; an outline's as written, with
    /// `<column>`) or by its id (`b11d3935`, with or without `@id-`).
    pub scenario: Option<String>,
    /// An outline's row: its number among all the outline's rows (1-based),
    /// its heading (`General #2`, any case) or its key.
    pub row: Option<String>,
    pub tags: Option<crate::tags::TagExpr>,
}
impl RunFilter {
    /// Everything on `platform`.
    pub fn on(platform: Platform) -> Self {
        Self {
            platform,
            feature: None,
            scenario: None,
            row: None,
            tags: None,
        }
    }
    /// Whether `s` is the scenario asked for (or none was).
    pub fn picks_scenario(&self, s: &ScenarioDoc) -> bool {
        self.scenario.as_ref().is_none_or(|wanted| {
            let wanted = wanted.trim();
            let id = wanted.strip_prefix("@id-").unwrap_or(wanted);
            s.id == id || s.title.trim().eq_ignore_ascii_case(wanted)
        })
    }
    /// Whether the `number`th row (1-based) of an outline, `row`, is the one
    /// asked for (or none was).
    pub fn picks_row(&self, number: usize, row: &crate::scenario::ExampleRow) -> bool {
        self.row.as_ref().is_none_or(|wanted| {
            let wanted = wanted.trim();
            wanted.parse::<usize>().ok() == Some(number)
                || row.key == wanted
                || row.heading().eq_ignore_ascii_case(wanted)
        })
    }
}
/// One run of [`Project::plan_run`]: a scenario, or one row of an outline.
#[derive(Clone, Debug)]
pub struct PlannedRun {
    pub feature: PathBuf,
    pub feature_title: String,
    pub id: String,
    /// The example row's key, for an outline.
    pub row: Option<String>,
    pub title: String,
    pub scenario: Scenario,
}
fn with_tags(tags: &[String], more: &[String]) -> Vec<String> {
    let mut all = tags.to_vec();
    for tag in more {
        if !all.contains(tag) {
            all.push(tag.clone());
        }
    }
    all
}
/// Notes on a feature file: platform tags above `Feature:` do not choose
/// platforms (the feature's settings do).
fn feature_notes(file: &FeatureFile) -> Vec<String> {
    file.doc
        .extra
        .tags
        .iter()
        .filter(|t| Platform::from_tag(t).is_some())
        .map(|t| {
            format!("{t} above Feature only tags its scenarios; choose the feature's platforms in its settings")
        })
        .collect()
}
/// An outline's status on each platform from its rows: failed when a row
/// failed, passed when every row passed, else ready; changed when a row
/// changed. Its last run is the newest of its rows'.
fn outline_status(targets: &[Platform], steps: usize, rows: &[RowSummary]) -> Vec<PlatformStatus> {
    targets
        .iter()
        .map(|&platform| {
            let of: Vec<&PlatformStatus> = rows.iter().filter_map(|r| r.on(platform)).collect();
            let status = if steps == 0 {
                ScenarioStatus::Draft
            } else if of.iter().any(|p| p.status == ScenarioStatus::Failed) {
                ScenarioStatus::Failed
            } else if !of.is_empty() && of.iter().all(|p| p.status == ScenarioStatus::Passed) {
                ScenarioStatus::Passed
            } else {
                ScenarioStatus::Ready
            };
            PlatformStatus {
                platform,
                status,
                changed: of.iter().any(|p| p.changed),
                last_run: of
                    .iter()
                    .filter_map(|p| p.last_run.clone())
                    .max_by_key(|r| r.started_unix_ms),
            }
        })
        .collect()
}
/// Tags typed by the user ("smoke, @login regresi") as Gherkin tags
/// (`@smoke @login @regresi`): `@` added, duplicates dropped. The id tag and
/// platform tags are set elsewhere, so they are left out.
pub fn parse_tags(text: &str) -> Vec<String> {
    let mut tags: Vec<String> = vec![];
    for word in text.split(|c: char| c.is_whitespace() || c == ',') {
        let name = word.trim_start_matches('@');
        if name.is_empty() || name.starts_with(ID_TAG.trim_start_matches('@')) {
            continue;
        }
        let tag = format!("@{name}");
        if Platform::from_tag(&tag).is_some() || tags.contains(&tag) {
            continue;
        }
        tags.push(tag);
    }
    tags
}
/// Milliseconds since the epoch, for run file names.
pub fn run_stamp() -> u64 {
    now_ms()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "waru-feature-{name}-{}-{}",
            std::process::id(),
            new_id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    const TWO: &str = r#"# language: id
Fitur: Login user
  Pengguna bisa masuk dengan email

  Latar:
    Diasumsikan setiap kali muncul teks "Promo", pengguna tap teks "Tutup"

  @smoke @id-aaaa1111
  Skenario: Login dengan email
    Diasumsikan pengguna membuka aplikasi "Sample App"
    Ketika pengguna tap teks "Masuk"
    Maka teks "Beranda" terlihat

  Skenario: Lupa password
"#;

    #[test]
    fn parses_every_scenario_with_ids_and_shared_parts() {
        let doc = FeatureDoc::parse(TWO);
        assert_eq!(doc.feature, "Login user");
        assert_eq!(doc.description, ["Pengguna bisa masuk dengan email"]);
        assert_eq!(doc.background.len(), 1);
        assert_eq!(doc.scenarios.len(), 2);
        assert_eq!(doc.scenarios[0].id, "aaaa1111");
        assert_eq!(doc.scenarios[0].steps.len(), 3);
        assert!(!doc.scenarios[0].is_draft());
        // The untagged scenario gets a fresh id; it is a draft.
        assert_eq!(doc.scenarios[1].title, "Lupa password");
        assert_eq!(doc.scenarios[1].id.len(), 8);
        assert!(doc.scenarios[1].is_draft());
    }

    #[test]
    fn compose_round_trips() {
        let doc = FeatureDoc::parse(TWO);
        let text = doc.compose();
        // An Indonesian file is written back in English.
        assert!(text.starts_with("# language: en\n"), "{text}");
        assert!(text.contains("@id-aaaa1111 @smoke\n  Scenario: Login dengan email"));
        assert!(text.contains("# Draft: no steps yet"));
        assert!(!text.contains("pengguna"), "{text}");
        assert_eq!(FeatureDoc::parse(&text), doc);
        assert_eq!(FeatureDoc::parse(&text).compose(), text);
    }

    #[test]
    fn scenario_edits_keep_ids_and_shared_parts() {
        let mut doc = FeatureDoc::parse(TWO);
        let id = doc.add_scenario("  Password   salah ").unwrap();
        assert_eq!(doc.get(&id).unwrap().title, "Password salah");
        assert!(doc.add_scenario("  ").is_err());
        let copy = doc.duplicate_scenario("aaaa1111").unwrap();
        assert_eq!(doc.scenarios[1].id, copy);
        assert_eq!(doc.scenarios[1].title, "Login dengan email (copy)");
        assert_eq!(doc.scenarios[1].steps.len(), 3);
        doc.rename_scenario(&copy, "Login lewat SSO").unwrap();
        doc.remove_scenario(&id).unwrap();
        assert!(doc.remove_scenario(&id).is_err());
        assert_eq!(doc.scenarios.len(), 3);

        // The editor's draft carries the shared parts; edits come back.
        let mut draft = doc.draft("aaaa1111").unwrap();
        assert_eq!(draft.background.len(), 1);
        draft.title = "Login email".into();
        draft.steps.push("teks \"Profil\" terlihat".into());
        draft.description = vec!["AC baru".into()];
        doc.apply_draft("aaaa1111", &draft).unwrap();
        assert_eq!(doc.scenarios[0].steps.len(), 4);
        assert_eq!(doc.description, ["AC baru"]);
        assert_eq!(doc.scenarios[1].steps.len(), 3);
    }

    #[test]
    fn slugify_names_files() {
        assert_eq!(slugify("Login User (QA)!"), "login-user-qa");
        assert_eq!(slugify("  --  "), "fitur");
        assert_eq!(slugify("Ganti bahasa — Settings"), "ganti-bahasa-settings");
    }

    #[test]
    fn platform_tags_round_trip_and_set_targets() {
        let text = "Fitur: Notifikasi\n\n  @id-n1 @IOS @android @smoke\n  Skenario: Izinkan\n    Ketika pengguna tap teks \"Izinkan\"\n\n  @id-n2\n  Skenario: Semua\n    Maka teks \"OK\" terlihat\n";
        let mut doc = FeatureDoc::parse(text);
        let tagged = &doc.scenarios[0];
        assert_eq!(tagged.platforms, [Platform::Android, Platform::Ios]);
        assert_eq!(tagged.tags, ["@smoke"]);
        assert!(
            doc.compose()
                .contains("@id-n1 @android @ios @smoke\n  Scenario: Izinkan")
        );
        assert_eq!(FeatureDoc::parse(&doc.compose()), doc);

        let feature = [Platform::Web, Platform::Android];
        assert_eq!(
            doc.scenarios[1].targets(&feature),
            [Platform::Android, Platform::Web]
        );
        assert_eq!(
            doc.scenarios[0].targets(&feature),
            [Platform::Android, Platform::Ios]
        );
        doc.set_scenario_platforms("n2", &[Platform::Web, Platform::Web])
            .unwrap();
        assert_eq!(doc.scenarios[1].platforms, [Platform::Web]);
        doc.set_scenario_platforms("n2", &[]).unwrap();
        assert!(doc.compose().contains("  @id-n2\n  Scenario: Semua"));
    }

    #[test]
    fn project_features_with_status_per_platform() {
        let root = temp("project");
        let project = Project::create(&root, "QA").unwrap();
        assert!(project.features().is_empty());
        let both = [Platform::Ios, Platform::Android];
        assert!(project.create_feature("Login user", "", &[]).is_err());
        let mut login = project
            .create_feature("Login user", "Pengguna bisa masuk", &both)
            .unwrap();
        assert_eq!(login.slug(), "login-user");
        assert_eq!(login.platforms, [Platform::Android, Platform::Ios]);
        // Same title: a second file, not an overwrite.
        let other = project
            .create_feature("Login user", "", &[Platform::Web])
            .unwrap();
        assert_eq!(other.slug(), "login-user-2");
        login.doc = FeatureDoc::parse(TWO);
        let draft_id = login.doc.add_scenario("Belum direkam").unwrap();
        let android_only = login.doc.add_scenario("Izinkan notifikasi").unwrap();
        login
            .doc
            .set_scenario_platforms(&android_only, &[Platform::Android])
            .unwrap();
        let mut draft = login.doc.draft(&android_only).unwrap();
        draft.steps = vec!["pengguna tap teks \"Izinkan\"".into()];
        login.doc.apply_draft(&android_only, &draft).unwrap();
        login.apps.insert(
            "Sample App".into(),
            AppBinding {
                android: Some("com.example.app".into()),
                ..Default::default()
            },
        );
        login.save().unwrap();

        let reloaded = FeatureFile::load(&login.path).unwrap();
        assert_eq!(reloaded, login);
        assert_eq!(reloaded.targets(&android_only), [Platform::Android]);
        assert_eq!(
            reloaded.targets("aaaa1111"),
            [Platform::Android, Platform::Ios]
        );
        let runnable = reloaded.runnable("aaaa1111").unwrap();
        assert_eq!(runnable.title, "Login dengan email");
        assert_eq!(runnable.popups.len(), 1);
        assert_eq!(
            runnable.apps["Sample App"].android.as_deref(),
            Some("com.example.app")
        );
        assert!(reloaded.runnable(&draft_id).is_none());

        let report = |passed: bool| {
            format!(
                r#"{{"started_unix_ms":0,"passed":{passed},"steps":[{{"index":1,"outcome":"passed"}},{{"index":2,"outcome":"failed"}}]}}"#
            )
        };
        let a = Platform::Android;
        project
            .record_run("aaaa1111", None, a, 100, &report(false))
            .unwrap();
        let path = project
            .record_run("aaaa1111", None, a, 900, &report(true))
            .unwrap();
        assert!(path.ends_with("runs/aaaa1111/android/900.json"));
        project
            .record_run("aaaa1111", None, Platform::Ios, 950, &report(false))
            .unwrap();
        project
            .record_run(&android_only, None, a, 10, &report(true))
            .unwrap();

        let features = project.features();
        assert_eq!(features.len(), 2);
        let f = &features[0];
        assert_eq!(f.title, "Login user");
        assert_eq!(f.platforms, [Platform::Android, Platform::Ios]);
        let email = &f.scenarios[0];
        assert_eq!(email.on(a).unwrap().status, ScenarioStatus::Passed);
        assert_eq!(
            email.on(Platform::Ios).unwrap().status,
            ScenarioStatus::Failed
        );
        assert!(email.on(Platform::Web).is_none());
        let run = email.on(a).unwrap().last_run.as_ref().unwrap();
        assert_eq!((run.started_unix_ms, run.passed), (900, true));
        assert_eq!(run.stopped_at, Some(2));
        // `Lupa password` and the new scenario have no steps: drafts everywhere.
        assert!(f.scenarios[1].is_draft() && f.scenarios[2].is_draft());
        assert!(
            f.scenarios[1]
                .platforms
                .iter()
                .all(|p| p.status == ScenarioStatus::Draft)
        );
        let notif = &f.scenarios[3];
        assert!(notif.tagged);
        assert_eq!(notif.platforms.len(), 1);
        assert_eq!(notif.on(a).unwrap().status, ScenarioStatus::Passed);
        // Android: Email login and notifications passed, of 4 scenarios tested there.
        assert_eq!(f.tally(a), (2, 4));
        assert_eq!(f.tally(Platform::Ios), (0, 3));
        assert_eq!(f.tally(Platform::Web), (0, 0));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn update_edits_feature_and_keeps_scenarios() {
        let root = temp("edit");
        let project = Project::create(&root, "QA").unwrap();
        let login = project
            .create_feature("Login", "", &[Platform::Android])
            .unwrap();
        let id = FeatureFile::update(&login.path, |f| f.doc.add_scenario("Masuk")).unwrap();
        FeatureFile::update(&login.path, |f| {
            f.edit(
                " Login  user ",
                "AC 1\n\nAC 2",
                &[Platform::Web, Platform::Ios],
            )
        })
        .unwrap();
        let file = FeatureFile::load(&login.path).unwrap();
        assert_eq!(file.doc.feature, "Login user");
        assert_eq!(file.doc.description, ["AC 1", "AC 2"]);
        assert_eq!(file.platforms, [Platform::Ios, Platform::Web]);
        assert_eq!(file.doc.scenarios[0].id, id);
        // A failed change saves nothing.
        assert!(FeatureFile::update(&login.path, |f| f.edit("X", "", &[])).is_err());
        assert!(FeatureFile::update(&login.path, |f| f.edit("  ", "", &[Platform::Web])).is_err());
        assert_eq!(FeatureFile::load(&login.path).unwrap(), file);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn duplicate_and_trash_feature() {
        let root = temp("dup");
        let project = Project::create(&root, "QA").unwrap();
        let mut login = project
            .create_feature("Login user", "AC", &[Platform::Android, Platform::Web])
            .unwrap();
        login.doc.scenarios = FeatureDoc::parse(TWO).scenarios;
        login.save().unwrap();
        project
            .record_run("aaaa1111", None, Platform::Web, 1, r#"{"passed":true}"#)
            .unwrap();

        let copy = project.duplicate_feature(&login.path).unwrap();
        assert_eq!(copy.doc.feature, "Login user (copy)");
        assert_eq!(copy.doc.description, ["AC"]);
        assert_eq!(copy.platforms, [Platform::Android, Platform::Web]);
        assert_eq!(copy.doc.scenarios.len(), 2);
        assert_ne!(copy.doc.scenarios[0].id, "aaaa1111");
        assert!(
            project
                .last_run(&copy.doc.scenarios[0].id, None, Platform::Web)
                .is_none()
        );

        let trash = root.join(".Trash");
        fs::create_dir_all(&trash).unwrap();
        let moved = project.trash_feature(&login.path, &trash).unwrap();
        assert!(!login.path.exists());
        assert!(moved.join("login-user.feature").is_file());
        assert!(moved.join("login-user.json").is_file());
        assert!(moved.join("runs/aaaa1111/web/1.json").is_file());
        assert_eq!(project.features().len(), 1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn edited_steps_mark_the_last_run_as_changed() {
        let root = temp("changed");
        let project = Project::create(&root, "QA").unwrap();
        let file = project
            .create_feature("Login", "", &[Platform::Android])
            .unwrap();
        let id = FeatureFile::update(&file.path, |f| {
            let id = f.doc.add_scenario("Masuk")?;
            let mut draft = f.doc.draft(&id).unwrap();
            draft.steps = vec!["pengguna tap teks \"Masuk\"".into()];
            f.doc.apply_draft(&id, &draft)?;
            Ok(id)
        })
        .unwrap();
        let scenario = FeatureFile::load(&file.path)
            .unwrap()
            .runnable(&id)
            .unwrap();
        let report = crate::replay::report_json(&scenario, "emu", 5, &[]);
        project
            .record_run(&id, None, Platform::Android, 5, &report)
            .unwrap();
        let status = |p: &Project| p.features()[0].scenarios[0].platforms[0].clone();
        assert!(!status(&project).changed);
        // A renamed scenario runs the same steps: not changed.
        FeatureFile::update(&file.path, |f| f.doc.rename_scenario(&id, "Masuk user")).unwrap();
        assert!(!status(&project).changed);
        FeatureFile::update(&file.path, |f| {
            let mut draft = f.doc.draft(&id).unwrap();
            draft.steps.push("teks \"Beranda\" terlihat".into());
            f.doc.apply_draft(&id, &draft)
        })
        .unwrap();
        let now = status(&project);
        assert!(now.changed && now.last_run.is_some());
        assert_eq!(project.features()[0].tally(Platform::Android).0, 0);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn older_indonesian_files_become_english_and_keep_their_runs() {
        let root = temp("legacy");
        let project = Project::create(&root, "QA").unwrap();
        let dir = project.features_dir();
        fs::create_dir_all(&dir).unwrap();
        let legacy = "# language: id\nFitur: Login\n\n  @id-aaaa1111 @smoke\n  Skenario: Masuk\n    Ketika pengguna tap teks \"Masuk\"\n    Maka teks \"Beranda\" terlihat\n";
        fs::write(dir.join("login.id.feature"), legacy).unwrap();
        // A run stored before English was the base: its fingerprint is the
        // Indonesian one.
        let scenario = Scenario::parse_feature(legacy);
        let mut report: serde_json::Value =
            serde_json::from_str(&crate::replay::report_json(&scenario, "emu", 5, &[])).unwrap();
        report["fingerprint"] = scenario.legacy_fingerprint().into();
        report["passed"] = true.into();
        project
            .record_run("aaaa1111", None, Platform::Android, 5, &report.to_string())
            .unwrap();
        let features = project.features();
        assert!(!dir.join("login.id.feature").exists());
        let text = fs::read_to_string(dir.join("login.feature")).unwrap();
        assert!(
            text.contains("  Scenario: Masuk\n    When the user taps text \"Masuk\"\n"),
            "{text}"
        );
        let status = &features[0].scenarios[0];
        assert_eq!(
            (status.id.as_str(), status.tags.clone()),
            ("aaaa1111", vec!["@smoke".to_string()])
        );
        assert_eq!(status.platforms[0].status, ScenarioStatus::Passed);
        assert!(!status.platforms[0].changed);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn tags_are_parsed_and_saved_on_the_scenario() {
        assert_eq!(
            parse_tags("smoke, @login  smoke @android @id-1234 regresi"),
            ["@smoke", "@login", "@regresi"]
        );
        let mut doc = FeatureDoc::new("Login", "");
        let id = doc.add_scenario("Masuk").unwrap();
        doc.set_scenario_platforms(&id, &[Platform::Android])
            .unwrap();
        doc.set_scenario_tags(&id, &parse_tags("smoke")).unwrap();
        let text = doc.compose();
        assert!(
            text.contains(&format!("@id-{id} @android @smoke\n")),
            "{text}"
        );
        let back = FeatureDoc::parse(&text);
        assert_eq!(back.get(&id).unwrap().tags, ["@smoke"]);
    }
}
