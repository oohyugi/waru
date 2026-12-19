//! The Scenario tab after a recording: each popup rule and step is its own row with
//! its run status, edited in place and saved back to its `.feature` file. Rows read
//! in the chosen language; files are saved in English.
//! "Edit as text" switches to one editor for the whole file.
use super::*;
use gpui_component::input::{Input as TextField, InputEvent};
use waru_core::{
    gherkin::{self, StepArgument},
    replay::{Outcome, StepResult},
    scenario::{FeatureDraft, PopupRule, RowCheck, Scenario, ScenarioExtra, Step},
};

/// Editable rows of the saved scenario.
#[derive(Default)]
pub(super) struct ScenarioRows {
    pub feature: String,
    pub title: Option<Entity<InputState>>,
    pub description: Option<Entity<InputState>>,
    /// `Background:` rows: popup rules and steps shared by the feature's scenarios.
    pub background: Vec<Entity<InputState>>,
    pub steps: Vec<Entity<InputState>>,
    /// Kept as loaded (kind, description, examples); its step arguments and
    /// `background_arguments` follow the rows as they are added, removed or moved.
    pub extra: ScenarioExtra,
    pub background_arguments: Vec<Option<StepArgument>>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum RowKind {
    Background,
    Step,
}

impl Inspector {
    /// Loads the scenario picked in Features (else the open recording's
    /// scenario file) into the rows and the text editor.
    pub(super) fn load_scenario_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = match &self.selected_scenario {
            Some((path, id)) => waru_core::feature::FeatureFile::load(path)
                .ok()
                .and_then(|f| f.doc.draft(id))
                .map(|d| d.compose()),
            None => self
                .last_output
                .as_ref()
                .and_then(|d| std::fs::read_to_string(Scenario::feature_path(d)).ok()),
        };
        let lang = self.lang();
        self.scenario_saved = text.map(|text| {
            let draft = FeatureDraft::parse(&text).translated(lang);
            self.set_rows(&draft, window, cx);
            // Compared in the same form the rows save, so loading is not an edit.
            let composed = draft.compose();
            self.scenario_editor
                .update(cx, |s, cx| s.set_value(composed.clone(), window, cx));
            composed
        });
        self.scenario_text_mode = false;
        cx.notify();
    }
    fn new_field(
        &mut self,
        value: &str,
        kind: Option<RowKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let value = value.to_string();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(value, window, cx);
            state
        });
        cx.subscribe_in(
            &input,
            window,
            move |v, input, event: &InputEvent, window, cx| {
                match event {
                    // Enter in a row adds the next row below it.
                    InputEvent::PressEnter { .. } if kind.is_some() => {
                        let kind = kind.unwrap();
                        let index = v.rows_of(kind).iter().position(|r| r == input);
                        if let Some(index) = index {
                            v.insert_row(kind, index + 1, window, cx);
                        }
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            },
        )
        .detach();
        input
    }
    fn set_rows(&mut self, draft: &FeatureDraft, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.new_field(&draft.title, None, window, cx);
        let description = {
            let value = draft.description.join("\n");
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx).multi_line(true).rows(3);
                state.set_value(value, window, cx);
                state
            });
            cx.subscribe_in(&input, window, |_, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            })
            .detach();
            input
        };
        let background = draft
            .background
            .iter()
            .map(|s| self.new_field(s, Some(RowKind::Background), window, cx))
            .collect();
        let steps = draft
            .steps
            .iter()
            .map(|s| self.new_field(s, Some(RowKind::Step), window, cx))
            .collect();
        self.scenario_rows = ScenarioRows {
            feature: draft.feature.clone(),
            title: Some(title),
            description: Some(description),
            background,
            steps,
            extra: draft.extra.clone(),
            background_arguments: draft.background_arguments.clone(),
        };
    }
    fn rows_of(&self, kind: RowKind) -> &Vec<Entity<InputState>> {
        match kind {
            RowKind::Background => &self.scenario_rows.background,
            RowKind::Step => &self.scenario_rows.steps,
        }
    }
    fn rows_of_mut(&mut self, kind: RowKind) -> &mut Vec<Entity<InputState>> {
        match kind {
            RowKind::Background => &mut self.scenario_rows.background,
            RowKind::Step => &mut self.scenario_rows.steps,
        }
    }
    fn arguments_of_mut(&mut self, kind: RowKind) -> &mut Vec<Option<StepArgument>> {
        match kind {
            RowKind::Background => &mut self.scenario_rows.background_arguments,
            RowKind::Step => &mut self.scenario_rows.extra.arguments,
        }
    }
    /// Adds an empty row at `index` and puts the cursor in it.
    pub(super) fn insert_row(
        &mut self,
        kind: RowKind,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.replay_running() {
            return;
        }
        let input = self.new_field("", Some(kind), window, cx);
        input.update(cx, |s, cx| s.focus(window, cx));
        let rows = self.rows_of_mut(kind);
        let index = index.min(rows.len());
        rows.insert(index, input);
        gherkin::insert_argument(self.arguments_of_mut(kind), index);
        cx.notify();
    }
    fn remove_row(&mut self, kind: RowKind, index: usize, cx: &mut Context<Self>) {
        if self.replay_running() {
            return;
        }
        let rows = self.rows_of_mut(kind);
        if index < rows.len() {
            rows.remove(index);
            gherkin::remove_argument(self.arguments_of_mut(kind), index);
        }
        cx.notify();
    }
    /// Moves step `index` to the end of the feature's `Background:`, so every
    /// scenario of the feature runs it first.
    fn move_to_background(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.replay_running() || index >= self.scenario_rows.steps.len() {
            return;
        }
        let rows = &mut self.scenario_rows;
        let input = rows.steps.remove(index);
        let argument = rows.extra.argument(index).cloned();
        gherkin::remove_argument(&mut rows.extra.arguments, index);
        if argument.is_some() {
            rows.background_arguments
                .resize(rows.background.len(), None);
            rows.background_arguments.push(argument);
        }
        rows.background.push(input);
        cx.notify();
    }
    fn move_step(&mut self, index: usize, up: bool, cx: &mut Context<Self>) {
        if self.replay_running() {
            return;
        }
        let rows = &mut self.scenario_rows.steps;
        let other = if up {
            index.checked_sub(1)
        } else {
            Some(index + 1)
        };
        if let Some(other) = other.filter(|o| *o < rows.len()) {
            rows.swap(index, other);
            gherkin::swap_arguments(&mut self.scenario_rows.extra.arguments, index, other);
        }
        cx.notify();
    }
    /// The rows as a draft.
    pub(super) fn scenario_draft(&self, cx: &App) -> FeatureDraft {
        let value = |e: &Entity<InputState>| e.read(cx).value().to_string();
        let rows = &self.scenario_rows;
        FeatureDraft {
            feature: rows.feature.clone(),
            description: rows
                .description
                .as_ref()
                .map(|d| value(d).lines().map(str::to_string).collect())
                .unwrap_or_default(),
            title: rows.title.as_ref().map(value).unwrap_or_default(),
            background: rows.background.iter().map(value).collect(),
            steps: rows.steps.iter().map(value).collect(),
            lang: self.lang(),
            extra: rows.extra.clone(),
            background_arguments: rows.background_arguments.clone(),
        }
    }
    /// The file text the current edits would save.
    pub(super) fn scenario_text(&self, cx: &App) -> String {
        if self.scenario_text_mode {
            self.scenario_editor.read(cx).value().to_string()
        } else {
            self.scenario_draft(cx).compose()
        }
    }
    /// The editor holds changes that are not in the file yet.
    pub(super) fn scenario_dirty(&self, cx: &App) -> bool {
        self.scenario_saved
            .as_ref()
            .is_some_and(|saved| self.scenario_text(cx) != *saved)
    }
    /// The file the editor saves to, for its status line.
    pub(super) fn editor_file_label(&self) -> String {
        match &self.selected_scenario {
            Some((path, _)) => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            None => waru_core::scenario::RECORDING_FEATURE.into(),
        }
    }
    /// Saves the editor into scenario `id` of its feature file. A scenario may
    /// be saved without steps: it stays a draft.
    fn save_feature_scenario(&mut self, path: &std::path::Path, id: &str, cx: &mut Context<Self>) {
        let text = self.scenario_text(cx);
        let draft = FeatureDraft::parse(&text);
        if draft.title.trim().is_empty() {
            self.status = format!("Scenario not saved: {}", draft.lang.msg("title_required"));
            cx.notify();
            return;
        }
        match waru_core::feature::FeatureFile::update(path, |f| f.doc.apply_draft(id, &draft)) {
            Ok(()) => {
                let steps = draft.steps.iter().filter(|s| !s.trim().is_empty()).count();
                self.scenario_saved = Some(text);
                self.refresh_sessions();
                self.status = format!("Scenario saved · {steps} steps · {}", path.display());
            }
            Err(e) => self.status = format!("Scenario not saved: {e}"),
        }
        cx.notify();
    }
    pub(super) fn save_scenario(&mut self, cx: &mut Context<Self>) {
        if self.replay_running() {
            return;
        }
        if let Some((path, id)) = self.selected_scenario.clone() {
            return self.save_feature_scenario(&path, &id, cx);
        }
        let Some(directory) = self.last_output.clone() else {
            return;
        };
        if self.replay_running() {
            return;
        }
        if !self.scenario_text_mode
            && let Some(problem) = self.scenario_draft(cx).blocking_problem()
        {
            self.status = format!("Scenario not saved: {problem}");
            cx.notify();
            return;
        }
        let text = self.scenario_text(cx);
        match Scenario::save_feature(&directory, &text) {
            Ok(scenario) => {
                // The session list and report show the session's title and
                // acceptance criteria: keep them in step with the feature.
                let draft = FeatureDraft::parse(&text);
                let synced = if draft.title.trim().is_empty() {
                    Ok(())
                } else {
                    waru_core::library::update_session_meta(
                        &directory,
                        &draft.title,
                        &draft.description.join("\n"),
                    )
                    .map(|session| self.last_session = Some(session))
                };
                self.scenario_saved = Some(text);
                self.refresh_sessions();
                self.status = match synced {
                    Ok(()) => format!(
                        "Scenario saved · {} steps · {}",
                        scenario.steps.len(),
                        Scenario::feature_path(&directory).display()
                    ),
                    Err(e) => format!("Scenario saved; session title not updated: {e}"),
                };
            }
            Err(error) => self.status = format!("Scenario not saved: {error}"),
        }
        cx.notify();
    }
    pub(super) fn revert_scenario(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(saved) = self.scenario_saved.clone() {
            self.set_rows(&FeatureDraft::parse(&saved), window, cx);
            self.scenario_editor
                .update(cx, |s, cx| s.set_value(saved, window, cx));
            self.status = "Scenario changes discarded.".into();
            cx.notify();
        }
    }
    /// Shows the rows (and the saved copy they are compared with) in `lang`,
    /// keeping unsaved edits; files stay English.
    pub(super) fn set_lang(
        &mut self,
        lang: waru_core::scenario::Lang,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.lang() == lang || self.replay_running() {
            return;
        }
        let current = FeatureDraft::parse(&self.scenario_text(cx));
        if let Some(ws) = self.workspace.as_mut()
            && let Err(e) = ws.set_language(lang)
        {
            self.status = format!("Language not saved: {e}");
        }
        if let Some(saved) = self.scenario_saved.take() {
            self.scenario_saved = Some(FeatureDraft::parse(&saved).translated(lang).compose());
            let draft = current.translated(lang);
            self.set_rows(&draft, window, cx);
            let text = draft.compose();
            self.scenario_editor
                .update(cx, |s, cx| s.set_value(text, window, cx));
        }
        cx.notify();
    }
    /// Switches between the rows and one text editor, carrying the edits over.
    pub(super) fn toggle_scenario_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.replay_running() {
            return;
        }
        if self.scenario_text_mode {
            let text = self.scenario_editor.read(cx).value().to_string();
            self.set_rows(&FeatureDraft::parse(&text), window, cx);
        } else {
            let text = self.scenario_draft(cx).compose();
            self.scenario_editor
                .update(cx, |s, cx| s.set_value(text, window, cx));
        }
        self.scenario_text_mode = !self.scenario_text_mode;
        cx.notify();
    }

    pub(super) fn scenario_editor_panel(&self, saved: &str, cx: &mut Context<Self>) -> AnyElement {
        let dirty = self.scenario_text(cx) != saved;
        let editable = !self.replay_running();
        let can_run = self.can_run_scenario() && !dirty;
        let status = match (&self.replay, dirty) {
            (Some(run), _) if run.running => (format!("RUNNING · {}", run.title), TEXT),
            (_, true) => ("Unsaved changes · save before Run".into(), RECORD),
            (Some(run), false) => (
                run.summary.clone(),
                if run.summary.starts_with("PASSED") {
                    PASS
                } else {
                    FAIL
                },
            ),
            (None, false) => (format!("Saved · {}", self.editor_file_label()), MUTED),
        };
        let header = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(text(status.0).text_sm().text_color(rgb(status.1)))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        button("scenario-revert", "Revert", dirty && editable).on_click(
                            cx.listener(move |v, _, window, cx| {
                                if dirty {
                                    v.revert_scenario(window, cx)
                                }
                            }),
                        ),
                    )
                    .child(
                        button("scenario-save", "Save", dirty && editable)
                            .when(dirty, theme::on)
                            .on_click(cx.listener(move |v, _, _, cx| {
                                if dirty {
                                    v.save_scenario(cx)
                                }
                            })),
                    )
                    .child(div().flex_1())
                    .children(waru_core::scenario::Lang::all().map(|lang| {
                        let on = self.lang() == lang;
                        button(
                            SharedString::from(format!("scenario-lang-{}", lang.code())),
                            lang.code().to_uppercase(),
                            editable,
                        )
                        .when(on, theme::on)
                        .on_click(cx.listener(move |v, _, window, cx| v.set_lang(lang, window, cx)))
                    }))
                    .child(if self.replay_running() {
                        button("scenario-stop", "■ Stop run", true)
                            .border_color(rgb(RECORD))
                            .text_color(rgb(RECORD))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.stop_scenario();
                                cx.notify();
                            }))
                    } else {
                        let label =
                            match (self.scenario_rows.extra.is_outline(), &self.selected_row) {
                                (false, _) => "▶ Run",
                                (true, Some(_)) => "▶ Run row",
                                (true, None) => "▶ Run all rows",
                            };
                        button("scenario-run", label, can_run)
                            .when(can_run, theme::on)
                            .on_click(cx.listener(|v, _, _, cx| v.run_scenario(cx)))
                    }),
            );
        let toggle = div()
            .id("scenario-text-mode")
            .text_xs()
            .text_color(rgb(MUTED))
            .when(editable, |d| {
                d.cursor_pointer().hover(|s| s.text_color(rgb(TEXT)))
            })
            .child(if self.scenario_text_mode {
                "← Edit per step"
            } else {
                "Edit as text →"
            })
            .on_click(cx.listener(|v, _, window, cx| v.toggle_scenario_text(window, cx)));
        let body = if self.scenario_text_mode {
            self.scenario_text_body(editable, cx)
        } else {
            self.scenario_rows_body(editable, cx)
        };
        div()
            .id("scenario-editor")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(header)
            .child(toggle)
            .child(body)
            .into_any_element()
    }

    fn scenario_rows_body(&self, editable: bool, cx: &mut Context<Self>) -> Div {
        let draft = self.scenario_draft(cx);
        let label = |s: &str| text(s.to_string()).text_xs().text_color(rgb(MUTED));
        let row_w = px(super::recorder::SESSION_FIELD_W - 18.);
        let small = |id: SharedString, label: &'static str| {
            div()
                .id(id)
                .px_1()
                .rounded_sm()
                .text_xs()
                .text_color(rgb(MUTED))
                .when(editable, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                })
                .child(label)
        };
        let mut body = div().flex().flex_col().gap_3();
        if let (Some(title), Some(description)) =
            (&self.scenario_rows.title, &self.scenario_rows.description)
        {
            body = body
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(label("Scenario title"))
                        .child(
                            TextField::new(title)
                                .w(px(super::recorder::SESSION_FIELD_W))
                                .disabled(!editable),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(label("Acceptance criteria"))
                        .child(
                            TextField::new(description)
                                .w(px(super::recorder::SESSION_FIELD_W))
                                .disabled(!editable),
                        ),
                );
        }

        // `Background:` rows: popup rules, and steps run before every scenario
        // of the feature (the first `background` results of a run).
        let run = self.replay.as_ref();
        let mut background = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(heading("BACKGROUND"))
            .child(label(
                "Shared by every scenario of this feature: steps run first, popup rules close popups whenever they show.",
            ));
        let mut ran = 0;
        for (i, ((input, check), sentence)) in self
            .scenario_rows
            .background
            .iter()
            .zip(draft.check_background())
            .zip(&draft.background)
            .enumerate()
        {
            let rule = PopupRule::parse(sentence).is_some();
            let result = (!rule && !sentence.trim().is_empty())
                .then(|| {
                    ran += 1;
                    run.filter(|r| ran <= r.background)
                        .and_then(|r| step_result(r, ran - 1, sentence))
                })
                .flatten();
            let problem = match check {
                RowCheck::Problem { message, .. } => Some(message),
                RowCheck::Ok { .. } => None,
            };
            let (mark, color) = match (rule, &result) {
                (true, _) => ("⚑", RECORD),
                (false, Some(r)) => r.mark(),
                (false, None) => ("·", MUTED),
            };
            let border = match (&problem, &result) {
                (Some(_), _) => RECORD,
                (None, Some(r)) => r.border(),
                _ => 0,
            };
            background = background.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_sm()
                    .border_1()
                    .border_color(if border == 0 { rgba(0) } else { rgb(border) })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(text(mark).text_xs().text_color(rgb(color)))
                            .child(label(check.keyword()))
                            .child(div().flex_1())
                            .child(small(format!("background-del-{i}").into(), "×").on_click(
                                cx.listener(move |v, _, _, cx| {
                                    v.remove_row(RowKind::Background, i, cx)
                                }),
                            )),
                    )
                    .child(TextField::new(input).w(row_w).disabled(!editable))
                    .children(problem.map(|m| text(m).text_xs().text_color(rgb(RECORD))))
                    .children(result.and_then(|r| r.detail())),
            );
        }
        let background_count = self.scenario_rows.background.len();
        background = background.child(
            small("background-add".into(), "+ Add background step").on_click(cx.listener(
                move |v, _, window, cx| {
                    v.insert_row(RowKind::Background, background_count, window, cx)
                },
            )),
        );

        // Steps, with the last run's result under each.
        let mut steps = div().flex().flex_col().gap_2().child(heading("STEPS"));
        let count = self.scenario_rows.steps.len();
        for (i, ((input, check), sentence)) in self
            .scenario_rows
            .steps
            .iter()
            .zip(draft.check_steps())
            .zip(&draft.steps)
            .enumerate()
        {
            // Results of a run start with its Background steps.
            let result = run.and_then(|r| step_result(r, r.background + i, sentence));
            let (mark, color) = result.as_ref().map_or(("·", MUTED), RowResult::mark);
            let problem = match check {
                RowCheck::Problem { message, .. } => Some(message),
                RowCheck::Ok { .. } => None,
            };
            let border = match (&problem, &result) {
                (Some(_), _) => RECORD,
                (None, Some(r)) => r.border(),
                _ => 0,
            };
            let mut row =
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_sm()
                    .border_1()
                    // Only a running, failed or flagged step gets a frame.
                    .border_color(if border == 0 { rgba(0) } else { rgb(border) })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(text(mark).text_sm().text_color(rgb(color)))
                            .child(label(&format!("{}. {}", i + 1, check.keyword())))
                            .child(div().flex_1())
                            .when(i > 0, |d| {
                                d.child(small(format!("step-up-{i}").into(), "↑").on_click(
                                    cx.listener(move |v, _, _, cx| v.move_step(i, true, cx)),
                                ))
                            })
                            .when(i + 1 < count, |d| {
                                d.child(small(format!("step-down-{i}").into(), "↓").on_click(
                                    cx.listener(move |v, _, _, cx| v.move_step(i, false, cx)),
                                ))
                            })
                            .child(
                                small(format!("step-bg-{i}").into(), "↥ Background").on_click(
                                    cx.listener(move |v, _, _, cx| v.move_to_background(i, cx)),
                                ),
                            )
                            .child(small(format!("step-del-{i}").into(), "×").on_click(
                                cx.listener(move |v, _, _, cx| v.remove_row(RowKind::Step, i, cx)),
                            )),
                    )
                    .child(TextField::new(input).w(row_w).disabled(!editable));
            if let Some(message) = problem {
                row = row.child(text(message).text_xs().text_color(rgb(RECORD)));
            }
            row = row.children(result.and_then(|r| r.detail()));
            steps = steps.child(row);
        }
        steps = steps.child(small("step-add".into(), "+ Add step").on_click(
            cx.listener(move |v, _, window, cx| v.insert_row(RowKind::Step, count, window, cx)),
        ));
        let blocking = draft.blocking_problem();
        body.child(background)
            .child(steps)
            .children(self.examples_table(&draft, cx))
            .children(blocking.map(|m| text(m).text_xs().text_color(rgb(RECORD))))
            .child(label(
                "Keywords (Given, When, Then, And) follow from each sentence, in the language picked above; the file is saved in English. Enter adds a row below. ↥ Background moves a step into the feature's Background, so every scenario runs it first. A popup that may not show: the user taps text \"Close\" if text \"…\" appears. Sentences: docs/gherkin-standard.md.",
            ))
    }

    /// An outline's Examples, read-only (edit them with Edit as text). A click
    /// on a row picks it, so Run runs only that row.
    fn examples_table(&self, draft: &FeatureDraft, cx: &mut Context<Self>) -> Option<Div> {
        let extra = &draft.extra;
        if !extra.is_outline() {
            return None;
        }
        let summary = self.selected_summary();
        let rows = extra.rows();
        let mut section = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(heading("EXAMPLES"))
            .child(
                text(if rows.is_empty() {
                    "No example rows yet: add an Examples table with Edit as text."
                } else {
                    "Each row runs the steps with its values in place of <column>. Click a row to run only it; edit the table with Edit as text."
                })
                .text_xs()
                .text_color(rgb(MUTED)),
            );
        let cell = |value: &str| {
            text(value.to_string())
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
        };
        for (e, examples) in extra.examples.iter().enumerate() {
            let mut table = div()
                .flex()
                .flex_col()
                .rounded_sm()
                .border_1()
                .border_color(rgb(BORDER))
                .child(div().px_2().py_1().text_xs().text_color(rgb(MUTED)).child(
                    if examples.name.trim().is_empty() {
                        "Examples".to_string()
                    } else {
                        format!("Examples: {}", examples.name.trim())
                    },
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .border_t_1()
                        .border_color(rgb(BORDER))
                        .font_weight(FontWeight::SEMIBOLD)
                        .children(examples.header().iter().map(|h| cell(h))),
                );
            for (ri, row) in rows.iter().filter(|r| r.examples == e).enumerate() {
                let selected = self.selected_row.as_deref() == Some(row.key.as_str());
                let status = summary
                    .as_ref()
                    .and_then(|(_, s)| s.rows.iter().find(|r| r.key == row.key))
                    .and_then(|r| r.on(self.platform()))
                    .map(|p| {
                        if p.changed {
                            ("↻", WARN)
                        } else {
                            super::features_panel::status_mark(p.status)
                        }
                    })
                    .unwrap_or(("·", MUTED));
                let pick = summary.clone().map(|(path, s)| (path, s, row.key.clone()));
                table = table.child(
                    div()
                        .id(SharedString::from(format!("examples-{e}-{ri}")))
                        .flex()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .border_t_1()
                        .border_color(rgb(BORDER))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(rgb(SELECTED)))
                        .hover(|s| s.bg(rgb(HOVER)))
                        .children(row.values.iter().map(|(_, v)| cell(v)))
                        .child(text(status.0).text_xs().text_color(rgb(status.1)))
                        .on_click(cx.listener(move |v, _, window, cx| {
                            if let Some((path, s, key)) = &pick {
                                v.select_row(path, s, key, window, cx)
                            }
                        })),
                );
            }
            section = section.child(table);
        }
        Some(section)
    }

    fn scenario_text_body(&self, editable: bool, cx: &mut Context<Self>) -> Div {
        let value = self.scenario_editor.read(cx).value().to_string();
        let problems = Scenario::check_feature(&value);
        let mut checks = div().flex().flex_col().gap_1().text_xs();
        if problems.is_empty() {
            checks = checks.child(
                div()
                    .text_color(rgb(ACCENT))
                    .child("✓ Every step is recognised by the runner"),
            );
        } else {
            let lines: Vec<&str> = value.lines().collect();
            for problem in problems {
                let mut row = div().flex().flex_col().text_color(rgb(RECORD));
                if let Some(line) = problem.line.checked_sub(1).and_then(|i| lines.get(i)) {
                    row = row.child(div().font_family("Menlo").child(format!(
                        "{} │ {}",
                        problem.line,
                        line.trim()
                    )));
                }
                checks = checks.child(row.child(problem.message));
            }
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div().h(px(360.)).child(
                    // Inputs need an explicit width in the side panel or their
                    // text is not laid out.
                    TextField::new(&self.scenario_editor)
                        .w(px(super::recorder::SESSION_FIELD_W))
                        .h_full()
                        .disabled(!editable),
                ),
            )
            .child(checks)
            .children(self.replay_panel().map(|p| p.text_xs()))
    }
}

