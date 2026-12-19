//! Tags are inherited (Feature → Rule → Scenario → Examples) and pick what
//! `waru run` runs.
use std::fs;
use waru_core::{
    feature::{Platform, RunFilter},
    project::Project,
    tags::TagExpr,
};

const SHOP: &str = "@shop @ios
Feature: Shop
  Background:
    Given the user opens the app \"Shop\"

  @id-aaaa1111 @smoke
  Scenario: Home
    Then text \"Home\" is visible

  @id-bbbb2222 @android
  Scenario: Android only
    Then text \"Home\" is visible

  @id-cccc3333
  Scenario: Draft

  @rule-pay
  Rule: Paying

    @id-dddd4444
    Scenario Outline: Pay with <card>
      When the user taps text \"<card>\"
      Then text \"Paid\" is visible

      @fast
      Examples: quick
        | card |
        | Visa |

      @wip
      Examples: slow
        | card   |
        | Amex   |
        | Diners |
";

fn project() -> Project {
    // Tests run in parallel threads of one process, and the clock may not tell
    // them apart: a counter keeps each test's folder its own.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "waru-tags-{}-{}-{:?}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
    ));
    let project = Project::create(&root, "QA").unwrap();
    fs::create_dir_all(project.features_dir()).unwrap();
    fs::write(project.features_dir().join("shop.feature"), SHOP).unwrap();
    fs::write(
        project.features_dir().join("shop.json"),
        r#"{"schema_version":1,"platforms":["android","ios"]}"#,
    )
    .unwrap();
    project
}

fn titles(project: &Project, platform: Platform, tags: Option<&str>) -> Vec<String> {
    project
        .plan_run(&RunFilter {
            tags: tags.map(|t| TagExpr::parse(t).unwrap()),
            ..RunFilter::on(platform)
        })
        .into_iter()
        .map(|r| r.title)
        .collect()
}

#[test]
fn tags_are_inherited_and_filter_runs() {
    let project = project();
    let summary = &project.features()[0];
    let home = &summary.scenarios[0];
    assert_eq!(home.all_tags, ["@shop", "@ios", "@smoke"]);
    let pay = &summary.scenarios[3];
    assert_eq!(pay.all_tags, ["@shop", "@ios", "@rule-pay"]);
    assert_eq!(pay.rows[0].tags, ["@shop", "@ios", "@rule-pay", "@fast"]);
    assert_eq!(pay.rows[2].tags, ["@shop", "@ios", "@rule-pay", "@wip"]);
    // A platform tag above Feature does not choose platforms, and says so.
    assert_eq!(summary.platforms, [Platform::Android, Platform::Ios]);
    assert!(
        summary.notes[0].contains("@ios above Feature"),
        "{:?}",
        summary.notes
    );

    // Drafts are left out; outlines run per row; platform tags limit.
    assert_eq!(
        titles(&project, Platform::Ios, None),
        [
            "Home",
            "Pay with Visa — quick #1",
            "Pay with Amex — slow #1",
            "Pay with Diners — slow #2"
        ]
    );
    assert_eq!(
        titles(&project, Platform::Android, Some("@smoke or @android")),
        ["Home", "Android only"]
    );
    assert_eq!(
        titles(&project, Platform::Ios, Some("@shop and not @wip")),
        ["Home", "Pay with Visa — quick #1"]
    );
    assert!(titles(&project, Platform::Web, None).is_empty());
    // The rule's tags reach its scenarios.
    let planned = project.plan_run(&RunFilter {
        feature: Some("shop".into()),
        tags: Some(TagExpr::parse("@rule-pay and @fast").unwrap()),
        ..RunFilter::on(Platform::Ios)
    });
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].id, "dddd4444");
    assert!(planned[0].row.is_some());
}

#[test]
fn one_scenario_or_one_row_can_be_picked() {
    let project = project();
    let pick = |scenario: &str, row: Option<&str>| -> Vec<String> {
        project
            .plan_run(&RunFilter {
                scenario: Some(scenario.into()),
                row: row.map(str::to_string),
                ..RunFilter::on(Platform::Ios)
            })
            .into_iter()
            .map(|r| r.title)
            .collect()
    };
    assert_eq!(pick("home", None), ["Home"]);
    assert_eq!(pick("@id-aaaa1111", None), ["Home"]);
    assert_eq!(pick("Pay with <card>", None).len(), 3);
    // A row by its number among all the outline's rows, its heading or key.
    assert_eq!(pick("dddd4444", Some("2")), ["Pay with Amex — slow #1"]);
    assert_eq!(
        pick("dddd4444", Some("SLOW #2")),
        ["Pay with Diners — slow #2"]
    );
    let key = project.features()[0].scenarios[3].rows[0].key.clone();
    assert_eq!(pick("dddd4444", Some(&key)), ["Pay with Visa — quick #1"]);
    assert!(pick("dddd4444", Some("9")).is_empty());
    // A plain scenario has no rows.
    assert!(pick("Home", Some("1")).is_empty());
    assert!(pick("Nope", None).is_empty());
}

#[test]
fn a_project_feature_is_checked_scenario_by_scenario() {
    use waru_core::scenario::Scenario;
    let problems = Scenario::check_project_feature(SHOP);
    // The draft is a warning, every scenario is checked, and none is
    // "only the first scenario runs" (that is for a recording).
    assert!(
        problems.iter().all(|p| p.key != "only_first_scenario"),
        "{problems:?}"
    );
    let draft = problems
        .iter()
        .find(|p| p.key == "no_steps")
        .expect("draft");
    assert!(draft.is_warning());
    assert_eq!(draft.line, 15);
    assert!(problems.iter().all(|p| p.is_warning()), "{problems:?}");
    let broken = SHOP.replace("Then text \"Paid\" is visible", "Then it is paid");
    let problems = Scenario::check_project_feature(&broken);
    let error = problems.iter().find(|p| !p.is_warning()).expect("error");
    assert_eq!(error.key, "sentence_not_recognised");
    assert_eq!(error.line, 23);
    // A recording's check still runs only the first scenario.
    assert!(
        Scenario::check_feature(SHOP)
            .iter()
            .any(|p| p.key == "only_first_scenario")
    );
}
