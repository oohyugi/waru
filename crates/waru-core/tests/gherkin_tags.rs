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
    let root = std::env::temp_dir().join(format!(
        "waru-tags-{}-{:?}",
        std::process::id(),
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
            platform,
            feature: None,
            tags: tags.map(|t| TagExpr::parse(t).unwrap()),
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
        platform: Platform::Ios,
        feature: Some("shop".into()),
        tags: Some(TagExpr::parse("@rule-pay and @fast").unwrap()),
    });
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].id, "dddd4444");
    assert!(planned[0].row.is_some());
}
