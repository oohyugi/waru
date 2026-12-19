//! Run: replays a feature scenario (or an Evidence recording's scenario) on the device, step by step.
use super::*;
use std::fs;
use waru_core::{
    feature::FeatureFile,
    replay::{Outcome, Runner, StepResult, report_json},
    scenario::Scenario,
};

/// Where a run's report is saved: next to an Evidence recording, or in the
/// project's `runs/` for a feature scenario.
enum RunSave {
    Dir(PathBuf),
    Feature(core::project::Project, String),
}

/// "Run all" of a feature: scenario ids still to run, and the tally so far.
pub(super) struct RunAll {
    pub path: PathBuf,
    pub title: String,
    pub queue: std::collections::VecDeque<String>,
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub stopped: bool,
}
impl RunAll {
    pub fn done(&self) -> usize {
        self.passed + self.failed
    }
}

pub(super) struct ReplayRun {
    pub title: String,
    pub steps: Vec<(String, Option<StepResult>)>,
    /// How many of `steps` come from the feature's `Background:`.
    pub background: usize,
    pub current: Option<usize>,
    pub running: bool,
    pub cancel: Cancellation,
    pub summary: String,
}

impl Inspector {
    pub(super) fn replay_running(&self) -> bool {
        self.replay.as_ref().is_some_and(|r| r.running)
    }
    pub(super) fn can_run_scenario(&self) -> bool {
        !self.demo
            && self.serial.is_some()
            && self.install_job.is_none()
            && self.target_switch.is_none()
            && self.simulators.job.is_none()
            && self.emulators.job.is_none()
            && self.recording.is_none()
            && !self.saving
            && !self.replay_running()
            && self.run_target_ready()
    }
    /// The scenario must target the selected device's platform.
    fn run_target_ready(&self) -> bool {
        match &self.selected_scenario {
            Some((path, id)) => self
                .features
                .iter()
                .find(|f| f.path == *path)
                .and_then(|f| f.scenarios.iter().find(|s| s.id == *id))
                .is_some_and(|s| !s.is_draft() && s.on(self.platform()).is_some()),
            None => self
                .last_output
                .as_ref()
                .is_some_and(|d| Scenario::feature_path(d).is_file()),
        }
    }
    pub(super) fn stop_scenario(&mut self) {
        if let Some(run) = &self.replay {
            run.cancel.cancel();
        }
        // Stop run also ends Run all: the rest is not started.
        if let Some(all) = &mut self.run_all {
            all.stopped = true;
            all.queue.clear();
        }
    }
    /// Runs every scenario of the feature at `path` that has steps and runs on
    /// the selected device's platform, in file order.
    pub(super) fn run_feature(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let blocked = if self.demo || self.serial.is_none() {
            Some("Connect a device first.")
        } else if self.recording.is_some() || self.saving || self.replay_running() {
            Some("Finish the recording or run first.")
        } else if self.scenario_dirty(cx) {
            self.panel_tab = 2;
            Some("Save or revert the scenario changes first.")
        } else {
            None
        };
        if let Some(reason) = blocked {
            self.status = reason.into();
            cx.notify();
            return;
        }
        let Some(feature) = self.features.iter().find(|f| f.path == path) else {
            return;
        };
        let queue: std::collections::VecDeque<String> = feature
            .scenarios
            .iter()
            .filter(|s| !s.is_draft() && s.on(self.platform()).is_some())
            .map(|s| s.id.clone())
            .collect();
        if queue.is_empty() {
            self.status = format!(
                "“{}” has no scenario with steps to run on the selected platform.",
                feature.title
            );
            cx.notify();
            return;
        }
        self.run_all = Some(RunAll {
            path: path.to_path_buf(),
            title: feature.title.clone(),
            total: queue.len(),
            queue,
            passed: 0,
            failed: 0,
            stopped: false,
        });
        self.feature_open.insert(path.to_path_buf());
        self.run_next(cx);
    }
    /// Starts the next queued scenario of Run all, or reports the tally.
    fn run_next(&mut self, cx: &mut Context<Self>) {
        while let Some(all) = &mut self.run_all {
            let Some(id) = all.queue.pop_front() else {
                let all = self.run_all.take().unwrap();
                self.status = format!(
                    "Run all “{}” {} · {} passed, {} failed of {}",
                    all.title,
                    if all.stopped { "stopped" } else { "finished" },
                    all.passed,
                    all.failed,
                    all.total
                );
                cx.notify();
                return;
            };
            let path = all.path.clone();
            self.pick_later(&path, id);
            self.scenario_reload = true;
            self.run_scenario(cx);
            if self.replay_running() {
                return;
            }
            // Could not start (file changed, no steps): counts as failed.
            if let Some(all) = &mut self.run_all {
                all.failed += 1;
            }
        }
    }
    pub(super) fn run_scenario(&mut self, cx: &mut Context<Self>) {
        if !self.can_run_scenario() {
            return;
        }
        if self.scenario_dirty(cx) {
            self.panel_tab = 2;
            self.status = "Save or revert the scenario changes before running it.".into();
            cx.notify();
            return;
        }
        let Some(serial) = self.serial.clone() else {
            return;
        };
        // What to run, and where its result goes.
        let loaded = match (&self.selected_scenario, self.active_project()) {
            (Some((path, id)), Some(project)) => FeatureFile::load(path).and_then(|f| {
                f.runnable(id)
                    .map(|s| (s, RunSave::Feature(project.clone(), id.clone())))
                    .ok_or_else(|| {
                        core::InspectError::new("replay", "Scenario has no steps to run")
                    })
            }),
            (Some(_), None) => Err(core::InspectError::new("replay", "No project is open")),
            (None, _) => match self.last_output.clone() {
                Some(directory) => {
                    Scenario::load_dir(&directory).map(|s| (s, RunSave::Dir(directory)))
                }
                None => return,
            },
        };
        let (scenario, save) = match loaded {
            Ok((s, save)) => (Arc::new(s), save),
            Err(e) => {
                self.status = e.to_string();
                cx.notify();
                return;
            }
        };
        let cancel = Cancellation::default();
        self.replay = Some(ReplayRun {
            title: scenario.title.clone(),
            steps: scenario
                .steps
                .iter()
                .map(|s| (s.sentence(), None))
                .collect(),
            background: scenario.background,
            current: None,
            running: true,
            cancel: cancel.clone(),
            summary: String::new(),
        });
        self.panel_tab = 2;
        self.status = format!("Running scenario \"{}\"…", scenario.title);
        cx.notify();
        let platform = self.platform();
        let driver = self.driver.app_driver(&serial);
        let devices = self.driver.clone();
        let started_unix_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        cx.spawn(async move |this, cx| {
            let mut results = Vec::new();
            for index in 0..scenario.steps.len() {
                let _ = this.update(cx, |view, cx| {
                    if let Some(run) = &mut view.replay {
                        run.current = Some(index);
                    }
                    cx.notify();
                });
                let (driver, scenario_ref, step_cancel) =
                    (driver.clone(), scenario.clone(), cancel.clone());
                let preflight = (devices.clone(), serial.clone());
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        if index == 0
                            && let Err(error) = preflight
                                .0
                                .stop_other_targets(Some(&preflight.1), &step_cancel)
                        {
                            return StepResult {
                                index: 1,
                                sentence: scenario_ref.steps[0].sentence(),
                                outcome: Outcome::Failed,
                                detail: format!("Target preparation failed: {error}"),
                                duration_ms: 0,
                                popups: vec![],
                            };
                        }
                        Runner::new(driver.as_ref(), &scenario_ref, &step_cancel).run_step(index)
                    })
                    .await;
                let stop = result.outcome != Outcome::Passed || cancel.is_cancelled();
                results.push(result.clone());
                let _ = this.update(cx, |view, cx| {
                    if let Some(run) = &mut view.replay {
                        run.steps[index].1 = Some(result);
                    }
                    cx.notify();
                });
                if stop {
                    break;
                }
            }
            let passed = results.len() == scenario.steps.len()
                && results.iter().all(|r| r.outcome == Outcome::Passed);
            let report = report_json(&scenario, &serial, started_unix_ms, &results);
            let saved: Result<PathBuf, String> = match save {
                RunSave::Dir(directory) => {
                    let path = directory.join(format!("replay-{started_unix_ms}.json"));
                    fs::write(&path, report)
                        .map(|()| path)
                        .map_err(|e| e.to_string())
                }
                RunSave::Feature(project, id) => project
                    .record_run(&id, platform, started_unix_ms, &report)
                    .map_err(|e| e.to_string()),
            };
            let _ = this.update(cx, |view, cx| {
                if let Some(run) = &mut view.replay {
                    run.running = false;
                    run.current = None;
                    let done = run.steps.iter().filter(|s| s.1.is_some()).count();
                    run.summary = if passed {
                        format!("PASSED · {done}/{} steps", run.steps.len())
                    } else if cancel.is_cancelled() {
                        format!("STOPPED · {done}/{} steps run", run.steps.len())
                    } else {
                        format!("FAILED at step {done} of {}", run.steps.len())
                    };
                    view.status = match saved {
                        Ok(path) => format!(
                            "Scenario {} · result saved to {}",
                            run.summary,
                            path.display()
                        ),
                        Err(e) => format!("Scenario {} · result not saved: {e}", run.summary),
                    };
                }
                view.refresh_sessions();
                if let Some(all) = &mut view.run_all {
                    if passed {
                        all.passed += 1;
                    } else {
                        all.failed += 1;
                    }
                    if cancel.is_cancelled() {
                        all.stopped = true;
                        all.queue.clear();
                    }
                    view.run_next(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// Step list with live status, shown above the scenario text.
    pub(super) fn replay_panel(&self) -> Option<Div> {
        let run = self.replay.as_ref()?;
        let mut list = div()
            .flex()
            .flex_col()
            .gap_1()
            .pb_3()
            .mb_3()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                text(if run.running {
                    format!("RUNNING · {}", run.title)
                } else {
                    format!("{} · {}", run.summary, run.title)
                })
                .text_color(rgb(if run.summary.starts_with("PASSED") {
                    PASS
                } else if run.running {
                    TEXT
                } else {
                    FAIL
                })),
            );
        let lang = self.lang();
        for (index, (sentence, result)) in run.steps.iter().enumerate() {
            // Run steps are kept in English; shown in the chosen language.
            let sentence = &waru_core::scenario::translate_step(sentence, lang);
            let (mark, color) = match result.as_ref().map(|r| &r.outcome) {
                Some(Outcome::Passed) => ("✓", PASS),
                Some(_) => ("✗", FAIL),
                None if run.current == Some(index) => ("▶", TEXT),
                None => ("·", MUTED),
            };
            let mut row = div()
                .flex()
                .flex_col()
                .child(text(format!("{mark} {}. {sentence}", index + 1)).text_color(rgb(color)));
            if let Some(r) = result {
                row = row.child(
                    text(format!(
                        "   {} · {:.1}s",
                        r.detail,
                        r.duration_ms as f64 / 1000.
                    ))
                    .text_color(rgb(MUTED)),
                );
            }
            list = list.child(row);
        }
        Some(list)
    }
}
