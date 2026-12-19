//! Projects: folders that hold recordings, and the per-user list of them.
//!
//! A project is any folder with a `waru.project.json`; its sessions live in
//! `<folder>/recordings/`. The registry (`projects.json` in the config folder)
//! remembers which folders are projects and which one was open last. Removing a
//! project from the registry never touches its files.
use crate::{InspectError, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const MANIFEST: &str = "waru.project.json";
pub const REGISTRY: &str = "projects.json";
/// Name given to the project made on first run.
pub const DEFAULT_NAME: &str = "Default";

fn io(e: impl std::fmt::Display) -> InspectError {
    InspectError::new("project_io", e.to_string())
}
fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, content).map_err(io)?;
    fs::rename(temp, path).map_err(io)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: u32,
    pub name: String,
    /// Android package of the app under test, when the project is about one app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_package: Option<String>,
    #[serde(default)]
    pub created_unix_ms: u64,
}

/// What a new project's `.gitignore` holds.
pub const GITIGNORE: &str = "# Written by waru. Run results and recordings stay on this computer;\n# commit waru.project.json and features/.\nruns/\nrecordings/\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub root: PathBuf,
    pub manifest: Manifest,
}
impl Project {
    /// Reads the project in `root`.
    pub fn open(root: &Path) -> Result<Self> {
        let path = root.join(MANIFEST);
        let text = fs::read_to_string(&path)
            .map_err(|e| InspectError::new("project", format!("{}: {e}", path.display())))?;
        let manifest = serde_json::from_str(&text)
            .map_err(|e| InspectError::new("project", format!("{}: {e}", path.display())))?;
        Ok(Self {
            root: root.to_path_buf(),
            manifest,
        })
    }
    /// Makes `root` a project (creating the folder if needed). Refuses a folder
    /// that already is one, so an existing manifest is never overwritten.
    pub fn create(root: &Path, name: &str) -> Result<Self> {
        let name = name.trim();
        if name.is_empty() {
            return Err(InspectError::new("project", "Project name is empty"));
        }
        if root.join(MANIFEST).exists() {
            return Err(InspectError::new(
                "project",
                format!("{} is already a waru. project", root.display()),
            ));
        }
        fs::create_dir_all(root).map_err(io)?;
        let project = Self {
            root: root.to_path_buf(),
            manifest: Manifest {
                schema_version: 1,
                name: name.into(),
                app_package: None,
                created_unix_ms: SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
            },
        };
        project.save()?;
        project.ensure_gitignore()?;
        Ok(project)
    }
    /// Writes `.gitignore` (run results and recordings stay local; features
    /// and the manifest go in git) unless the project already has one, which is
    /// never changed. True when it was written.
    pub fn ensure_gitignore(&self) -> Result<bool> {
        let path = self.root.join(".gitignore");
        if path.exists() {
            return Ok(false);
        }
        write_atomic(&path, GITIGNORE)?;
        Ok(true)
    }
    pub fn save(&self) -> Result<()> {
        let json = serde_json::to_string_pretty(&self.manifest).map_err(io)?;
        write_atomic(&self.root.join(MANIFEST), &(json + "\n"))
    }
    pub fn name(&self) -> &str {
        &self.manifest.name
    }
    /// Where this project's sessions are saved.
    pub fn recordings_dir(&self) -> PathBuf {
        self.root.join("recordings")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    pub schema_version: u32,
    /// Project folders, in the order they were added.
    pub projects: Vec<PathBuf>,
    #[serde(default)]
    pub active: Option<PathBuf>,
    /// The language steps read in inside waru. (files stay English).
    #[serde(default)]
    pub language: crate::scenario::Lang,
}
impl Registry {
    /// `None` when the file does not exist yet (first run).
    pub fn load(config_dir: &Path) -> Result<Option<Self>> {
        let path = config_dir.join(REGISTRY);
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| InspectError::new("project", format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(e)),
        }
    }
    pub fn save(&self, config_dir: &Path) -> Result<()> {
        fs::create_dir_all(config_dir).map_err(io)?;
        let json = serde_json::to_string_pretty(self).map_err(io)?;
        write_atomic(&config_dir.join(REGISTRY), &(json + "\n"))
    }
    /// Adds `root` (once) and makes it the active project.
    pub fn add(&mut self, root: &Path) {
        if !self.projects.iter().any(|p| p == root) {
            self.projects.push(root.to_path_buf());
        }
        self.active = Some(root.to_path_buf());
    }
    /// Forgets `root`; its files stay. The next project becomes active if it was.
    pub fn remove(&mut self, root: &Path) {
        self.projects.retain(|p| p != root);
        if self.active.as_deref() == Some(root) {
            self.active = self.projects.first().cloned();
        }
    }
    /// Every listed project; folders that no longer open are paired with the error.
    pub fn projects(&self) -> Vec<(PathBuf, Result<Project>)> {
        self.projects
            .iter()
            .map(|p| (p.clone(), Project::open(p)))
            .collect()
    }
}

