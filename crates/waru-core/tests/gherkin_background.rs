//! `Background:` holds popup rules and steps; its steps run before each
//! scenario's own steps.
use waru_core::{
    feature::FeatureDoc,
    scenario::{FeatureDraft, Lang, RowCheck, Scenario, Step},
};

const FEATURE: &str = "Feature: Shop
  Background:
    Given the user opens the app \"Shop\"
    And whenever text \"Rate us\" appears, the user presses the back button
    When the user taps text \"Sign in\"

  Scenario: Cart
    When the user taps text \"Cart\"
    Then text \"Your cart\" is visible

  Scenario: Planned
";

#[test]
fn background_steps_run_first_and_popup_rules_stay_rules() {
    let scenario = Scenario::parse_feature(FEATURE);
    assert_eq!(scenario.background, 2);
    assert_eq!(scenario.popups.len(), 1);
    assert!(matches!(scenario.steps[0], Step::OpenApp { .. }));
    assert_eq!(scenario.own_steps().len(), 2);
    assert!(matches!(scenario.own_steps()[0], Step::Tap { .. }));
    // Background steps count in the fingerprint: editing them outdates runs.
    let edited = FEATURE.replace("\"Sign in\"", "\"Log in\"");
    assert_ne!(
        Scenario::parse_feature(&edited).fingerprint(),
        scenario.fingerprint()
    );
    // A recording file written from it keeps the split.
    let again = Scenario::parse_feature(&scenario.gherkin());
    assert_eq!(again.steps, scenario.steps);
    assert_eq!(again.background, 2);
    assert_eq!(again.popups, scenario.popups);
}

#[test]
fn background_alone_does_not_make_a_scenario_runnable() {
    let dir = std::env::temp_dir().join(format!("waru-bg-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("features")).unwrap();
    let path = dir.join("features/shop.feature");
    std::fs::write(&path, FEATURE).unwrap();
    let file = waru_core::feature::FeatureFile::load(&path).unwrap();
    let ids: Vec<_> = file.doc.scenarios.iter().map(|s| s.id.clone()).collect();
    let cart = file.runnable(&ids[0]).unwrap();
    assert_eq!((cart.background, cart.steps.len()), (2, 4));
    assert!(
        file.runnable(&ids[1]).is_none(),
        "draft runs Background only"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn background_rows_are_checked_as_rules_or_steps() {
    let text = "Feature: F
  Background:
    Given the user opens the app \"Shop\"
    And whenever text \"Rate us\" appears, the user presses the back button
    And the user does something unknown
    Then text \"Home\" is visible

  Scenario: S
    When the user taps text \"Cart\"
";
    let problems: Vec<_> = Scenario::check_feature(text)
        .into_iter()
        .map(|p| (p.line, p.message))
        .collect();
    assert_eq!(
        problems,
        [
            (5, Lang::EN.msg("background_not_recognised").to_string()),
            (6, Lang::EN.msg("background_outcome").to_string()),
        ]
    );
    let checks = FeatureDraft::parse(text).check_background();
    let keywords: Vec<_> = checks.iter().map(RowCheck::keyword).collect();
    assert_eq!(keywords, ["Given", "And", "When", "Then"]);
    assert!(matches!(checks[1], RowCheck::Ok { .. }));
    assert!(matches!(checks[2], RowCheck::Problem { .. }));
}

#[test]
fn background_steps_are_written_with_their_keywords() {
    let doc = FeatureDoc::parse(FEATURE);
    assert_eq!(doc.background.len(), 3);
    let text = doc.compose();
    assert!(
        text.contains(
            "  Background:\n    Given the user opens the app \"Shop\"\n    And whenever text \"Rate us\" appears, the user presses the back button\n    When the user taps text \"Sign in\"\n"
        ),
        "{text}"
    );
    // Shown in Indonesian, the rows read back as the same background.
    let id_view = doc
        .draft(&doc.scenarios[0].id)
        .unwrap()
        .translated(Lang::ID)
        .compose();
    let mut edited = doc.clone();
    edited
        .apply_draft(&doc.scenarios[0].id, &FeatureDraft::parse(&id_view))
        .unwrap();
    assert_eq!(edited, doc, "{id_view}");
}