/// A run's result for one row, when the run used the same step there.
struct RowResult<'a> {
    result: Option<&'a StepResult>,
    current: bool,
}
impl RowResult<'_> {
    fn mark(&self) -> (&'static str, u32) {
        match (self.result.map(|r| &r.outcome), self.current) {
            (Some(Outcome::Passed), _) => ("✓", PASS),
            (Some(_), _) => ("✗", FAIL),
            (None, true) => ("▶", TEXT),
            (None, false) => ("·", MUTED),
        }
    }
    /// Only a running or failed step gets a frame.
    fn border(&self) -> u32 {
        match (self.result, self.current) {
            (Some(r), _) if r.outcome != Outcome::Passed => FAIL,
            (None, true) => BORDER_ON,
            _ => 0,
        }
    }
    fn detail(&self) -> Option<Div> {
        let r = self.result?;
        let mut d = format!("{} · {:.1}s", r.detail, r.duration_ms as f64 / 1000.);
        if !r.popups.is_empty() {
            d.push_str(&format!(" · popup closed: {}", r.popups.join(", ")));
        }
        let color = if r.outcome == Outcome::Passed {
            MUTED
        } else {
            FAIL
        };
        Some(text(d).text_xs().text_color(rgb(color)))
    }
}
/// The result of step `index` of `run`, if the run used the same step as the
/// row reading `sentence`.
fn step_result<'a>(
    run: &'a super::replay::ReplayRun,
    index: usize,
    sentence: &str,
) -> Option<RowResult<'a>> {
    let (ran, result) = run.steps.get(index)?;
    // A row of an outline ran with its values in place of `<column>`.
    let sentence = waru_core::scenario::substitute(sentence, &run.values);
    (Step::parse(ran) == Step::parse(&sentence)).then(|| RowResult {
        result: result.as_ref(),
        current: run.running && run.current == Some(index),
    })
}
