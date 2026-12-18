//! Golden corpus: every file in `tests/gherkin/` must survive being read and
//! written by each layer: the Gherkin tree, the feature model (what the
//! Features panel saves) and the scenario editor's draft.
use std::{fs, path::PathBuf};
use waru_core::{
    feature::FeatureDoc,
    gherkin::{self, Background, Document, Scenario, StepKeyword},
    scenario::{FeatureDraft, Lang, translate_popup, translate_step},
};

fn corpus() -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/gherkin");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "feature"))
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read_to_string(&p).unwrap())
        })
        .collect();
    files.sort();
    assert!(files.len() >= 6, "corpus missing from {}", dir.display());
    files
}

#[test]
fn tree_round_trips_in_every_language() {
    for (name, text) in corpus() {
        let parsed = gherkin::parse(&text).document;
        for lang in Lang::all() {
            // `# language:` names the language written.
            let mut first = parsed.clone();
            first.language = first.language.map(|_| lang);
            let composed = first.compose(lang);
            let second = gherkin::parse(&composed).document;
            assert_eq!(first, second, "{name} in {}:\n{composed}", lang.code());
            assert_eq!(
                second.compose(lang),
                composed,
                "{name}: writing is not stable"
            );
        }
    }
}

#[test]
fn feature_model_round_trips() {
    for (name, text) in corpus() {
        let doc = FeatureDoc::parse(&text);
        let composed = doc.compose();
        let again = FeatureDoc::parse(&composed);
        assert_eq!(doc, again, "{name}:\n{composed}");
        assert_eq!(again.compose(), composed, "{name}: writing is not stable");
    }
}

/// The tree without what waru. rewrites on save: comments, step keywords
/// (they follow from each sentence), the language of sentences and blank
/// lines in the feature description.
fn shape(mut doc: Document) -> Document {
    fn steps(list: &mut [gherkin::StepNode]) {
        for s in list {
            s.comments.clear();
            s.keyword = StepKeyword::Given;
            s.text = translate_popup(&translate_step(&s.text, Lang::EN), Lang::EN);
            if let Some(gherkin::StepArgument::DataTable(rows)) = &mut s.argument {
                rows.iter_mut().for_each(|r| r.comments.clear());
            }
        }
    }
    fn background(b: &mut Option<Background>) {
        if let Some(bg) = b {
            bg.comments.clear();
            steps(&mut bg.steps);
            if bg.steps.is_empty() && bg.name.is_empty() && bg.description.is_empty() {
                *b = None;
            }
        }
    }
    fn scenarios(list: &mut [Scenario]) {
        for s in list {
            s.comments.clear();
            s.trailing.clear();
            steps(&mut s.steps);
            for e in &mut s.examples {
                e.comments.clear();
                e.table.iter_mut().for_each(|r| r.comments.clear());
            }
        }
    }
    doc.language = None;
    doc.comments.clear();
    if let Some(f) = &mut doc.feature {
        f.comments.clear();
        f.description.retain(|l| !l.is_empty());
        background(&mut f.background);
        scenarios(&mut f.scenarios);
        for r in &mut f.rules {
            r.comments.clear();
            background(&mut r.background);
            scenarios(&mut r.scenarios);
        }
    }
    doc
}

#[test]
fn saving_the_feature_model_loses_nothing() {
    for (name, text) in corpus() {
        let saved = FeatureDoc::parse(&text).compose();
        let mut before = shape(gherkin::parse(&text).document);
        let after = shape(gherkin::parse(&saved).document);
        // Scenarios without an id tag get one when saved.
        if let Some(f) = &mut before.feature {
            let ids = after.feature.as_ref().unwrap().all_scenarios();
            let fill = |s: &mut Scenario, saved: &Scenario| {
                if !s.tags.iter().any(|t| t.starts_with("@id-")) {
                    s.tags.insert(0, saved.tags[0].clone());
                }
            };
            let mut ids = ids.map(|(_, s)| s);
            for s in f.scenarios.iter_mut() {
                fill(s, ids.next().unwrap());
            }
            for r in &mut f.rules {
                for s in r.scenarios.iter_mut() {
                    fill(s, ids.next().unwrap());
                }
            }
        }
        assert_eq!(before, after, "{name} saved as:\n{saved}");
    }
}

#[test]
fn editing_a_scenario_without_changes_keeps_the_feature() {
    for (name, text) in corpus() {
        let doc = FeatureDoc::parse(&text);
        for scenario in &doc.scenarios {
            let shown = doc.draft(&scenario.id).unwrap().compose();
            let mut edited = doc.clone();
            edited
                .apply_draft(&scenario.id, &FeatureDraft::parse(&shown))
                .unwrap();
            assert_eq!(edited, doc, "{name}, scenario {}:\n{shown}", scenario.title);
            // The editor view in another language reads back the same way.
            let id_view = FeatureDraft::parse(&shown).translated(Lang::ID).compose();
            let mut edited = doc.clone();
            edited
                .apply_draft(&scenario.id, &FeatureDraft::parse(&id_view))
                .unwrap();
            assert_eq!(edited, doc, "{name}, Indonesian view:\n{id_view}");
        }
    }
}
