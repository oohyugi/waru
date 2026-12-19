//! Changes to saved sessions: rename, duplicate and move to the Trash.
//!
//! A session folder holds `session.json` (the source of the title and acceptance
//! criteria), `report.html` made from it, and for scenario recordings the
//! `scenario.feature` QA may have edited plus `scenario.json` derived from it.
//! Renaming keeps the feature's steps and popup rules as they are.
use crate::{
    InspectError, Result,
    feature::FeatureFile,
    scenario::{FeatureDraft, PopupRule, Scenario, Step},
    session::ManualSession,
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

fn io(e: impl std::fmt::Display) -> InspectError {
    InspectError::new("session_io", e.to_string())
}
fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    fs::write(&temp, content).map_err(io)?;
    fs::rename(&temp, path).map_err(io)
}

pub fn load_session(dir: &Path) -> Result<ManualSession> {
    let text = fs::read_to_string(dir.join("session.json")).map_err(io)?;
    serde_json::from_str(&text).map_err(io)
}
/// Writes `session.json` and the `report.html` made from it.
fn save_session(dir: &Path, session: &ManualSession) -> Result<()> {
    write_atomic(&dir.join("session.json"), &session.json())?;
    write_atomic(&dir.join("report.html"), &session.html())
}
fn clean_title(title: &str) -> Result<String> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return Err(InspectError::new("session", "Title is empty"));
    }
    Ok(title)
}

/// Sets the title and acceptance criteria in `session.json` and `report.html`
/// only. Used after the scenario editor saved the feature itself.
pub fn update_session_meta(
    dir: &Path,
    title: &str,
    acceptance_criteria: &str,
) -> Result<ManualSession> {
    let mut session = load_session(dir)?;
    session.title = clean_title(title)?;
    session.acceptance_criteria = acceptance_criteria.trim().to_string();
    save_session(dir, &session)?;
    Ok(session)
}

/// Renames a session: `session.json`, `report.html` and, when there is one, the
/// feature's `Fitur:`/`Skenario:` names and description (its steps are kept).
pub fn rename_session(dir: &Path, title: &str, acceptance_criteria: &str) -> Result<ManualSession> {
    let session = update_session_meta(dir, title, acceptance_criteria)?;
    let feature = Scenario::feature_path(dir);
    if !session.evidence_only && feature.is_file() {
        let text = fs::read_to_string(&feature).map_err(io)?;
        let mut draft = FeatureDraft::parse(&text);
        draft.feature = session.title.clone();
        draft.title = session.title.clone();
        draft.description = session
            .acceptance_criteria
            .lines()
            .map(str::to_string)
            .collect();
        Scenario::save_feature(dir, &draft.compose())?;
    }
    Ok(session)
}

/// Writes a recording's steps into scenario `id` of the feature at `feature`:
/// its steps are replaced, popup rules found while recording are added to the
/// feature once, and app ids seen are merged into the feature's bindings.
/// Recorded steps at the start that repeat the feature's `Background:` steps
/// (opening the app, signing in) are left out: the background runs them.
/// Returns the number of steps written.
pub fn apply_recording(feature: &Path, id: &str, session: &ManualSession) -> Result<usize> {
    let recorded = Scenario::from_session(session);
    FeatureFile::update(feature, |f| {
        let mut draft = f
            .doc
            .draft(id)
            .ok_or_else(|| InspectError::new("feature", format!("No scenario {id}")))?;
        let background: Vec<Step> = draft
            .background
            .iter()
            .filter(|row| PopupRule::parse(row).is_none())
            .map(|row| Step::parse(row))
            .collect();
        let repeated = recorded
            .steps
            .iter()
            .zip(&background)
            .take_while(|(step, bg)| step == bg)
            .count();
        draft.steps = recorded.steps[repeated..]
            .iter()
            .map(|s| s.sentence())
            .collect();
        for rule in &recorded.popups {
            let sentence = rule.sentence();
            if !draft.background.contains(&sentence) {
                draft.background.push(sentence);
            }
        }
        f.doc.apply_draft(id, &draft)?;
        for (name, binding) in &recorded.apps {
            let entry = f.apps.entry(name.clone()).or_default();
            entry.android = binding.android.clone().or(entry.android.take());
            entry.ios = binding.ios.clone().or(entry.ios.take());
            entry.web = binding.web.clone().or(entry.web.take());
        }
        Ok(draft.steps.len())
    })
}