/// The registry and the project to open at startup.
#[derive(Debug)]
pub struct Workspace {
    pub config_dir: PathBuf,
    pub registry: Registry,
    pub active: Option<Project>,
}
impl Workspace {
    /// Loads the registry, making one on first run:
    /// - a `legacy` folder that is a project, or holds a `recordings/` folder from
    ///   before projects existed, becomes the first project (nothing is moved);
    /// - otherwise a project named [`DEFAULT_NAME`] is made in `fallback_root`.
    ///
    /// The active project is the one open last, else the first that still opens.
    /// The user's workspace: [`config_dir`], the current folder as the legacy
    /// project, and [`default_project_root`] as the fallback.
    pub fn open_default() -> Result<Self> {
        let cwd =
            std::env::current_dir().map_err(|e| InspectError::new("project", e.to_string()))?;
        Self::bootstrap(&config_dir(), &cwd, &default_project_root())
    }
    pub fn bootstrap(config_dir: &Path, legacy: &Path, fallback_root: &Path) -> Result<Self> {
        let (mut registry, mut changed) = match Registry::load(config_dir)? {
            Some(registry) => (registry, false),
            None => {
                let mut registry = Registry {
                    schema_version: 1,
                    ..Default::default()
                };
                let first = if legacy.join(MANIFEST).is_file() {
                    Project::open(legacy)?
                } else if legacy.join("recordings").is_dir() {
                    Project::create(legacy, DEFAULT_NAME)?
                } else if fallback_root.join(MANIFEST).is_file() {
                    Project::open(fallback_root)?
                } else {
                    Project::create(fallback_root, DEFAULT_NAME)?
                };
                registry.add(&first.root);
                (registry, true)
            }
        };
        let active = registry
            .active
            .as_deref()
            .and_then(|p| Project::open(p).ok())
            .or_else(|| registry.projects.iter().find_map(|p| Project::open(p).ok()));
        let active_root = active.as_ref().map(|p| p.root.clone());
        if registry.active != active_root {
            registry.active = active_root;
            changed = true;
        }
        if changed {
            registry.save(config_dir)?;
        }
        Ok(Self {
            config_dir: config_dir.to_path_buf(),
            registry,
            active,
        })
    }
    fn activate(&mut self, project: Project) -> Result<()> {
        // An older project gets the .gitignore new ones have; a folder that
        // cannot take one still opens.
        let _ = project.ensure_gitignore();
        self.registry.add(&project.root);
        self.active = Some(project);
        self.registry.save(&self.config_dir)
    }
    /// Makes a new project in `root`, named after the folder, and opens it.
    pub fn create_project(&mut self, root: &Path) -> Result<()> {
        let project = Project::create(root, &folder_name(root))?;
        self.activate(project)
    }
    /// Opens the project in `root`. A folder that is not one yet becomes one,
    /// named after the folder (its existing `recordings/` are kept).
    pub fn open_project(&mut self, root: &Path) -> Result<()> {
        let project = if root.join(MANIFEST).is_file() {
            Project::open(root)?
        } else {
            Project::create(root, &folder_name(root))?
        };
        self.activate(project)
    }
    /// The language steps read in inside waru.
    pub fn language(&self) -> crate::scenario::Lang {
        self.registry.language
    }
    pub fn set_language(&mut self, lang: crate::scenario::Lang) -> Result<()> {
        self.registry.language = lang;
        self.registry.save(&self.config_dir)
    }
    /// Forgets `root` (files stay); the first project that still opens becomes
    /// active when it was.
    pub fn remove_project(&mut self, root: &Path) -> Result<()> {
        self.registry.remove(root);
        if self.active.as_ref().is_some_and(|p| p.root == root) {
            self.active = self
                .registry
                .projects
                .iter()
                .find_map(|p| Project::open(p).ok());
            self.registry.active = self.active.as_ref().map(|p| p.root.clone());
        }
        self.registry.save(&self.config_dir)
    }
}
fn folder_name(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_NAME.into())
}

