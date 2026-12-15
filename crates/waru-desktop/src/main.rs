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
    let mut results = Vec::new();
    for index in 0..scenario.steps.len() {
        let r = runner.run_step(index);
        let mark = if r.outcome == Outcome::Passed {
            "✓"
        } else {
            "✗"
        };
        println!(
            "{mark} {}. {} — {} ({:.1}s)",
            r.index,
            r.sentence,
            r.detail,
            r.duration_ms as f64 / 1000.
        );
        let failed = r.outcome != Outcome::Passed;
        results.push(r);
        if failed {
            break;
        }
    }
    let path = directory.join(format!("replay-{started}.json"));
    std::fs::write(&path, report_json(&scenario, &serial, started, &results))
        .map_err(|e| waru_core::InspectError::new("replay", e.to_string()))?;
    let passed = results.len() == scenario.steps.len()
        && results.iter().all(|r| r.outcome == Outcome::Passed);
    println!(
        "{} · {}/{} langkah · {}",
        if passed { "PASSED" } else { "FAILED" },
        results
            .iter()
            .filter(|r| r.outcome == Outcome::Passed)
            .count(),
        scenario.steps.len(),
        path.display()
    );
    Ok(passed)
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
