//! What the runner and the editor's checks make of Gherkin the runner does not
//! use yet: such steps stop the run, and say why.
use waru_core::scenario::{FeatureDraft, Lang, RowCheck, Scenario, Step};

const OUTLINE: &str = "Feature: Login
  Scenario Outline: As <role>
    Given the user opens the app \"Sample App\"
    When the user enters \"<email>\" into text \"Email\"
    And the user enters \"<INPUT_1>\" into text \"Password\"
    Then text \"Hello\" is visible

    Examples:
      | role  | email |
      | admin | a@b.c |
";

/// A recording's `scenario.feature` runs as one scenario, so its example
/// values stop the run there; project features run outlines row by row
/// (tests/gherkin_outline.rs).
#[test]
fn example_values_stop_a_recording_run_but_secrets_do_not() {
    let scenario = Scenario::parse_feature(OUTLINE);
    assert!(matches!(scenario.steps[0], Step::OpenApp { .. }));
    assert_eq!(
        scenario.steps[1],
        Step::Unsupported {
            sentence: "the user enters \"<email>\" into text \"Email\"".into()
        }
    );
    assert!(matches!(scenario.steps[2], Step::EnterText { .. }));
    // As an outline the file is fine: every column is used, every row reads.
    let problems = Scenario::check_feature(OUTLINE);
    assert!(problems.is_empty(), "{problems:?}");
    let draft = FeatureDraft::parse(OUTLINE);
    let checks = draft.check_steps();
    assert!(
        checks.iter().all(|c| matches!(c, RowCheck::Ok { .. })),
        "{checks:?}"
    );
}

#[test]
fn steps_with_arguments_stop_the_run() {
    let text = "Feature: Notes
  Scenario: Long note
    Given the user opens the app \"Notes\"
    When the user types \"x\"
      \"\"\"
      two
      lines
      \"\"\"
    Then text \"x\" is visible
";
    let scenario = Scenario::parse_feature(text);
    assert_eq!(scenario.steps.len(), 3);
    assert!(matches!(scenario.steps[1], Step::Unsupported { .. }));
    let problems = Scenario::check_feature(text);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].line, 4);
    let draft = FeatureDraft::parse(text);
    assert!(draft.extra.argument(1).is_some());
    let RowCheck::Problem { message, .. } = &draft.check_steps()[1] else {
        panic!("argument row passes")
    };
    assert_eq!(*message, Lang::EN.msg("argument_not_run"));
}

#[test]
fn description_lines_that_read_as_steps_are_flagged() {
    let text = "Feature: F
  Scenario: S
    the user presses the back button
    Given the user presses the home button
";
    let problems = Scenario::check_feature(text);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].line, 3);
    assert_eq!(problems[0].message, Lang::EN.msg("not_a_step"));
    // It is the scenario's description, not a step.
    assert_eq!(Scenario::parse_feature(text).steps.len(), 1);
}

#[test]
fn edited_recording_files_keep_outlines_when_saved() {
    let dir = std::env::temp_dir().join(format!("waru-outline-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Scenario::save_feature(&dir, OUTLINE).unwrap();
    let saved = std::fs::read_to_string(dir.join("scenario.feature")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(saved.contains("  Scenario Outline: As <role>\n"), "{saved}");
    assert!(saved.contains("      | admin | a@b.c |\n"), "{saved}");
    assert_eq!(
        Scenario::parse_feature(&saved).steps,
        Scenario::parse_feature(OUTLINE).steps
    );
}