/// One saved recording, as listed under Evidence in the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionSummary {
    pub dir: PathBuf,
    pub id: String,
    pub title: String,
    pub started_unix_ms: u64,
    pub duration_ms: u64,
    pub evidence_only: bool,
    /// Outcome of the newest `replay-*.json`, if the scenario was ever run.
    pub last_replay: Option<bool>,
    /// Id of the feature scenario this recording is evidence for.
    pub scenario_id: Option<String>,
    /// Set when `session.json` could not be read; the folder is still listed.
    pub error: Option<String>,
}
impl SessionSummary {
    /// Title search: every word of `query` appears in the title (case ignored).
    pub fn matches(&self, query: &str) -> bool {
        let title = self.title.to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|word| title.contains(word))
    }
}
#[derive(Deserialize)]
struct SessionHead {
    #[serde(default)]
    title: String,
    #[serde(default)]
    started_unix_ms: u64,
    #[serde(default)]
    duration_ms: u64,
    #[serde(default)]
    evidence_only: bool,
    #[serde(default)]
    scenario: Option<LinkHead>,
}
#[derive(Deserialize)]
struct LinkHead {
    id: String,
}
#[derive(Deserialize)]
struct ReplayHead {
    passed: bool,
}
fn summarize(dir: &Path) -> Option<SessionSummary> {
    let session = dir.join("session.json");
    if !session.is_file() {
        return None;
    }
    let id = dir.file_name()?.to_string_lossy().into_owned();
    let head = fs::read_to_string(&session)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str::<SessionHead>(&t).map_err(|e| e.to_string()));
    // `replay-<unix ms>.json`: the newest has the largest timestamp.
    let last_replay = fs::read_dir(dir)
        .ok()?
        .filter_map(|e| {
            let name = e.ok()?.file_name().to_string_lossy().into_owned();
            let stamp: u64 = name
                .strip_prefix("replay-")?
                .strip_suffix(".json")?
                .parse()
                .ok()?;
            Some((stamp, name))
        })
        .max()
        .and_then(|(_, name)| fs::read_to_string(dir.join(name)).ok())
        .and_then(|t| serde_json::from_str::<ReplayHead>(&t).ok())
        .map(|r| r.passed);
    Some(match head {
        Ok(h) => SessionSummary {
            dir: dir.to_path_buf(),
            title: if h.title.trim().is_empty() {
                "Untitled session".into()
            } else {
                h.title
            },
            id,
            started_unix_ms: h.started_unix_ms,
            duration_ms: h.duration_ms,
            evidence_only: h.evidence_only,
            last_replay,
            scenario_id: h.scenario.map(|l| l.id),
            error: None,
        },
        Err(e) => SessionSummary {
            dir: dir.to_path_buf(),
            title: id.clone(),
            id,
            started_unix_ms: 0,
            duration_ms: 0,
            evidence_only: false,
            last_replay,
            scenario_id: None,
            error: Some(e),
        },
    })
}
/// Sessions saved in `recordings`, newest first. A missing folder is empty.
pub fn list_sessions(recordings: &Path) -> Vec<SessionSummary> {
    let Ok(entries) = fs::read_dir(recordings) else {
        return vec![];
    };
    let mut sessions: Vec<_> = entries.filter_map(|e| summarize(&e.ok()?.path())).collect();
    sessions.sort_by(|a, b| {
        b.started_unix_ms
            .cmp(&a.started_unix_ms)
            .then_with(|| b.id.cmp(&a.id))
    });
    sessions
}

