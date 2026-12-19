//! The Features tree in the left sidebar: features of the open project, their
//! scenarios with a status per platform, and the forms to create and change them.
use super::*;
use gpui_component::input::Input as TextField;
use std::path::Path;
use waru_core::{
    feature::{FeatureFile, FeatureSummary, Platform, ScenarioStatus, ScenarioSummary},
    library,
    tags::TagExpr,
};

/// The form, menu or confirmation open in the tree (one at a time).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum TreeAction {
    NewFeature,
    FeatureMenu(PathBuf),
    EditFeature(PathBuf),
    TrashFeature(PathBuf),
    NewScenario(PathBuf),
    ScenarioMenu(PathBuf, String),
    EditScenario(PathBuf, String),
    DeleteScenario(PathBuf, String),
}
impl TreeAction {
    fn is_form(&self) -> bool {
        matches!(
            self,
            Self::NewFeature | Self::EditFeature(_) | Self::NewScenario(_) | Self::EditScenario(..)
        )
    }
}

pub(super) fn status_mark(status: ScenarioStatus) -> (&'static str, u32) {
    match status {
        ScenarioStatus::Draft => ("◌", MUTED),
        ScenarioStatus::Ready => ("·", MUTED),
        ScenarioStatus::Passed => ("✓", PASS),
        ScenarioStatus::Failed => ("✗", RECORD),
    }
}
/// A search that is a tag expression (it starts with `@`, `(` or `not `),
/// parsed; `None` for a title search.
pub(super) fn tag_query(query: &str) -> Option<Result<TagExpr, String>> {
    let q = query.trim();
    let lower = q.to_ascii_lowercase();
    (q.starts_with('@') || q.starts_with('(') || lower.starts_with("not "))
        .then(|| TagExpr::parse(q).map_err(|e| e.message))
}
/// Whether scenario `s` (or, for an outline, one of its rows) has tags that
/// `filter` matches.
pub(super) fn tags_match(filter: &TagExpr, s: &ScenarioSummary) -> bool {
    if s.outline && !s.rows.is_empty() {
        s.rows.iter().any(|r| filter.matches(&r.tags))
    } else {
        filter.matches(&s.all_tags)
    }
}
fn title_matches(title: &str, query: &str) -> bool {
    let title = title.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| title.contains(word))
}

