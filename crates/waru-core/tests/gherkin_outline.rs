//! Scenario Outline: each Examples row runs as a scenario of its own, with its
//! own run history and status.
use std::{fs, path::PathBuf};
use waru_core::{
    feature::{FeatureFile, Platform, ScenarioStatus},
    project::Project,
    scenario::{FeatureDraft, RowCheck, Scenario, Step, rename_placeholder, substitute},
};

const LOGIN: &str = "Feature: Login
  Background:
    Given the user opens the app \"Sample App\"

  @id-cccc3333
  Scenario Outline: Log in as <role>
    When the user enters \"<email>\" into text \"Email\"
    And the user enters \"<INPUT_1>\" into text \"Password\"
    Then text \"<greeting>\" is visible

    Examples: staff
      | role  | email          | greeting    |
      | admin | admin@test.dev | Hello admin |
      | guest | guest@test.dev | Hello guest |

    Examples:
      | role | email        | greeting   |
      | ops  | ops@test.dev | Hello ops  |
";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "waru-outline-{name}-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}
fn project_with(name: &str, text: &str) -> (Project, FeatureFile) {
    let project = Project::create(&temp(name), "QA").unwrap();
    let path = project.features_dir().join("login.feature");
    fs::create_dir_all(project.features_dir()).unwrap();
    fs::write(&path, text).unwrap();
    let file = FeatureFile::load(&path).unwrap();
    (project, file)
}

#[test]
fn each_row_runs_with_its_values() {
    let (_, file) = project_with("rows", LOGIN);
    assert!(
        file.runnable("cccc3333").is_none(),
        "an outline runs by row"
    );
    let runs = file.runnables("cccc3333");
    assert_eq!(runs.len(), 3);
    let titles: Vec<_> = runs.iter().map(|(_, s)| s.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Log in as admin — staff #1",
            "Log in as guest — staff #2",
            "Log in as ops #1"
        ]
    );
    let (row, guest) = &runs[1];
    let row = row.as_ref().unwrap();
    assert_eq!(
        row.label(),
        "role=guest, email=guest@test.dev, greeting=Hello guest"
    );
    // Background first, then the row's steps; the secret stays a secret.
    assert_eq!(guest.background, 1);
    assert!(matches!(guest.steps[0], Step::OpenApp { .. }));
    assert_eq!(
        guest.steps[1].sentence(),
        "the user enters \"guest@test.dev\" into text \"Email\""
    );
    assert_eq!(
        guest.steps[2].sentence(),
        "the user enters \"<INPUT_1>\" into text \"Password\""
    );
    assert_eq!(guest.steps[3].sentence(), "text \"Hello guest\" is visible");
    assert!(
        guest
            .steps
            .iter()
            .all(|s| !matches!(s, Step::Unsupported { .. }))
    );
    // Rows differ, so their fingerprints do.
    assert_ne!(runs[0].1.fingerprint(), runs[1].1.fingerprint());
}

#[test]
fn values_are_put_in_once() {
    let values = [
        ("a".to_string(), "<b>".to_string()),
        ("b".to_string(), "x".to_string()),
    ];
    assert_eq!(
        substitute("<a> <b> <c> <INPUT_1> a<b", &values),
        "<b> x <c> <INPUT_1> a<b"
    );
}