/// Copies a session next to it as `<title> (copy)` with a new id. Replay results
/// stay with the original: the copy has not been run.
pub fn duplicate_session(dir: &Path) -> Result<PathBuf> {
    let original = load_session(dir)?;
    let parent = dir
        .parent()
        .ok_or_else(|| InspectError::new("session", "Session folder has no parent"))?;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let mut id = format!("session-{}-{}", now.as_micros(), std::process::id());
    let mut n = 1;
    while parent.join(&id).exists() {
        n += 1;
        id = format!("session-{}-{}-{n}", now.as_micros(), std::process::id());
    }
    let copy = parent.join(&id);
    let result = (|| {
        fs::create_dir(&copy).map_err(io)?;
        for entry in fs::read_dir(dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let skip =
                (name.starts_with("replay-") && name.ends_with(".json")) || name.ends_with(".tmp");
            if skip || !entry.file_type().map_err(io)?.is_file() {
                continue;
            }
            fs::copy(entry.path(), copy.join(&name)).map_err(io)?;
        }
        let mut session = original.clone();
        session.id = id.clone();
        save_session(&copy, &session)?;
        rename_session(
            &copy,
            &format!("{} (copy)", original.title),
            &original.acceptance_criteria,
        )
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&copy);
        return Err(e);
    }
    Ok(copy)
}

