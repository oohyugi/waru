mod assets;
mod devices;
mod inspector;
use gpui::*;
use waru_android::AdbInspector;
use waru_core::{Cancellation, DeviceInspector, RequestId, capture};

actions!(waru, [Quit]);

fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.iter().any(|a| a == "--probe-live") {
        let serial = args.get(2).map(String::as_str).unwrap_or("emulator-5554");
        let result = if waru_ios::is_ios(serial) {
            probe_ios_live(serial)
        } else {
            waru_android::emulator::probe_live(&AdbInspector::discover(), serial)
        };
        if let Err(e) = result {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--rebuild-scenario") {
        let Some(dir) = args.get(i + 1) else {
            eprintln!("usage: waru --rebuild-scenario <recording folder>");
            std::process::exit(2);
        };
        match waru_core::scenario::Scenario::rebuild_dir(std::path::Path::new(dir)) {
            Ok(scenario) => print!("{}", scenario.gherkin()),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("run") {
        std::process::exit(run_cli(&args[2..]));
    }
    if let Some(i) = args.iter().position(|a| a == "--replay") {
        let Some(dir) = args.get(i + 1) else {
            eprintln!("usage: waru --replay <recording folder> [serial]");
            std::process::exit(2);
        };
        match replay(std::path::Path::new(dir), args.get(i + 2).cloned()) {
            Ok(true) => {}
            Ok(false) => std::process::exit(1),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
        return;
    }
    if args.iter().any(|a| a == "--projects") {
        match workspace() {
            Ok(ws) => print_projects(&ws),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if args.iter().any(|a| a == "--probe") {
        if let Err(error) = probe(args.get(2).cloned()) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let ios_smoke = args.iter().position(|a| a == "--smoke-ios").map(|i| {
        args.get(i + 1)
            .cloned()
            .expect("usage: waru --smoke-ios ios:<UDID>")
    });
    let live_smoke = ios_smoke.is_some() || args.iter().any(|a| a == "--smoke-live");
    let emulator_smoke = args.iter().any(|a| a == "--smoke-emulators");
    let smoke = emulator_smoke || args.iter().any(|a| a == "--smoke-test");
    // The bundled fixture only backs the device-free UI smoke test.
    let demo = smoke;
    // The smoke test must not create projects or touch the user's config.
    let workspace = if smoke {
        None
    } else if live_smoke {
        // The live smoke writes features and recordings: keep them out of the
        // user's projects, in a throwaway workspace.
        let base = std::env::temp_dir().join(format!("waru-live-smoke-{}", std::process::id()));
        waru_core::project::Workspace::bootstrap(&base.join("config"), &base, &base.join("project"))
            .map(Some)
            .unwrap_or_else(|e| panic!("live smoke workspace: {e}"))
    } else {
        workspace()
            .inspect_err(|e| eprintln!("Projects unavailable, saving to ./recordings: {e}"))
            .ok()
    };
    let title = match workspace.as_ref().and_then(|w| w.active.as_ref()) {
        Some(project) => format!("waru. — {}", project.name()),
        None => "waru. — QA Automation".into(),
    };
    Application::new()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            gpui_component::Theme::change(gpui_component::ThemeMode::Dark, None, cx);
            inspector::theme::apply(cx);
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
            cx.on_action(|_: &Quit, cx| cx.quit());
            let bounds = Bounds::centered(None, size(px(1320.), px(850.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(1080.), px(650.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(title.into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    let view = cx.new(|cx| {
                        inspector::Inspector::new(
                            AdbInspector::discover(),
                            demo,
                            workspace,
                            window,
                            cx,
                        )
                    });
                    if emulator_smoke {
                        view.update(cx, |view, cx| view.smoke_emulators(window, cx));
                    } else if smoke {
                        view.update(cx, |view, cx| view.smoke_test(window, cx));
                    }
                    if live_smoke {
                        view.update(cx, |view, cx| {
                            view.smoke_live(ios_smoke.clone(), window, cx)
                        });
                    }
                    cx.new(|cx| gpui_component::Root::new(view, window, cx))
                },
            )
            .expect("Cannot open waru. window");
            cx.on_window_closed(|cx| cx.quit()).detach();
            cx.activate(true);
        });
}
/// Project registry, made on first run (see `Workspace::bootstrap`).
fn workspace() -> waru_core::Result<waru_core::project::Workspace> {
    use waru_core::project;
    let cwd = std::env::current_dir()
        .map_err(|e| waru_core::InspectError::new("project", e.to_string()))?;
    project::Workspace::bootstrap(
        &project::config_dir(),
        &cwd,
        &project::default_project_root(),
    )
}
fn print_projects(ws: &waru_core::project::Workspace) {
    println!("Config: {}", ws.config_dir.display());
    for (root, project) in ws.registry.projects() {
        let mark = if ws.registry.active.as_ref() == Some(&root) {
            "*"
        } else {
            " "
        };
        match project {
            Ok(p) => println!("{mark} {} — {}", p.name(), root.display()),
            Err(e) => println!("{mark} (unavailable) {} — {e}", root.display()),
        }
    }
}
fn ready_device(driver: &dyn DeviceInspector, serial: Option<String>) -> waru_core::Result<String> {
    let devices = driver.list_devices(&Cancellation::default())?;
    serial
        .or_else(|| {
            devices
                .iter()
                .find(|d| d.state == waru_core::ConnectionState::Ready)
                .map(|d| d.serial.clone())
        })
        .ok_or_else(|| waru_core::InspectError::new("device", "No ready device"))
}
/// Headless replay of a saved recording's scenario; true when every step passed.
fn replay(directory: &std::path::Path, serial: Option<String>) -> waru_core::Result<bool> {
    use waru_core::replay::{Outcome, Runner, report_json};
    let scenario = waru_core::scenario::Scenario::load_dir(directory)?;
    let devices = devices::Devices::new(AdbInspector::discover());
    let serial = ready_device(&devices, serial)?;
    let cancel = Cancellation::default();
    devices.stop_other_targets(Some(&serial), &cancel)?;
    let driver = devices.app_driver(&serial);
    let runner = Runner::new(driver.as_ref(), &scenario, &cancel);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    println!("Scenario: {} ({serial})", scenario.title);
    let results = run_steps(&runner, "");
    let path = directory.join(format!("replay-{started}.json"));
    std::fs::write(&path, report_json(&scenario, &serial, started, &results))
        .map_err(|e| waru_core::InspectError::new("replay", e.to_string()))?;
    let passed = results.len() == scenario.steps.len()
        && results.iter().all(|r| r.outcome == Outcome::Passed);
    println!(
        "{} · {}/{} langkah · {}",
        verdict(passed),
        results
            .iter()
            .filter(|r| r.outcome == Outcome::Passed)
            .count(),
        scenario.steps.len(),
        path.display()
    );
    Ok(passed)
}
const GREEN: &str = "32";
const RED: &str = "31";
const BOLD: &str = "1";
/// `text` in an ANSI colour when the output is a terminal and `NO_COLOR` is
/// unset; as it is otherwise (a CI log, a file).
fn paint(code: &str, text: &str) -> String {
    use std::io::IsTerminal;
    static COLOR: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = *COLOR.get_or_init(|| {
        std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
    });
    if on {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}
/// Whether the output is a terminal (not a CI log or a file).
fn terminal() -> bool {
    use std::io::IsTerminal;
    static TERMINAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TERMINAL.get_or_init(|| std::io::stdout().is_terminal())
}
/// Runs `step`, showing `⏳ n. sentence (12s)` on one line meanwhile, so a
/// step that waits for an element does not look stuck; the line is cleared
/// when it ends. Only for a terminal.
fn with_timer<T>(indent: &str, number: usize, sentence: &str, step: impl FnOnce() -> T) -> T {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    // Kept on one line: a wrapped line cannot be redrawn in place.
    let shown: String = if sentence.chars().count() > 72 {
        sentence.chars().take(71).chain(['…']).collect()
    } else {
        sentence.to_string()
    };
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let started = std::time::Instant::now();
            while !done.load(Ordering::Relaxed) {
                let seconds = started.elapsed().as_secs();
                print!(
                    "\r\x1b[2K{indent}⏳ {number}. {shown} {}",
                    paint("2", &format!("({seconds}s)"))
                );
                let _ = std::io::stdout().flush();
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            print!("\r\x1b[2K");
            let _ = std::io::stdout().flush();
        });
        let result = step();
        done.store(true, Ordering::Relaxed);
        result
    })
}
/// `PASSED` in bold green, or `FAILED` in bold red.
fn verdict(passed: bool) -> String {
    if passed {
        paint("1;32", "PASSED")
    } else {
        paint("1;31", "FAILED")
    }
}
/// Runs the scenario's steps in order, printing each; stops at the first
/// step that does not pass.
fn run_steps(
    runner: &waru_core::replay::Runner,
    indent: &str,
) -> Vec<waru_core::replay::StepResult> {
    use waru_core::replay::{Outcome, step_line};
    let mut results = Vec::new();
    for index in 0..runner.scenario.steps.len() {
        let r = if terminal() {
            with_timer(
                indent,
                index + 1,
                &runner.scenario.steps[index].sentence(),
                || runner.run_step(index),
            )
        } else {
            runner.run_step(index)
        };
        let line = step_line(&r);
        let line = match line.split_once(' ') {
            Some((mark, rest)) if r.outcome == Outcome::Passed => {
                format!("{} {rest}", paint(GREEN, mark))
            }
            Some((mark, rest)) => format!("{} {}", paint(RED, mark), paint(RED, rest)),
            None => line,
        };
        println!("{indent}{line}");
        let failed = r.outcome != Outcome::Passed;
        results.push(r);
        if failed {
            break;
        }
    }
    results
}

const RUN_USAGE: &str =
    "usage: waru run [<project folder>] [--feature <slug>] [--tags <expression>]
                [--platform android|ios] [--device <serial>] [--junit <file.xml>]

Runs the project's scenarios (each row of an outline) on one device, saves
each result in the project's runs/, and exits 0 when all passed, 1 when one
failed, 2 when nothing could run.

  <project folder>  default: the active project
  --feature         one feature, by file name without .feature (login-user)
  --tags            e.g. \"@smoke and not @wip\"; tags above Feature, Rule
                    and Examples count for the scenarios below them
  --platform        pick a ready device of this platform
  --device          an adb serial or ios:<UDID>; default: the first ready one
  --junit           also write a JUnit XML report, for CI

Other booted emulators and simulators are shut down first, as in the app.";

/// `waru run …`; returns the exit code.
fn run_cli(args: &[String]) -> i32 {
    match run_project(args) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(message) => {
            eprintln!("{message}");
            2
        }
    }
}
fn run_project(args: &[String]) -> Result<bool, String> {
    use waru_core::{
        feature::{Platform, RunFilter},
        project::Project,
        replay::{JunitCase, Outcome, Runner, junit_xml, report_json},
        tags::TagExpr,
    };
    let (mut root, mut feature, mut tags, mut platform, mut device, mut junit) =
        (None, None, None, None, None, None);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value\n\n{RUN_USAGE}"))
        };
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{RUN_USAGE}");
                std::process::exit(0);
            }
            "--feature" => feature = Some(value("--feature")?),
            "--tags" => {
                let text = value("--tags")?;
                tags = Some(TagExpr::parse(&text).map_err(|e| format!("--tags: {}", e.message))?);
            }
            "--platform" => {
                platform = Some(match value("--platform")?.to_ascii_lowercase().as_str() {
                    "android" => Platform::Android,
                    "ios" => Platform::Ios,
                    other => return Err(format!("--platform: {other} is not android or ios")),
                })
            }
            "--device" => device = Some(value("--device")?),
            "--junit" => junit = Some(std::path::PathBuf::from(value("--junit")?)),
            other if other.starts_with('-') => {
                return Err(format!("Unknown option {other}\n\n{RUN_USAGE}"));
            }
            other if root.is_none() => root = Some(std::path::PathBuf::from(other)),
            other => return Err(format!("Unexpected {other}\n\n{RUN_USAGE}")),
        }
    }
    let project = match root {
        Some(root) => Project::open(&root).map_err(|e| e.to_string())?,
        None => workspace()
            .map_err(|e| e.to_string())?
            .active
            .ok_or("No active project: pass the project folder")?,
    };
    let devices = devices::Devices::new(AdbInspector::discover());
    let cancel = Cancellation::default();
    let serial = match device {
        Some(serial) => serial,
        None => devices
            .list_devices(&cancel)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|d| d.state == waru_core::ConnectionState::Ready)
            .map(|d| d.serial)
            .find(|s| platform.is_none_or(|p| devices::Devices::platform(s) == p))
            .ok_or("No ready device (of that platform): start an emulator or simulator")?,
    };
    let on = devices::Devices::platform(&serial);
    if platform.is_some_and(|p| p != on) {
        return Err(format!(
            "{serial} is not an {} device",
            platform.unwrap().label()
        ));
    }
    let planned = project.plan_run(&RunFilter {
        platform: on,
        feature: feature.clone(),
        tags,
    });
    if planned.is_empty() {
        return Err(format!(
            "No scenario with steps matches on {}{}",
            on.label(),
            feature
                .map(|f| format!(" in feature {f}"))
                .unwrap_or_default()
        ));
    }
    devices
        .stop_other_targets(Some(&serial), &cancel)
        .map_err(|e| e.to_string())?;
    let driver = devices.app_driver(&serial);
    println!(
        "{} · {} scenario run(s) on {serial} ({})",
        project.name(),
        planned.len(),
        on.label()
    );
    let mut cases = vec![];
    for run in &planned {
        println!(
            "\n{}",
            paint(BOLD, &format!("{} › {}", run.feature_title, run.title))
        );
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let runner = Runner::new(driver.as_ref(), &run.scenario, &cancel);
        let results = run_steps(&runner, "  ");
        let passed = results.len() == run.scenario.steps.len()
            && results.iter().all(|r| r.outcome == Outcome::Passed);
        let report = report_json(&run.scenario, &serial, started, &results);
        if let Err(e) = project.record_run(&run.id, run.row.as_deref(), on, started, &report) {
            eprintln!("  result not saved: {e}");
        }
        cases.push(JunitCase {
            feature: run.feature_title.clone(),
            name: run.title.clone(),
            seconds: results.iter().map(|r| r.duration_ms).sum::<u64>() as f64 / 1000.,
            failure: (!passed).then(|| {
                results
                    .iter()
                    .find(|r| r.outcome != Outcome::Passed)
                    .map(|r| format!("step {}: {} — {}", r.index, r.sentence, r.detail))
                    .unwrap_or_else(|| "stopped before its last step".into())
            }),
            log: results.iter().map(waru_core::replay::step_line).collect(),
        });
    }
    let failed: Vec<&JunitCase> = cases.iter().filter(|c| c.failure.is_some()).collect();
    println!(
        "\n{} · {} passed, {} failed of {}",
        verdict(failed.is_empty()),
        paint(GREEN, &(cases.len() - failed.len()).to_string()),
        if failed.is_empty() {
            "0".to_string()
        } else {
            paint(RED, &failed.len().to_string())
        },
        cases.len()
    );
    for case in &failed {
        println!("  {} {} › {}", paint(RED, "✗"), case.feature, case.name);
    }
    if let Some(path) = junit {
        std::fs::write(&path, junit_xml(&cases))
            .map_err(|e| format!("JUnit report not written to {}: {e}", path.display()))?;
        println!("JUnit report: {}", path.display());
    }
    Ok(failed.is_empty())
}
fn probe(serial: Option<String>) -> waru_core::Result<()> {
    let driver = devices::Devices::new(AdbInspector::discover());
    let cancel = Cancellation::default();
    let devices = driver.list_devices(&cancel)?;
    println!("Devices: {}", devices.len());
    let serial = serial
        .or_else(|| {
            devices
                .iter()
                .find(|d| d.state == waru_core::ConnectionState::Ready)
                .map(|d| d.serial.clone())
        })
        .ok_or_else(|| waru_core::InspectError::new("device", "No ready device"))?;
    let result = capture(
        &driver,
        RequestId {
            serial,
            generation: 1,
        },
        &cancel,
    );
    println!(
        "Capture finished after {:.2}s",
        result.duration.as_secs_f32()
    );
    let tree = result.hierarchy.as_ref().map_err(Clone::clone)?;
    let image = result.screenshot.as_ref().map_err(Clone::clone)?;
    println!(
        "Screenshot: {} × {} pixels",
        image.value.width, image.value.height
    );
    println!(
        "Hierarchy: {} nodes, rotation {:?}",
        tree.value.nodes.len(),
        tree.value.rotation
    );
    println!(
        "Nodes with resource ID: {}",
        tree.value
            .nodes
            .iter()
            .filter(|n| !n.attr("resource-id").is_empty())
            .count()
    );
    println!(
        "Nodes with text/content description: {}",
        tree.value
            .nodes
            .iter()
            .filter(|n| !n.attr("text").is_empty() || !n.attr("content-desc").is_empty())
            .count()
    );
    println!(
        "Mapping available (portrait): {}",
        result.mapping_available()
    );
    println!("Capture duration: {:.2}s", result.duration.as_secs_f32());
    Ok(())
}

fn probe_ios_live(serial: &str) -> waru_core::Result<()> {
    use std::time::{Duration, Instant};
    let live = waru_ios::IosInspector::discover().start_live(serial)?;
    let started = Instant::now();
    let seconds = std::env::var("WARU_PROBE_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(5)
        .clamp(1, 3600);
    let result = loop {
        {
            let state = live.state.lock().unwrap();
            if let Some(error) = &state.error {
                break Err(waru_core::InspectError::new("stream", error.clone()));
            }
            if started.elapsed() >= Duration::from_secs(seconds)
                && let Some(frame) = &state.frame
            {
                println!(
                    "iOS Live {}x{} → {}x{}, {} frames in {:.1}s",
                    frame.width,
                    frame.height,
                    frame.native_width,
                    frame.native_height,
                    state.frames_received,
                    started.elapsed().as_secs_f32()
                );
                break Ok(());
            }
        }
        if started.elapsed() > Duration::from_secs(seconds + 35) {
            break Err(waru_core::InspectError::new("timeout", "No iOS live frame"));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    live.stop();
    result
}