impl Inspector {
    /// Tree changes wait for recordings and runs, and for unsaved editor
    /// changes (the editor holds the selected feature's shared parts too).
    fn tree_blocked(&mut self, cx: &mut Context<Self>) -> bool {
        let reason = if self.session_busy() || self.session_job {
            "Finish the recording or run first."
        } else if self.scenario_dirty(cx) {
            self.panel_tab = 2;
            "Save or revert the scenario changes first."
        } else {
            return false;
        };
        self.status = reason.into();
        cx.notify();
        true
    }
    /// After a change to a feature file: reload the editor at the next frame,
    /// or close it when its scenario is gone.
    fn after_tree_change(&mut self) {
        let gone = self.selected_scenario.as_ref().is_some_and(|(path, id)| {
            waru_core::feature::FeatureFile::load(path)
                .map(|f| f.doc.get(id).is_none())
                .unwrap_or(true)
        });
        if gone {
            self.selected_scenario = None;
            self.last_session = None;
            self.last_output = None;
            self.replay = None;
        }
        self.scenario_reload = true;
        self.refresh_sessions();
    }
    /// Picks scenario `id` of `path` for the editor at the next frame.
    pub(super) fn pick_later(&mut self, path: &Path, id: String) {
        self.selected_scenario = Some((path.to_path_buf(), id.clone()));
        self.selected_row = None;
        self.rerecord_armed = None;
        self.last_session = None;
        self.last_output = None;
        self.replay = None;
        self.panel_tab = 2;
        // Its newest recording, for Play video and the report.
        if let Some(recording) = self
            .sessions
            .iter()
            .find(|r| r.scenario_id.as_deref() == Some(id.as_str()))
            && let Ok(session) = library::load_session(&recording.dir)
        {
            self.last_session = Some(session);
            self.last_output = Some(recording.dir.clone());
        }
    }
    fn set_form(&mut self, title: &str, ac: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.form_tags
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.rename_title
            .update(cx, |s, cx| s.set_value(title.to_string(), window, cx));
        self.rename_ac
            .update(cx, |s, cx| s.set_value(ac.to_string(), window, cx));
        self.rename_title.update(cx, |s, cx| s.focus(window, cx));
    }
    /// Opens `action` (closing any other menu or form), filling its form.
    pub(super) fn open_tree_action(
        &mut self,
        action: TreeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tree_blocked(cx) {
            return;
        }
        if self.tree_action.as_ref() == Some(&action) && !action.is_form() {
            self.tree_action = None;
            cx.notify();
            return;
        }
        self.session_action = None;
        let loaded = match &action {
            TreeAction::NewFeature => {
                self.form_platforms = vec![self.platform()];
                self.set_form("", "", window, cx);
                Ok(())
            }
            TreeAction::EditFeature(path) => FeatureFile::load(path).map(|f| {
                self.form_platforms = f.platforms.clone();
                self.set_form(&f.doc.feature, &f.doc.description.join("\n"), window, cx);
            }),
            TreeAction::NewScenario(path) => {
                self.feature_open.insert(path.clone());
                self.set_form("", "", window, cx);
                Ok(())
            }
            TreeAction::EditScenario(path, id) => FeatureFile::load(path).map(|f| {
                if let Some(s) = f.doc.get(id) {
                    self.form_all_platforms = s.platforms.is_empty();
                    self.form_platforms = f.targets(id);
                    self.set_form(&s.title, "", window, cx);
                    let tags = s.tags.join(" ");
                    self.form_tags
                        .update(cx, |t, cx| t.set_value(tags, window, cx));
                }
            }),
            _ => Ok(()),
        };
        match loaded {
            Ok(()) => self.tree_action = Some(action),
            Err(e) => self.status = e.to_string(),
        }
        cx.notify();
    }
    /// Saves the open tree form (Enter in its title field, or its Save button).
    pub(super) fn submit_tree_form(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.tree_action.clone().filter(TreeAction::is_form) else {
            return;
        };
        if self.tree_blocked(cx) {
            return;
        }
        let Some(project) = self.active_project().cloned() else {
            return;
        };
        let title = self.rename_title.read(cx).value().to_string();
        let ac = self.rename_ac.read(cx).value().to_string();
        let platforms = self.form_platforms.clone();
        let tags = waru_core::feature::parse_tags(&self.form_tags.read(cx).value());
        let result = match &action {
            TreeAction::NewFeature => project.create_feature(&title, &ac, &platforms).map(|f| {
                self.feature_open.insert(f.path.clone());
                format!("Feature “{}” created. Add its scenarios.", f.doc.feature)
            }),
            TreeAction::EditFeature(path) => {
                FeatureFile::update(path, |f| f.edit(&title, &ac, &platforms))
                    .map(|()| "Feature saved.".to_string())
            }
            TreeAction::NewScenario(path) => FeatureFile::update(path, |f| {
                let id = f.doc.add_scenario(&title)?;
                f.doc.set_scenario_tags(&id, &tags)?;
                Ok(id)
            })
            .map(|id| {
                self.pick_later(path, id);
                "Draft scenario added. Record or write its steps.".to_string()
            }),
            TreeAction::EditScenario(path, id) => {
                let only = if self.form_all_platforms {
                    vec![]
                } else {
                    platforms
                };
                if !self.form_all_platforms && only.is_empty() {
                    Err(core::InspectError::new(
                        "feature",
                        "Choose a platform, or All platforms",
                    ))
                } else {
                    FeatureFile::update(path, |f| {
                        f.doc.rename_scenario(id, &title)?;
                        f.doc.set_scenario_platforms(id, &only)?;
                        f.doc.set_scenario_tags(id, &tags)
                    })
                    .map(|()| "Scenario saved.".to_string())
                }
            }
            _ => return,
        };
        match result {
            Ok(message) => {
                self.status = message;
                self.tree_action = None;
                self.after_tree_change();
            }
            Err(e) => self.status = format!("Not saved: {e}"),
        }
        cx.notify();
    }
    fn duplicate_feature(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(project) = self.active_project().cloned() else {
            return;
        };
        self.tree_action = None;
        match project.duplicate_feature(path) {
            Ok(copy) => {
                self.feature_open.insert(copy.path.clone());
                self.status = format!("Duplicated as “{}”.", copy.doc.feature);
            }
            Err(e) => self.status = e.to_string(),
        }
        self.after_tree_change();
        cx.notify();
    }
    fn trash_feature(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(project) = self.active_project().cloned() else {
            return;
        };
        self.tree_action = None;
        match project.trash_feature(path, &library::trash_dir()) {
            Ok(moved) => {
                if self
                    .selected_scenario
                    .as_ref()
                    .is_some_and(|(p, _)| p == path)
                {
                    self.selected_scenario = None;
                }
                self.feature_open.remove(path);
                self.status = format!(
                    "Moved to the Trash as “{}”.",
                    moved
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                );
            }
            Err(e) => self.status = e.to_string(),
        }
        self.after_tree_change();
        cx.notify();
    }
    fn duplicate_scenario(&mut self, path: &Path, id: &str, cx: &mut Context<Self>) {
        self.tree_action = None;
        match FeatureFile::update(path, |f| f.doc.duplicate_scenario(id)) {
            Ok(copy) => {
                self.pick_later(path, copy);
                self.status = "Scenario duplicated.".into();
            }
            Err(e) => self.status = e.to_string(),
        }
        self.after_tree_change();
        cx.notify();
    }
    fn delete_scenario(&mut self, path: &Path, id: &str, cx: &mut Context<Self>) {
        self.tree_action = None;
        match FeatureFile::update(path, |f| f.doc.remove_scenario(id)) {
            Ok(removed) => {
                if self
                    .selected_scenario
                    .as_ref()
                    .is_some_and(|(p, s)| p == path && s == id)
                {
                    self.selected_scenario = None;
                }
                self.status = format!("Deleted scenario “{}”.", removed.title);
            }
            Err(e) => self.status = e.to_string(),
        }
        self.after_tree_change();
        cx.notify();
    }
    /// An outline's example rows below it, each with its status; a click picks
    /// the row, so Run runs only it. With a tag filter, only rows it matches.
    #[allow(clippy::too_many_arguments)]
    fn example_rows(
        &self,
        f: &FeatureSummary,
        fi: usize,
        si: usize,
        s: &ScenarioSummary,
        scenario_selected: bool,
        filter: Option<&TagExpr>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        s.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| filter.is_none_or(|f| f.matches(&row.tags)))
            .map(|(ri, row)| {
                let selected =
                    scenario_selected && self.selected_row.as_deref() == Some(row.key.as_str());
                let running = selected && self.replay_running();
                let marks = row.platforms.iter().map(|p| {
                    let (mark, color) = if running && p.platform == self.platform() {
                        ("▶", ACCENT)
                    } else if p.changed {
                        ("↻", WARN)
                    } else {
                        status_mark(p.status)
                    };
                    div()
                        .flex()
                        .text_xs()
                        .child(text(p.platform.short()).text_color(rgb(MUTED)))
                        .child(text(mark).text_color(rgb(color)))
                });
                let (path, summary, key) = (f.path.clone(), s.clone(), row.key.clone());
                div()
                    .id(SharedString::from(format!("example-{fi}-{si}-{ri}")))
                    .ml(px(28.))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .flex()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(rgb(SELECTED)))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                text(row.name.clone())
                                    .w_full()
                                    .text_xs()
                                    .truncate()
                                    .text_color(rgb(if selected { ACCENT } else { TEXT })),
                            )
                            .child(
                                text(row.label.clone())
                                    .w_full()
                                    .text_xs()
                                    .truncate()
                                    .text_color(rgb(MUTED)),
                            ),
                    )
                    .child(div().flex().gap_1p5().children(marks))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.select_row(&path, &summary, &key, window, cx)
                    }))
                    .into_any_element()
            })
            .collect()
    }
    /// Picks example row `key` of outline `s`; picking it again goes back to
    /// every row.
    pub(super) fn select_row(
        &mut self,
        path: &Path,
        s: &ScenarioSummary,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.replay_running() {
            return;
        }
        let same = self.selected_scenario.as_ref() == Some(&(path.to_path_buf(), s.id.clone()));
        if !same {
            self.select_scenario(path, s, window, cx);
            if self.selected_scenario.as_ref() != Some(&(path.to_path_buf(), s.id.clone())) {
                return;
            }
        }
        let Some(row) = s.rows.iter().find(|r| r.key == key) else {
            return;
        };
        if same && self.selected_row.as_deref() == Some(key) {
            self.selected_row = None;
            self.status = format!("“{}” · Run runs all {} examples.", s.title, s.rows.len());
        } else {
            self.selected_row = Some(key.to_string());
            self.status = format!("“{}” · {} · {}", s.title, row.name, row.label);
        }
        self.replay = None;
        self.panel_tab = 2;
        cx.notify();
    }
    fn select_scenario(
        &mut self,
        path: &Path,
        s: &ScenarioSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pick = (path.to_path_buf(), s.id.clone());
        if self.selected_scenario.as_ref() == Some(&pick) {
            self.panel_tab = 2;
            cx.notify();
            return;
        }
        if let Some(reason) = self.leave_blocked(cx) {
            self.status = reason.into();
            cx.notify();
            return;
        }
        self.pick_later(path, s.id.clone());
        self.load_scenario_file(window, cx);
        self.status = if s.is_draft() {
            format!("“{}” is a draft: no steps yet.", s.title)
        } else {
            format!("“{}” · {} steps.", s.title, s.steps)
        };
        cx.notify();
    }

    /// Platform chips; with `all`, a first chip that follows the feature.
    fn platform_chips(&self, all: bool, cx: &mut Context<Self>) -> Div {
        let chip = |id: SharedString, label: &'static str, on: bool| {
            div()
                .id(id)
                .px_2()
                .py_0p5()
                .rounded_sm()
                .border_1()
                .text_xs()
                .cursor_pointer()
                .border_color(rgb(BORDER))
                .text_color(rgb(MUTED))
                .when(on, theme::on)
                .child(label)
        };
        let mut row = div().flex().flex_wrap().gap_1();
        let following = all && self.form_all_platforms;
        if all {
            row = row.child(
                chip("platform-all".into(), "All", following).on_click(cx.listener(
                    |v, _, _, cx| {
                        v.form_all_platforms = !v.form_all_platforms;
                        cx.notify();
                    },
                )),
            );
        }
        for platform in Platform::ALL {
            let on = !following && self.form_platforms.contains(&platform);
            row = row.child(
                chip(
                    format!("platform-{}", platform.key()).into(),
                    platform.label(),
                    on,
                )
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.form_all_platforms = false;
                    if let Some(i) = v.form_platforms.iter().position(|p| *p == platform) {
                        v.form_platforms.remove(i);
                    } else {
                        v.form_platforms.push(platform);
                    }
                    cx.notify();
                })),
            );
        }
        row
    }
    fn form_panel(&self, kind: &TreeAction, cx: &mut Context<Self>) -> Div {
        let label = |s: &'static str| text(s).text_xs().text_color(rgb(MUTED));
        let with_tags = matches!(
            kind,
            TreeAction::NewScenario(_) | TreeAction::EditScenario(..)
        );
        let (title_label, with_ac, chips) = match kind {
            TreeAction::NewFeature | TreeAction::EditFeature(_) => {
                ("Feature title", true, Some(false))
            }
            TreeAction::NewScenario(_) => ("Scenario title", false, None),
            _ => ("Scenario title", false, Some(true)),
        };
        let save = if matches!(kind, TreeAction::NewFeature) {
            "Create feature"
        } else if matches!(kind, TreeAction::NewScenario(_)) {
            "Add scenario"
        } else {
            "Save"
        };
        panel_box()
            .gap_2()
            .child(label(title_label))
            .child(TextField::new(&self.rename_title))
            .when(with_ac, |d| {
                d.child(label("Acceptance criteria (one per line)"))
                    .child(TextField::new(&self.rename_ac))
            })
            .when(with_tags, |d| {
                d.child(label("Tags (optional)"))
                    .child(TextField::new(&self.form_tags))
            })
            .when_some(chips, |d, all| {
                d.child(label(if all { "Runs on" } else { "Platforms" }))
                    .child(self.platform_chips(all, cx))
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button("tree-save", save, true)
                            .map(theme::on)
                            .on_click(cx.listener(|v, _, _, cx| v.submit_tree_form(cx))),
                    )
                    .child(button("tree-cancel", "Cancel", true).on_click(cx.listener(
                        |v, _, _, cx| {
                            v.tree_action = None;
                            cx.notify();
                        },
                    ))),
            )
    }
    fn confirm_panel(
        &self,
        message: String,
        confirm: &'static str,
        cx: &mut Context<Self>,
        on_confirm: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Div {
        panel_box().gap_2().child(text(message).text_xs()).child(
            div()
                .flex()
                .gap_2()
                .child(
                    button("tree-confirm", confirm, true)
                        .border_color(rgb(RECORD))
                        .text_color(rgb(RECORD))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if !v.tree_blocked(cx) {
                                on_confirm(v, cx)
                            }
                        })),
                )
                .child(button("tree-cancel", "Cancel", true).on_click(cx.listener(
                    |v, _, _, cx| {
                        v.tree_action = None;
                        cx.notify();
                    },
                ))),
        )
    }
    fn feature_panel(&self, f: &FeatureSummary, cx: &mut Context<Self>) -> Option<Div> {
        let action = self.tree_action.as_ref()?;
        let path = f.path.clone();
        Some(match action {
            TreeAction::FeatureMenu(p) if *p == f.path => {
                let (edit, add, dup, trash) = (path.clone(), path.clone(), path.clone(), path);
                let run = f.path.clone();
                let runnable = f
                    .scenarios
                    .iter()
                    .filter(|s| !s.is_draft() && s.on(self.platform()).is_some())
                    .count();
                panel_box()
                    .child(
                        menu_item("feature-run", format!("▶ Run all on {} ({runnable})", self.platform().label()))
                            .when(runnable == 0, |d| d.text_color(rgb(MUTED)))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.tree_action = None;
                                v.run_feature(&run, cx)
                            })),
                    )
                    .child(menu_item("feature-edit", "Edit feature…").on_click(cx.listener(
                        move |v, _, window, cx| {
                            v.open_tree_action(TreeAction::EditFeature(edit.clone()), window, cx)
                        },
                    )))
                    .child(menu_item("feature-add", "+ New scenario").on_click(cx.listener(
                        move |v, _, window, cx| {
                            v.open_tree_action(TreeAction::NewScenario(add.clone()), window, cx)
                        },
                    )))
                    .children(waru_core::scenario::Lang::all().map(|lang| {
                        let path = f.path.clone();
                        menu_item(
                            SharedString::from(format!("feature-copy-{}", lang.code())),
                            format!("Copy as {}", lang.name()),
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.tree_action = None;
                            v.copy_feature(&path, lang, cx)
                        }))
                    }))
                    .child(menu_item("feature-dup", "Duplicate").on_click(cx.listener(
                        move |v, _, _, cx| {
                            if !v.tree_blocked(cx) {
                                v.duplicate_feature(&dup, cx)
                            }
                        },
                    )))
                    .child(
                        menu_item("feature-trash", "Move to Trash…")
                            .text_color(rgb(RECORD))
                            .on_click(cx.listener(move |v, _, window, cx| {
                                v.open_tree_action(
                                    TreeAction::TrashFeature(trash.clone()),
                                    window,
                                    cx,
                                )
                            })),
                    )
            }
            TreeAction::EditFeature(p) if *p == f.path => self.form_panel(action, cx),
            TreeAction::TrashFeature(p) if *p == f.path => self.confirm_panel(
                format!(
                    "Move “{}” to the Trash? Its {} scenarios and their run history go with it; Finder can put it back.",
                    f.title,
                    f.scenarios.len()
                ),
                "Move to Trash",
                cx,
                move |v, cx| v.trash_feature(&path, cx),
            ),
            _ => return None,
        })
    }
    fn scenario_panel_for(
        &self,
        f: &FeatureSummary,
        s: &ScenarioSummary,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let action = self.tree_action.as_ref()?;
        let path = f.path.clone();
        let id = s.id.clone();
        let mine = |p: &PathBuf, i: &String| *p == f.path && *i == s.id;
        Some(match action {
            TreeAction::ScenarioMenu(p, i) if mine(p, i) => {
                let (edit, dup, del) = (
                    (path.clone(), id.clone()),
                    (path.clone(), id.clone()),
                    (path, id),
                );
                panel_box()
                    .child(menu_item("scenario-edit", "Edit…").on_click(cx.listener(
                        move |v, _, window, cx| {
                            v.open_tree_action(
                                TreeAction::EditScenario(edit.0.clone(), edit.1.clone()),
                                window,
                                cx,
                            )
                        },
                    )))
                    .child(menu_item("scenario-dup", "Duplicate").on_click(cx.listener(
                        move |v, _, _, cx| {
                            if !v.tree_blocked(cx) {
                                v.duplicate_scenario(&dup.0, &dup.1, cx)
                            }
                        },
                    )))
                    .child(
                        menu_item("scenario-delete", "Delete…")
                            .text_color(rgb(RECORD))
                            .on_click(cx.listener(move |v, _, window, cx| {
                                v.open_tree_action(
                                    TreeAction::DeleteScenario(del.0.clone(), del.1.clone()),
                                    window,
                                    cx,
                                )
                            })),
                    )
            }
            TreeAction::EditScenario(p, i) if mine(p, i) => self.form_panel(action, cx),
            TreeAction::DeleteScenario(p, i) if mine(p, i) => self.confirm_panel(
                format!(
                    "Delete “{}”? Its steps are removed from the feature file. This cannot be undone.",
                    s.title
                ),
                "Delete",
                cx,
                move |v, cx| v.delete_scenario(&path, &id, cx),
            ),
            _ => return None,
        })
    }

    /// Features (by title) with their scenarios. With a search, a feature shows
    /// when its title or any scenario title matches, and opens.
    pub(super) fn features_tree(&self, query: &str, cx: &mut Context<Self>) -> Div {
        let searching = !query.trim().is_empty();
        let tags = tag_query(query);
        let tag_filter = tags.as_ref().and_then(|t| t.as_ref().ok());
        let busy = self.session_busy();
        let mut tree = div().flex().flex_col().gap_0p5();
        if self.active_project().is_none() {
            return tree.child(
                text("Open a project to plan features.")
                    .p_2()
                    .text_xs()
                    .text_color(rgb(MUTED)),
            );
        }
        tree = match &self.tree_action {
            Some(action @ TreeAction::NewFeature) => tree.child(self.form_panel(action, cx)),
            _ => tree.child(
                div()
                    .id("new-feature")
                    .mb_1()
                    .px_2()
                    .py_1p5()
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .text_sm()
                    .text_color(rgb(ACCENT))
                    .when(!busy, |d| d.cursor_pointer().hover(|s| s.bg(rgb(HOVER))))
                    .when(busy, |d| d.opacity(0.4))
                    .child("+ New feature")
                    .on_click(cx.listener(|v, _, window, cx| {
                        v.open_tree_action(TreeAction::NewFeature, window, cx)
                    })),
            ),
        };
        match &tags {
            Some(Err(message)) => {
                tree = tree.child(
                    text(format!("Tag filter: {message}"))
                        .px_2()
                        .pb_1()
                        .text_xs()
                        .text_color(rgb(RECORD)),
                )
            }
            Some(Ok(filter)) => {
                let n = self
                    .features
                    .iter()
                    .flat_map(|f| &f.scenarios)
                    .filter(|s| tags_match(filter, s))
                    .count();
                tree = tree.child(
                    text(format!(
                        "Tag filter: {n} scenario{} match · Run all runs only these",
                        if n == 1 { "" } else { "s" }
                    ))
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .text_color(rgb(ACCENT)),
                )
            }
            None => {}
        }
        let mut shown = 0;
        for (fi, f) in self.features.iter().enumerate() {
            // A tag filter matches scenarios (tags above Feature reach them);
            // a broken one hides nothing.
            let feature_hit = match &tags {
                Some(Ok(_)) => false,
                Some(Err(_)) => true,
                None => title_matches(&f.title, query),
            };
            let scenarios: Vec<&ScenarioSummary> = f
                .scenarios
                .iter()
                .filter(|s| match tag_filter {
                    Some(filter) => tags_match(filter, s),
                    None => !searching || feature_hit || title_matches(&s.title, query),
                })
                .collect();
            if searching && !feature_hit && scenarios.is_empty() {
                continue;
            }
            shown += 1;
            let open = searching || self.feature_open.contains(&f.path);
            let running_all = self.run_all.as_ref().filter(|r| r.path == f.path);
            let tally = if let Some(all) = running_all {
                format!(
                    "Running all · {}/{} · {} ✓ {} ✗",
                    all.done(),
                    all.total,
                    all.passed,
                    all.failed
                )
            } else if f.error.is_some() {
                "File unreadable".to_string()
            } else if f.scenarios.is_empty() {
                "No scenarios yet".to_string()
            } else {
                f.platforms
                    .iter()
                    .map(|p| {
                        let (passed, total) = f.tally(*p);
                        format!("{} {passed}/{total}", p.short())
                    })
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            let toggle = f.path.clone();
            let menu = f.path.clone();
            tree = tree.child(
                div()
                    .id(("feature", fi))
                    .px_1()
                    .py_1p5()
                    .rounded_sm()
                    .flex()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(
                        text(if open { "▾" } else { "▸" })
                            .w(px(14.))
                            .text_xs()
                            .text_color(rgb(MUTED)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                text(f.title.clone())
                                    .w_full()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate(),
                            )
                            .child(text(tally).text_xs().text_color(rgb(if f.error.is_some() {
                                RECORD
                            } else if running_all.is_some() {
                                ACCENT
                            } else {
                                MUTED
                            }))),
                    )
                    .when(f.error.is_none(), |d| {
                        d.child(dots(("feature-menu", fi)).on_click(cx.listener(
                            move |v, _, window, cx| {
                                cx.stop_propagation();
                                v.open_tree_action(
                                    TreeAction::FeatureMenu(menu.clone()),
                                    window,
                                    cx,
                                );
                            },
                        )))
                    })
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if !v.feature_open.remove(&toggle) {
                            v.feature_open.insert(toggle.clone());
                        }
                        cx.notify();
                    })),
            );
            tree = tree.children(self.feature_panel(f, cx));
            if !open {
                continue;
            }
            for note in &f.notes {
                tree = tree.child(
                    text(note.clone())
                        .ml(px(14.))
                        .px_2()
                        .text_xs()
                        .text_color(rgb(WARN)),
                );
            }
            for (si, s) in scenarios.into_iter().enumerate() {
                let selected = self
                    .selected_scenario
                    .as_ref()
                    .is_some_and(|(p, i)| *p == f.path && *i == s.id);
                let marks: Vec<AnyElement> = if s.is_draft() {
                    vec![
                        text("Draft")
                            .px_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(BORDER))
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .into_any_element(),
                    ]
                } else {
                    let running = selected && self.replay_running();
                    s.platforms
                        .iter()
                        .map(|p| {
                            let (mark, color) = if running && p.platform == self.platform() {
                                ("▶", ACCENT)
                            } else if p.changed {
                                ("↻", WARN)
                            } else {
                                status_mark(p.status)
                            };
                            div()
                                .flex()
                                .text_xs()
                                .child(text(p.platform.short()).text_color(rgb(MUTED)))
                                .child(text(mark).text_color(rgb(color)))
                                .into_any_element()
                        })
                        .collect()
                };
                let subtitle = if s.is_draft() {
                    "No steps yet".to_string()
                } else {
                    let only = if s.tagged {
                        format!(
                            " · {} only",
                            s.platforms
                                .iter()
                                .map(|p| p.platform.label())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    } else {
                        String::new()
                    };
                    let unit = if s.steps == 1 { "step" } else { "steps" };
                    let changed = if s.platforms.iter().any(|p| p.changed) {
                        " · changed since run"
                    } else {
                        ""
                    };
                    let rows = match (s.outline, s.rows.len()) {
                        (false, _) => String::new(),
                        (true, 0) => " · no examples".into(),
                        (true, 1) => " · 1 example".into(),
                        (true, n) => format!(" · {n} examples"),
                    };
                    format!("{} {unit}{rows}{only}{changed}", s.steps)
                };
                let subtitle = if s.tags.is_empty() {
                    subtitle
                } else {
                    format!("{subtitle} · {}", s.tags.join(" "))
                };
                let path = f.path.clone();
                let summary = s.clone();
                let menu = (f.path.clone(), s.id.clone());
                tree = tree.child(
                    div()
                        .id(SharedString::from(format!("scenario-{fi}-{si}")))
                        .ml(px(14.))
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .flex()
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .when(selected, |d| d.bg(rgb(SELECTED)))
                        .hover(|s| s.bg(rgb(HOVER)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    text(s.title.clone())
                                        .w_full()
                                        .text_sm()
                                        .truncate()
                                        .text_color(rgb(if selected {
                                            ACCENT
                                        } else if s.is_draft() {
                                            MUTED
                                        } else {
                                            TEXT
                                        }))
                                        .when(s.is_draft(), |d| d.italic()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(text(subtitle).text_xs().text_color(rgb(MUTED)))
                                        .child(div().flex().gap_1p5().children(marks)),
                                ),
                        )
                        .child(
                            dots(SharedString::from(format!("scenario-menu-{fi}-{si}"))).on_click(
                                cx.listener(move |v, _, window, cx| {
                                    cx.stop_propagation();
                                    v.open_tree_action(
                                        TreeAction::ScenarioMenu(menu.0.clone(), menu.1.clone()),
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                        )
                        .on_click(cx.listener(move |v, _, window, cx| {
                            v.select_scenario(&path, &summary, window, cx)
                        })),
                );
                tree = tree.children(self.scenario_panel_for(f, s, cx));
                if s.outline {
                    tree = tree.children(self.example_rows(f, fi, si, s, selected, tag_filter, cx));
                }
            }
            if f.error.is_some() || searching {
                continue;
            }
            tree = match &self.tree_action {
                Some(action @ TreeAction::NewScenario(p)) if *p == f.path => {
                    tree.child(div().ml(px(14.)).child(self.form_panel(action, cx)))
                }
                _ => {
                    let add = f.path.clone();
                    tree.child(
                        div()
                            .id(("add-scenario", fi))
                            .ml(px(14.))
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(ACCENT)).bg(rgb(HOVER)))
                            .child("+ New scenario")
                            .on_click(cx.listener(move |v, _, window, cx| {
                                v.open_tree_action(TreeAction::NewScenario(add.clone()), window, cx)
                            })),
                    )
                }
            };
        }
        if self.features.is_empty() {
            tree = tree.child(
                text("No features yet. A feature groups the scenarios that test it, on Android, iOS or Web.")
                    .p_2()
                    .text_xs()
                    .text_color(rgb(MUTED)),
            );
        } else if shown == 0 {
            tree = tree.child(
                text("No feature or scenario matches.")
                    .p_2()
                    .text_xs()
                    .text_color(rgb(MUTED)),
            );
        }
        tree
    }
}

impl Inspector {
    /// Puts the feature file, in `lang`, on the clipboard.
    fn copy_feature(
        &mut self,
        path: &std::path::Path,
        lang: waru_core::scenario::Lang,
        cx: &mut Context<Self>,
    ) {
        self.status = match waru_core::feature::FeatureFile::load(path) {
            Ok(file) => {
                cx.write_to_clipboard(ClipboardItem::new_string(file.doc.compose_in(lang)));
                format!("Copied {} as {}", file.doc.feature, lang.name())
            }
            Err(e) => format!("Not copied: {e}"),
        };
        cx.notify();
    }
}