#[test]
fn row_history_follows_the_row_not_its_place() {
    let (project, file) = project_with("history", LOGIN);
    let rows = file.doc.get("cccc3333").unwrap().extra.rows();
    let (admin, guest) = (&rows[0].key, &rows[1].key);
    assert_ne!(admin, guest);
    let report = |passed: bool| {
        format!(
            r#"{{"started_unix_ms":0,"passed":{passed},"steps":[{{"index":1,"outcome":"passed"}}]}}"#
        )
    };
    let a = Platform::Android;
    let path = project
        .record_run("cccc3333", Some(admin), a, 100, &report(true))
        .unwrap();
    assert!(path.ends_with(format!("runs/cccc3333/android/{admin}/100.json")));
    project
        .record_run("cccc3333", Some(guest), a, 200, &report(false))
        .unwrap();

    let summary = &project.features()[0].scenarios[0];
    assert!(summary.outline && summary.is_runnable());
    assert_eq!(summary.rows.len(), 3);
    assert_eq!(summary.rows[0].name, "staff #1");
    assert_eq!(summary.rows[2].name, "#1");
    let status = |i: usize| summary.rows[i].on(a).unwrap().status;
    assert_eq!(
        [status(0), status(1), status(2)],
        [
            ScenarioStatus::Passed,
            ScenarioStatus::Failed,
            ScenarioStatus::Ready
        ]
    );
    // The outline fails while one row does; its last run is the newest row's.
    let outline = summary.on(a).unwrap();
    assert_eq!(outline.status, ScenarioStatus::Failed);
    assert_eq!(outline.last_run.as_ref().unwrap().started_unix_ms, 200);

    // Swapping the two staff rows keeps each row's result.
    let swapped = LOGIN.replace(
        "      | admin | admin@test.dev | Hello admin |\n      | guest | guest@test.dev | Hello guest |",
        "      | guest | guest@test.dev | Hello guest |\n      | admin | admin@test.dev | Hello admin |",
    );
    fs::write(&file.path, swapped).unwrap();
    let summary = &project.features()[0].scenarios[0];
    assert_eq!(summary.rows[0].key, *guest);
    assert_eq!(
        summary.rows[0].on(a).unwrap().status,
        ScenarioStatus::Failed
    );
    assert_eq!(
        summary.rows[1].on(a).unwrap().status,
        ScenarioStatus::Passed
    );
}

#[test]
fn outline_problems_point_at_the_line() {
    let text = "Feature: Login
  Scenario Outline: Log in
    Given the user opens the app \"Sample App\"
    When the user enters \"<email>\" into text \"<field>\"
    And the user <action>

    Examples:
      | email | action          | unused | INPUT_1 |
      | a@b.c | taps text \"Go\"  | x      | y       |
      | b@c.d | does a backflip | x      | y       |
";
    let problems: Vec<_> = Scenario::check_feature(text)
        .into_iter()
        .map(|p| (p.line, p.message))
        .collect();
    let lines: Vec<_> = problems.iter().map(|p| p.0).collect();
    // <field> has no column; two header problems; the second row's action is no step.
    assert_eq!(lines, [4, 8, 8, 10], "{problems:?}");
    assert!(problems[0].1.contains("No Examples column"));
    assert!(problems[1].1.contains("No step uses"));
    assert!(problems[2].1.contains("<INPUT_n>"));
    assert!(problems[3].1.contains("this row"));

    let checks = FeatureDraft::parse(text).check_steps();
    assert!(matches!(checks[0], RowCheck::Ok { .. }));
    let message = |i: usize| match &checks[i] {
        RowCheck::Problem { message, .. } => *message,
        RowCheck::Ok { .. } => "",
    };
    assert!(message(1).contains("No Examples column"));
    assert!(message(2).contains("this row"));

    let bare = "Feature: Login
  Scenario Outline: Log in
    When the user enters \"<email>\" into text \"Email\"
";
    let problems = Scenario::check_feature(bare);
    assert_eq!(problems[0].line, 2);
    assert!(problems[0].message.contains("add one"));
}

#[test]
fn a_scenario_becomes_an_outline_and_columns_rename() {
    let mut draft = FeatureDraft::parse(
        "Feature: Login\n  Scenario: Log in\n    When the user enters \"a@b.c\" into text \"Email\"\n",
    );
    draft.extra.make_outline();
    draft.steps[0] = "the user enters \"<value>\" into text \"Email\"".into();
    draft.extra.examples[0].table[1].cells[0] = "a@b.c".into();
    let text = draft.compose();
    assert!(text.contains("Scenario Outline: Log in"), "{text}");
    assert!(text.contains("| value |"), "{text}");
    assert!(
        Scenario::check_feature(&text).is_empty(),
        "{:?}",
        Scenario::check_feature(&text)
    );
    // A second call keeps the table it has.
    draft.extra.make_outline();
    assert_eq!(draft.extra.examples.len(), 1);

    assert_eq!(
        rename_placeholder("<value> and <values> <value>", "value", "email"),
        "<email> and <values> <email>"
    );
}