/// Moves a session folder into `trash` (normally `~/.Trash`), where Finder can
/// restore it; never deletes. Returns where it went.
pub fn trash_session(dir: &Path, trash: &Path) -> Result<PathBuf> {
    if !dir.join("session.json").is_file() {
        return Err(InspectError::new(
            "session",
            format!("{} is not a waru. session", dir.display()),
        ));
    }
    let name = dir
        .file_name()
        .ok_or_else(|| InspectError::new("session", "Session folder has no name"))?
        .to_string_lossy()
        .into_owned();
    let mut target = trash.join(&name);
    let mut n = 1;
    while target.exists() {
        n += 1;
        target = trash.join(format!("{name} {n}"));
    }
    fs::rename(dir, &target).map_err(|e| {
        InspectError::new(
            "session_io",
            format!("Cannot move {} to the Trash: {e}", dir.display()),
        )
    })?;
    Ok(target)
}
/// `~/.Trash`, the Trash of the home volume on macOS.
pub fn trash_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".Trash")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "waru-library-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn session(id: &str, evidence_only: bool) -> ManualSession {
        ManualSession {
            schema_version: 1,
            id: id.into(),
            title: "Login user".into(),
            acceptance_criteria: "Pengguna bisa masuk".into(),
            serial: "emulator-5554".into(),
            build: "1.0".into(),
            initial_conditions: String::new(),
            started_unix_ms: 1,
            duration_ms: 2,
            result: "passed".into(),
            video_status: "complete".into(),
            events: vec![],
            warnings: vec![],
            screen: None,
            evidence_only,
            scenario: None,
        }
    }
    const FEATURE: &str = "# language: id\nFitur: Login user\n  Pengguna bisa masuk\n\n  Skenario: Login user\n    Diasumsikan pengguna membuka aplikasi \"Sample App\"\n    Ketika pengguna tap teks \"Masuk\"\n    Maka teks \"Beranda\" terlihat\n";
    fn make(root: &Path, id: &str, evidence_only: bool) -> PathBuf {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        save_session(&dir, &session(id, evidence_only)).unwrap();
        if !evidence_only {
            Scenario::save_feature(&dir, FEATURE).unwrap();
        }
        fs::write(dir.join("evidence.mp4"), b"video").unwrap();
        dir
    }

    #[test]
    fn rename_updates_session_report_and_feature_but_keeps_steps() {
        let root = temp("rename");
        let dir = make(&root, "s1", false);
        let s = rename_session(&dir, "  Login   user QA ", "AC satu\nAC dua").unwrap();
        assert_eq!(s.title, "Login user QA");
        assert_eq!(
            load_session(&dir).unwrap().acceptance_criteria,
            "AC satu\nAC dua"
        );
        assert!(
            fs::read_to_string(dir.join("report.html"))
                .unwrap()
                .contains("Login user QA")
        );
        let feature = fs::read_to_string(dir.join("scenario.feature")).unwrap();
        let draft = FeatureDraft::parse(&feature);
        assert_eq!(draft.feature, "Login user QA");
        assert_eq!(draft.title, "Login user QA");
        assert_eq!(draft.description, ["AC satu", "AC dua"]);
        assert_eq!(draft.steps.len(), 3);
        assert_eq!(Scenario::load_dir(&dir).unwrap().title, "Login user QA");
        assert!(rename_session(&dir, "   ", "").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rename_evidence_only_writes_no_feature() {
        let root = temp("evidence");
        let dir = make(&root, "e1", true);
        rename_session(&dir, "Bug crash", "").unwrap();
        assert!(!dir.join("scenario.feature").exists());
        assert_eq!(load_session(&dir).unwrap().title, "Bug crash");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn duplicate_copies_evidence_without_replays() {
        let root = temp("duplicate");
        let dir = make(&root, "s1", false);
        fs::write(dir.join("replay-5.json"), r#"{"passed":true}"#).unwrap();
        let copy = duplicate_session(&dir).unwrap();
        assert_ne!(copy, dir);
        let s = load_session(&copy).unwrap();
        assert_eq!(s.title, "Login user (copy)");
        assert_eq!(s.id, copy.file_name().unwrap().to_string_lossy());
        assert!(copy.join("evidence.mp4").is_file());
        assert!(!copy.join("replay-5.json").exists());
        assert_eq!(Scenario::load_dir(&copy).unwrap().steps.len(), 3);
        // The original is untouched.
        assert_eq!(load_session(&dir).unwrap().title, "Login user");
        assert!(dir.join("replay-5.json").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recording_fills_a_draft_scenario_and_merges_bindings() {
        use crate::{
            Rect,
            feature::Platform,
            project::Project,
            session::{ElementCandidate, RecordedAction},
        };
        let root = temp("apply");
        let project = Project::create(&root, "QA").unwrap();
        let feature = project
            .create_feature("Login user", "", &[Platform::Android])
            .unwrap();
        let id = FeatureFile::update(&feature.path, |f| f.doc.add_scenario("Masuk")).unwrap();
        let other = FeatureFile::update(&feature.path, |f| f.doc.add_scenario("Lain")).unwrap();
        let candidate = |text: &str| ElementCandidate {
            text: Some(text.into()),
            description: None,
            resource_id: None,
            class_name: String::new(),
            bounds: Some(Rect {
                left: 0.,
                top: 0.,
                right: 100.,
                bottom: 100.,
            }),
            unique_text: true,
            unique_description: true,
            snapshot_generation: 1,
            age_ms: 0,
            package: Some("com.example.app".into()),
            password: false,
            label_line: None,
            tab_name: None,
        };
        let mut s = session("s1", false);
        s.screen = Some((720, 1280));
        s.push(
            0,
            RecordedAction::OpenApp {
                package: "com.example.app".into(),
                app: "Sample App".into(),
            },
            None,
            "sent",
            None,
        );
        s.push(
            1,
            RecordedAction::Tap { x: 10, y: 10 },
            Some(candidate("Masuk")),
            "sent",
            None,
        );
        s.push(
            2,
            RecordedAction::AssertVisible,
            Some(candidate("Beranda")),
            "sent",
            None,
        );

        assert_eq!(apply_recording(&feature.path, &id, &s).unwrap(), 3);
        let file = FeatureFile::load(&feature.path).unwrap();
        let steps = &file.doc.get(&id).unwrap().steps;
        // A new project writes English.
        assert_eq!(steps[1], "the user taps text \"Masuk\"");
        assert_eq!(steps[2], "text \"Beranda\" is visible");
        assert!(file.doc.get(&other).unwrap().is_draft());
        assert_eq!(
            file.apps["Sample App"].android.as_deref(),
            Some("com.example.app")
        );
        assert_eq!(file.runnable(&id).unwrap().steps.len(), 3);
        // A second recording replaces the steps.
        let mut again = session("s2", false);
        again.push(
            0,
            RecordedAction::AssertVisible,
            Some(candidate("Profil")),
            "sent",
            None,
        );
        assert_eq!(apply_recording(&feature.path, &id, &again).unwrap(), 1);
        assert!(apply_recording(&feature.path, "nope", &again).is_err());
        // Steps the feature's Background already runs are not recorded twice.
        FeatureFile::update(&feature.path, |f| {
            f.doc.background = vec!["the user opens the app \"Sample App\"".into()];
            Ok(())
        })
        .unwrap();
        assert_eq!(apply_recording(&feature.path, &id, &s).unwrap(), 2);
        let file = FeatureFile::load(&feature.path).unwrap();
        assert_eq!(
            file.doc.get(&id).unwrap().steps[0],
            "the user taps text \"Masuk\""
        );
        let runnable = file.runnable(&id).unwrap();
        assert_eq!((runnable.background, runnable.steps.len()), (1, 3));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn trash_moves_folder_and_avoids_name_clash() {
        let root = temp("trash");
        let trash = root.join(".Trash");
        fs::create_dir_all(trash.join("s1")).unwrap();
        let dir = make(&root.join("recordings"), "s1", false);
        let moved = trash_session(&dir, &trash).unwrap();
        assert_eq!(moved, trash.join("s1 2"));
        assert!(!dir.exists());
        assert!(moved.join("session.json").is_file());
        assert!(trash_session(&root.join("nothing"), &trash).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
