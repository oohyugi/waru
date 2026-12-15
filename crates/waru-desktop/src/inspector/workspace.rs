//! Projects (top bar menu) and the left sidebar: Features tree and Evidence recordings.
use super::*;
use gpui_component::input::Input as TextField;
use std::path::Path;
use waru_core::project::{self, SessionSummary};

pub(super) const SIDEBAR_W: f32 = 236.;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des",
];
/// `9 Des 22:05`, in the Mac's local time zone.
fn date_label(unix_ms: u64) -> String {
    if unix_ms == 0 {
        return "—".into();
    }
    let secs = (unix_ms / 1000) as libc::time_t;
    // SAFETY: `localtime_r` only writes the `tm` it is given.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return "—".into();
    }
    format_tm(tm.tm_mday, tm.tm_mon, tm.tm_hour, tm.tm_min)
}
fn format_tm(day: i32, month: i32, hour: i32, minute: i32) -> String {
    let month = MONTHS.get(month as usize).copied().unwrap_or("?");
    format!("{day} {month} {hour:02}:{minute:02}")
}

impl Inspector {
    /// Recording, saving or replaying ties the window to the open session.
    pub(super) fn session_busy(&self) -> bool {
        self.recording.is_some()
            || self.record_pending
            || self.saving
            || self.replay_running()
            || self.install_job.is_some()
    }
    pub(super) fn active_project(&self) -> Option<&project::Project> {
        self.workspace.as_ref()?.active.as_ref()
    }
    /// Re-reads the open project's sessions folder.
    pub(super) fn refresh_sessions(&mut self) {
        self.sessions = project::list_sessions(&self.recordings_root());
        self.features = self
            .active_project()
            .map(|p| p.features())
            .unwrap_or_default();
    }
    /// Why the open session cannot be left right now, if it cannot.
    pub(super) fn leave_blocked(&mut self, cx: &mut Context<Self>) -> Option<&'static str> {
        if self.session_busy() {
            Some("Finish the recording or run before switching.")
        } else if self.scenario_dirty(cx) {
            self.panel_tab = 2;
            Some("Save or revert the scenario changes first.")
        } else {
            None
        }
    }
    pub(super) fn open_session(
        &mut self,
        summary: &SessionSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.last_output.as_ref() == Some(&summary.dir) {
            return;
        }
        if let Some(reason) = self.leave_blocked(cx) {
            self.status = reason.into();
            cx.notify();
            return;
        }
        let loaded = std::fs::read_to_string(summary.dir.join("session.json"))
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<ManualSession>(&t).map_err(|e| e.to_string()));
        match loaded {
            Ok(session) => {
                self.selected_scenario = None;
                self.panel_tab = if session.evidence_only { 3 } else { 2 };
                self.status = format!("Opened “{}” · {}", session.title, summary.dir.display());
                self.last_session = Some(session);
                self.last_output = Some(summary.dir.clone());
                self.replay = None;
                self.load_scenario_file(window, cx);
            }
            Err(e) => self.status = format!("Cannot open {}: {e}", summary.dir.display()),
        }
        cx.notify();
    }
    /// Shows nothing from the previous project.
    pub(super) fn close_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_scenario = None;
        self.last_session = None;
        self.last_output = None;
        self.replay = None;
        self.load_scenario_file(window, cx);
        if self.panel_tab == 2 {
            self.panel_tab = 1;
        }
    }
    fn after_project_change(
        &mut self,
        result: core::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => {
                self.session_action = None;
                self.close_session(window, cx);
                self.refresh_sessions();
                if let Some(p) = self.active_project() {
                    let status = format!("Project “{}” · {}", p.name(), p.root.display());
                    window.set_window_title(&format!("waru. — {}", p.name()));
                    self.status = status;
                }
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify();
    }
    /// Runs `change` on the workspace unless the open session cannot be left.
    fn change_project(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut project::Workspace) -> core::Result<()>,
    ) {
        self.project_menu_open = false;
        if let Some(reason) = self.leave_blocked(cx) {
            self.status = reason.into();
            cx.notify();
            return;
        }
        let Some(ws) = self.workspace.as_mut() else {
            return;
        };
        let result = change(ws);
        self.after_project_change(result, window, cx);
    }
    /// Asks for a folder, then applies `change` to it.
    fn pick_folder(
        &mut self,
        new: bool,
        cx: &mut Context<Self>,
        change: fn(&mut project::Workspace, &std::path::Path) -> core::Result<()>,
    ) {
        self.project_menu_open = false;
        cx.notify();
        // Either dialog, as one future of the chosen folder.
        let picked: std::pin::Pin<Box<dyn std::future::Future<Output = Option<PathBuf>>>> = if new {
            let parent = self
                .active_project()
                .and_then(|p| p.root.parent().map(Path::to_path_buf))
                .or_else(|| {
                    project::default_project_root()
                        .parent()
                        .map(Path::to_path_buf)
                })
                .unwrap_or_default();
            let rx = cx.prompt_for_new_path(&parent, Some("New project"));
            Box::pin(async move { rx.await.ok()?.ok()? })
        } else {
            let rx = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Open as project".into()),
            });
            Box::pin(async move { rx.await.ok()?.ok()??.into_iter().next() })
        };
        let handle = self.window_handle;
        cx.spawn(async move |this, cx| {
            let path = picked.await;
            let Some(path) = path else {
                return;
            };
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = this.update(cx, |v, cx| {
                    v.change_project(window, cx, |ws| change(ws, &path));
                });
            });
        })
        .detach();
    }

    /// Project name with its menu: switch, New project…, Open folder…, Remove.
    pub(super) fn project_menu(&self, cx: &mut Context<Self>) -> Div {
        let Some(ws) = &self.workspace else {
            return div().child(text("./recordings").text_sm().text_color(rgb(MUTED)));
        };
        let busy = self.session_busy();
        let name = ws
            .active
            .as_ref()
            .map_or("No project".to_string(), |p| p.name().to_string());
        let mut menu = div().relative().child(
            button("project-menu", format!("{name}  ▾"), !busy)
                .font_weight(FontWeight::SEMIBOLD)
                .on_click(cx.listener(move |v, _, _, cx| {
                    if !busy {
                        v.project_menu_open = !v.project_menu_open;
                        cx.notify();
                    }
                })),
        );
        if !self.project_menu_open || busy {
            return menu;
        }
        let item = |id: SharedString| {
            div()
                .id(id)
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(0x293a31)))
        };
        let mut list = div()
            .w(px(320.))
            .p_1()
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .shadow_lg()
            .child(
                text("PROJECTS")
                    .px_3()
                    .pt_1()
                    .text_xs()
                    .text_color(rgb(MUTED)),
            );
        let active = ws.active.as_ref().map(|p| p.root.clone());
        for (i, (root, project)) in ws.registry.projects().into_iter().enumerate() {
            let on = active.as_ref() == Some(&root);
            let path = root.display().to_string();
            let row = match project {
                Ok(p) => {
                    let target = root.clone();
                    item(format!("project-{i}").into())
                        .when(on, |d| d.text_color(rgb(ACCENT)))
                        .child(
                            text(format!("{}{}", if on { "✓ " } else { "" }, p.name())).text_sm(),
                        )
                        .child(text(path).text_xs().text_color(rgb(MUTED)))
                        .on_click(cx.listener(move |v, _, window, cx| {
                            if on {
                                v.project_menu_open = false;
                                cx.notify();
                            } else {
                                let target = target.clone();
                                v.change_project(window, cx, move |ws| ws.open_project(&target));
                            }
                        }))
                }
                Err(_) => item(format!("project-{i}").into())
                    .opacity(0.5)
                    .child(text("Unavailable — folder moved or deleted").text_sm())
                    .child(text(path).text_xs().text_color(rgb(MUTED))),
            };
            list = list.child(row);
        }
        list = list
            .child(div().my_1().h(px(1.)).bg(rgb(BORDER)))
            .child(
                item("project-new".into())
                    .child(text("New project…").text_sm())
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.pick_folder(true, cx, |ws, p| ws.create_project(p))
                    })),
            )
            .child(
                item("project-open".into())
                    .child(text("Open folder…").text_sm())
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.pick_folder(false, cx, |ws, p| ws.open_project(p))
                    })),
            );
        if let Some(root) = active.filter(|_| ws.registry.projects.len() > 1) {
            list = list.child(
                item("project-remove".into())
                    .child(text("Remove from list").text_sm())
                    .child(
                        text("Files stay in the folder.")
                            .text_xs()
                            .text_color(rgb(MUTED)),
                    )
                    .on_click(cx.listener(move |v, _, window, cx| {
                        let root = root.clone();
                        v.change_project(window, cx, move |ws| ws.remove_project(&root));
                    })),
            );
        }
        menu = menu.child(deferred(
            anchored().child(
                div()
                    .mt(px(44.))
                    .occlude()
                    .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                        v.project_menu_open = false;
                        cx.notify();
                    }))
                    .child(list),
            ),
        ));
        menu
    }

    /// The Features tree, then the Evidence recordings (newest first), both
    /// filtered by the search field.
    pub(super) fn sessions_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let query = self.session_search.read(cx).value().to_string();
        // Recordings made into a scenario belong to it, not to Evidence.
        let evidence: Vec<&SessionSummary> = self
            .sessions
            .iter()
            .filter(|s| s.scenario_id.is_none())
            .collect();
        let shown: Vec<&SessionSummary> = evidence
            .iter()
            .copied()
            .filter(|s| s.matches(&query))
            .collect();
        let shown_count = shown.len();
        let busy = self.session_busy();
        let mut list = div().flex().flex_col().gap_0p5();
        for (i, s) in shown.into_iter().enumerate() {
            let open = self.last_output.as_ref() == Some(&s.dir);
            let (mark, color) = match (s.evidence_only, s.last_replay) {
                (true, _) => ("○", MUTED),
                (false, Some(true)) => ("✓", ACCENT),
                (false, Some(false)) => ("✗", RECORD),
                (false, None) => ("●", MUTED),
            };
            let kind = if s.evidence_only {
                "evidence"
            } else {
                "scenario"
            };
            let summary = s.clone();
            let menu_dir = s.dir.clone();
            let row = div()
                .id(("session", i))
                .px_2()
                .py_1p5()
                .rounded_md()
                .flex()
                .gap_2()
                .when(open, |d| d.bg(rgb(0x22332b)))
                .when(!busy, |d| d.cursor_pointer().hover(|s| s.bg(rgb(0x293a31))))
                .when(busy && !open, |d| d.opacity(0.5))
                .child(text(mark).text_sm().text_color(rgb(color)))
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
                                .when(open, |d| d.text_color(rgb(ACCENT))),
                        )
                        .child(
                            text(match &s.error {
                                Some(_) => "session.json unreadable".to_string(),
                                None => format!("{} · {kind}", date_label(s.started_unix_ms)),
                            })
                            .text_xs()
                            .text_color(rgb(if s.error.is_some() { RECORD } else { MUTED })),
                        ),
                )
                .when(s.error.is_none(), |d| {
                    d.child(
                        div()
                            .id(("session-menu", i))
                            .px_1()
                            .rounded_sm()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(TEXT)).bg(rgb(0x2f4238)))
                            .child("⋯")
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                v.toggle_session_menu(&menu_dir, cx);
                            })),
                    )
                })
                .on_click(
                    cx.listener(move |v, _, window, cx| v.open_session(&summary, window, cx)),
                );
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .child(row)
                    .children(self.session_action_panel(s, cx)),
            );
        }
        let evidence_count = if query.trim().is_empty() {
            evidence.len().to_string()
        } else {
            format!("{} of {}", shown_count, evidence.len())
        };
        let evidence = div()
            .flex()
            .flex_col()
            .mt_3()
            .pt_2()
            .border_t_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .id("evidence-toggle")
                    .px_2()
                    .py_1()
                    .flex()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .hover(|s| s.text_color(rgb(TEXT)))
                    .child(if self.evidence_open { "▾" } else { "▸" })
                    .child(format!("EVIDENCE · {evidence_count}"))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.evidence_open = !v.evidence_open;
                        cx.notify();
                    })),
            )
            .when(self.evidence_open, |d| {
                d.child(list).when(evidence.is_empty(), |d| {
                    d.child(
                        text("Bug reports and manual checks recorded as Evidence only.")
                            .px_2()
                            .py_1()
                            .text_xs()
                            .text_color(rgb(MUTED)),
                    )
                })
            });
        div()
            .w(px(SIDEBAR_W))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(text("Features").text_sm().font_weight(FontWeight::SEMIBOLD))
                            .child(
                                div()
                                    .id("sessions-refresh")
                                    .px_1()
                                    .text_sm()
                                    .text_color(rgb(MUTED))
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(rgb(TEXT)))
                                    .child("↻")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.refresh_sessions();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(TextField::new(&self.session_search)),
            )
            .child(
                div()
                    .id("library")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .p_2()
                    .child(self.features_tree(&query, cx))
                    .child(evidence),
            )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn date_label_formats_day_month_time() {
        assert_eq!(super::date_label(0), "—");
        assert_eq!(super::format_tm(9, 11, 22, 5), "9 Des 22:05");
        assert_eq!(super::format_tm(29, 1, 0, 0), "29 Feb 00:00");
        // Any real timestamp gives a day, an Indonesian month and a time.
        let label = super::date_label(1_796_825_100_000);
        assert!(label.contains("Des") && label.contains(':'), "{label}");
    }
}
