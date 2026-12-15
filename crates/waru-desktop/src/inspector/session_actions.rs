//! The `⋯` menu of a saved session in the sidebar: Rename, Duplicate, Move to Trash.
use super::*;
use gpui_component::input::Input as TextField;
use std::path::Path;
use waru_core::{library, project::SessionSummary};

/// What the sidebar shows under one session row.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum SessionAction {
    Menu(PathBuf),
    Rename(PathBuf),
    Trash(PathBuf),
}
impl SessionAction {
    fn dir(&self) -> &Path {
        match self {
            Self::Menu(d) | Self::Rename(d) | Self::Trash(d) => d,
        }
    }
}

impl Inspector {
    pub(super) fn toggle_session_menu(&mut self, dir: &Path, cx: &mut Context<Self>) {
        self.tree_action = None;
        self.session_action = match &self.session_action {
            Some(action) if action.dir() == dir => None,
            _ => Some(SessionAction::Menu(dir.to_path_buf())),
        };
        cx.notify();
    }
    /// Why `dir` cannot be changed right now, if it cannot.
    fn change_blocked(&mut self, dir: &Path, cx: &mut Context<Self>) -> Option<&'static str> {
        if self.session_busy() || self.session_job {
            Some("Finish the recording or run first.")
        } else if self.last_output.as_deref() == Some(dir) && self.scenario_dirty(cx) {
            self.panel_tab = 2;
            Some("Save or revert the scenario changes first.")
        } else {
            None
        }
    }
    fn blocked(&mut self, dir: &Path, cx: &mut Context<Self>) -> bool {
        match self.change_blocked(dir, cx) {
            Some(reason) => {
                self.status = reason.into();
                cx.notify();
                true
            }
            None => false,
        }
    }
    fn start_rename(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked(dir, cx) {
            return;
        }
        match library::load_session(dir) {
            Ok(session) => {
                self.rename_title
                    .update(cx, |s, cx| s.set_value(session.title, window, cx));
                self.rename_ac.update(cx, |s, cx| {
                    s.set_value(session.acceptance_criteria, window, cx)
                });
                self.rename_title.update(cx, |s, cx| s.focus(window, cx));
                self.session_action = Some(SessionAction::Rename(dir.to_path_buf()));
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify();
    }
    pub(super) fn save_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(SessionAction::Rename(dir)) = self.session_action.clone() else {
            return;
        };
        if self.blocked(&dir, cx) {
            return;
        }
        let title = self.rename_title.read(cx).value().to_string();
        let ac = self.rename_ac.read(cx).value().to_string();
        match library::rename_session(&dir, &title, &ac) {
            Ok(session) => {
                self.status = format!("Renamed to “{}”.", session.title);
                if self.last_output.as_ref() == Some(&dir) {
                    self.last_session = Some(session);
                    self.load_scenario_file(window, cx);
                }
                self.session_action = None;
                self.refresh_sessions();
            }
            Err(e) => self.status = format!("Not renamed: {e}"),
        }
        cx.notify();
    }
    fn duplicate(&mut self, dir: &Path, cx: &mut Context<Self>) {
        if self.blocked(dir, cx) {
            return;
        }
        self.session_action = None;
        self.session_job = true;
        self.status = "Copying the session (video included)…".into();
        cx.notify();
        let source = dir.to_path_buf();
        let handle = self.window_handle;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { library::duplicate_session(&source) })
                .await;
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = this.update(cx, |v, cx| {
                    v.session_job = false;
                    v.refresh_sessions();
                    match result {
                        Ok(copy) => {
                            if let Some(summary) =
                                v.sessions.iter().find(|s| s.dir == copy).cloned()
                            {
                                v.open_session(&summary, window, cx);
                            }
                            v.status = format!("Duplicated to {}", copy.display());
                        }
                        Err(e) => v.status = format!("Not duplicated: {e}"),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
    fn trash(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked(dir, cx) {
            return;
        }
        let title = self
            .sessions
            .iter()
            .find(|s| s.dir == dir)
            .map_or_else(String::new, |s| s.title.clone());
        match library::trash_session(dir, &library::trash_dir()) {
            Ok(_) => {
                if self.last_output.as_deref() == Some(dir) {
                    self.close_session(window, cx);
                }
                self.status = format!("Moved “{title}” to the Trash. Finder can put it back.");
            }
            Err(e) => self.status = e.to_string(),
        }
        self.session_action = None;
        self.refresh_sessions();
        cx.notify();
    }

    /// The menu, rename form or Trash confirmation under `s`, when open.
    pub(super) fn session_action_panel(
        &self,
        s: &SessionSummary,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let action = self.session_action.as_ref().filter(|a| a.dir() == s.dir)?;
        let panel = div()
            .mx_1()
            .mb_1()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(BG));
        let dir = s.dir.clone();
        let item = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(0x293a31)))
                .child(label)
        };
        let cancel = || {
            button("session-cancel", "Cancel", true).on_click(cx.listener(|v, _, _, cx| {
                v.session_action = None;
                cx.notify();
            }))
        };
        Some(match action {
            SessionAction::Menu(_) => {
                let (rename, duplicate, trash) = (dir.clone(), dir.clone(), dir);
                panel
                    .child(item("session-rename", "Rename…").on_click(cx.listener(
                        move |v, _, window, cx| v.start_rename(&rename, window, cx),
                    )))
                    .child(item("session-duplicate", "Duplicate").on_click(cx.listener(
                        move |v, _, _, cx| v.duplicate(&duplicate, cx),
                    )))
                    .child(
                        item("session-trash", "Move to Trash…")
                            .text_color(rgb(RECORD))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                if !v.blocked(&trash, cx) {
                                    v.session_action = Some(SessionAction::Trash(trash.clone()));
                                    cx.notify();
                                }
                            })),
                    )
            }
            SessionAction::Rename(_) => panel
                .gap_2()
                .child(text("Title").text_xs().text_color(rgb(MUTED)))
                .child(TextField::new(&self.rename_title))
                .child(
                    text("Acceptance criteria (one per line)")
                        .text_xs()
                        .text_color(rgb(MUTED)),
                )
                .child(TextField::new(&self.rename_ac))
                .when(!s.evidence_only, |d| {
                    d.child(
                        text("Also renames the scenario; its steps stay as they are.")
                            .text_xs()
                            .text_color(rgb(MUTED)),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("session-rename-save", "Save", true)
                                .border_color(rgb(ACCENT))
                                .text_color(rgb(ACCENT))
                                .on_click(
                                    cx.listener(|v, _, window, cx| v.save_rename(window, cx)),
                                ),
                        )
                        .child(cancel()),
                ),
            SessionAction::Trash(_) => panel
                .gap_2()
                .child(
                    text(format!(
                        "Move “{}” to the Trash? Its video, screenshots and scenario go with it; Finder can put it back.",
                        s.title
                    ))
                    .text_xs(),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("session-trash-confirm", "Move to Trash", true)
                                .border_color(rgb(RECORD))
                                .text_color(rgb(RECORD))
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    v.trash(&dir, window, cx)
                                })),
                        )
                        .child(cancel()),
                ),
        })
    }
}