/// `WARU_CONFIG_DIR`, else `~/Library/Application Support/waru`.
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("WARU_CONFIG_DIR") {
        return dir.into();
    }
    home().join("Library/Application Support/waru")
}
/// Where the first project is made when there is nothing to migrate.
pub fn default_project_root() -> PathBuf {
    home().join("Documents/waru").join(DEFAULT_NAME)
}
fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "waru-project-{name}-{}-{:?}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn projects_get_a_gitignore_but_keep_their_own() {
        let dir = temp("gitignore");
        let made = Project::create(&dir.join("new"), "New").unwrap();
        let text = fs::read_to_string(made.root.join(".gitignore")).unwrap();
        assert!(
            text.contains("\nruns/\n") && text.contains("\nrecordings/\n"),
            "{text}"
        );
        assert!(!made.ensure_gitignore().unwrap());
        // An older project with its own .gitignore: left as it is.
        let old = dir.join("old");
        fs::create_dir_all(&old).unwrap();
        fs::write(
            old.join(MANIFEST),
            r#"{"schema_version":1,"name":"Old","created_unix_ms":1}"#,
        )
        .unwrap();
        fs::write(old.join(".gitignore"), "build/\n").unwrap();
        let config = dir.join("config");
        let mut ws =
            Workspace::bootstrap(&config, &dir.join("none"), &dir.join("fallback")).unwrap();
        ws.open_project(&old).unwrap();
        assert_eq!(
            fs::read_to_string(old.join(".gitignore")).unwrap(),
            "build/\n"
        );
        // One without: opening it writes one.
        let bare = dir.join("bare");
        fs::create_dir_all(&bare).unwrap();
        fs::write(
            bare.join(MANIFEST),
            r#"{"schema_version":1,"name":"Bare","created_unix_ms":1}"#,
        )
        .unwrap();
        ws.open_project(&bare).unwrap();
        assert_eq!(
            fs::read_to_string(bare.join(".gitignore")).unwrap(),
            GITIGNORE
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn create_open_and_refuse_overwrite() {
        let dir = temp("create");
        let root = dir.join("Sample App");
        let made = Project::create(&root, "  Sample App ").unwrap();
        assert_eq!(made.name(), "Sample App");
        assert_eq!(made.recordings_dir(), root.join("recordings"));
        assert_eq!(Project::open(&root).unwrap(), made);
        assert!(Project::create(&root, "Other").is_err());
        assert!(Project::create(&dir.join("x"), "  ").is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn first_run_migrates_legacy_recordings_without_moving_them() {
        let dir = temp("legacy");
        let legacy = dir.join("waru");
        fs::create_dir_all(legacy.join("recordings/session-1")).unwrap();
        let config = dir.join("config");
        let ws = Workspace::bootstrap(&config, &legacy, &dir.join("fallback")).unwrap();
        let active = ws.active.unwrap();
        assert_eq!(active.root, legacy);
        assert_eq!(active.name(), DEFAULT_NAME);
        assert!(legacy.join("recordings/session-1").is_dir());
        assert!(!dir.join("fallback").exists());
        assert_eq!(ws.registry.projects, vec![legacy.clone()]);
        // Second run reads the saved registry and does not create anything new.
        let again = Workspace::bootstrap(&config, &dir.join("elsewhere"), &dir.join("fb")).unwrap();
        assert_eq!(again.active.unwrap().root, legacy);
        assert!(!dir.join("fb").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lists_sessions_newest_first_with_replay_outcome() {
        let dir = temp("sessions");
        let rec = dir.join("recordings");
        let write = |id: &str, json: &str| {
            fs::create_dir_all(rec.join(id)).unwrap();
            fs::write(rec.join(id).join("session.json"), json).unwrap();
        };
        write(
            "old",
            r#"{"title":"Login user","started_unix_ms":1,"evidence_only":false}"#,
        );
        write(
            "new",
            r#"{"title":"Bug crash home","started_unix_ms":5,"evidence_only":true}"#,
        );
        write("broken", "{not json");
        fs::create_dir_all(rec.join("no-session")).unwrap();
        fs::write(rec.join("old/replay-100.json"), r#"{"passed":true}"#).unwrap();
        fs::write(rec.join("old/replay-900.json"), r#"{"passed":false}"#).unwrap();
        let list = list_sessions(&rec);
        let ids: Vec<_> = list.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["new", "old", "broken"]);
        assert!(list[0].evidence_only && list[0].last_replay.is_none());
        assert_eq!(list[1].last_replay, Some(false));
        assert!(list[2].error.is_some());
        assert!(list[1].matches("  USER  login"));
        assert!(!list[1].matches("user admin"));
        assert!(list_sessions(&dir.join("missing")).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn open_create_and_remove_projects() {
        let dir = temp("manage");
        let config = dir.join("config");
        let mut ws = Workspace::bootstrap(&config, &dir.join("cwd"), &dir.join("Default")).unwrap();
        // A plain folder (e.g. old recordings) becomes a project named after it.
        fs::create_dir_all(dir.join("MyShop/recordings")).unwrap();
        ws.open_project(&dir.join("MyShop")).unwrap();
        assert_eq!(ws.active.as_ref().unwrap().name(), "MyShop");
        ws.create_project(&dir.join("Rapor")).unwrap();
        assert!(ws.create_project(&dir.join("Rapor")).is_err());
        assert_eq!(ws.registry.projects.len(), 3);
        ws.remove_project(&dir.join("Rapor")).unwrap();
        assert_eq!(ws.active.as_ref().unwrap().name(), DEFAULT_NAME);
        assert!(dir.join("Rapor").join(MANIFEST).is_file());
        let saved = Registry::load(&config).unwrap().unwrap();
        assert_eq!(saved.projects.len(), 2);
        assert_eq!(saved.active, Some(dir.join("Default")));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn first_run_without_legacy_makes_default_project() {
        let dir = temp("fresh");
        let fallback = dir.join("Documents/waru/Default");
        let ws = Workspace::bootstrap(&dir.join("config"), &dir.join("cwd"), &fallback).unwrap();
        assert_eq!(ws.active.unwrap().root, fallback);
        assert!(fallback.join(MANIFEST).is_file());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_active_project_falls_back_and_remove_keeps_files() {
        let dir = temp("fallback");
        let config = dir.join("config");
        let a = Project::create(&dir.join("a"), "A").unwrap();
        let b = Project::create(&dir.join("b"), "B").unwrap();
        let mut registry = Registry {
            schema_version: 1,
            ..Default::default()
        };
        registry.add(&dir.join("gone"));
        registry.add(&a.root);
        registry.add(&b.root);
        registry.add(&dir.join("gone"));
        assert_eq!(registry.projects.len(), 3);
        registry.save(&config).unwrap();
        let ws = Workspace::bootstrap(&config, &dir, &dir.join("fb")).unwrap();
        assert_eq!(ws.active.as_ref().unwrap().root, a.root);
        assert_eq!(
            Registry::load(&config).unwrap().unwrap().active,
            Some(a.root.clone())
        );
        let listed = ws.registry.projects();
        assert!(listed[0].1.is_err());
        let mut registry = ws.registry;
        registry.remove(&a.root);
        assert_eq!(registry.active, Some(dir.join("gone")));
        assert!(a.root.join(MANIFEST).is_file());
        fs::remove_dir_all(dir).unwrap();
    }
}
