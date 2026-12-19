//! `waru`: runs a waru. project's scenarios from a terminal or CI, without the
//! desktop app (and without its UI toolkit).
use waru_core::{Cancellation, DeviceInspector};
use waru_devices::Devices;

const USAGE: &str = "waru: run waru. scenarios from a terminal or CI

usage: waru <command> [options]

commands:
  check [<project>]           check the features without a device (waru check --help)
  run [<project>] …           run a project's scenarios (waru run --help)
  devices                     devices, AVDs and simulators --device and --boot take
  replay <recording> [serial] run the scenario of one recording folder
  rebuild <recording>         print scenario.feature rebuilt from session.json
  projects                    list the projects the desktop app knows

Exit code: 0 passed, 1 failed, 2 nothing could run.
The desktop app is waru-desktop (waru.app).";

fn main() {
    // Stop quietly when the reader goes away (`waru run … | head`), as other
    // command line tools do, instead of panicking on the next print.
    // SAFETY: restores the default action before any thread starts.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("run") => run_cli(&args[1..]),
        Some("check") => check_cli(&args[1..]),
        Some("devices") => devices_cli(),
        Some("replay") => replay_cli(&args[1..]),
        Some("rebuild") => rebuild_cli(&args[1..]),
        Some("projects") => projects_cli(),
        Some("-h" | "--help" | "help") => {
            println!("{USAGE}");
            0
        }
        Some(other) => {
            eprintln!("Unknown command {other}\n\n{USAGE}");
            2
        }
        None => {
            eprintln!("{USAGE}");
            2
        }
    };
    std::process::exit(code);
}

fn replay_cli(args: &[String]) -> i32 {
    let Some(dir) = args.first() else {
        eprintln!("usage: waru replay <recording folder> [serial]");
        return 2;
    };
    match replay(std::path::Path::new(dir), args.get(1).cloned()) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}
fn rebuild_cli(args: &[String]) -> i32 {
    let Some(dir) = args.first() else {
        eprintln!("usage: waru rebuild <recording folder>");
        return 2;
    };
    match waru_core::scenario::Scenario::rebuild_dir(std::path::Path::new(dir)) {
        Ok(scenario) => {
            print!("{}", scenario.gherkin());
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
fn projects_cli() -> i32 {
    match waru_core::project::Workspace::open_default() {
        Ok(ws) => {
            print_projects(&ws);
            0
        }
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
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
    let devices = Devices::discover();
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
const YELLOW: &str = "33";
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
    "usage: waru run [<project folder>] [--feature <slug>] [--scenario <title|id>] [--row <n|name>]
                [--tags <expression>] [--platform android|ios] [--device <serial> | --boot <name>]
                [--install <app or apk>]... [--keep-others] [--junit <file.xml>] [--html <file.html>]

Checks the project, then runs its scenarios (each row of an outline) on one
device, saves each result in the project's runs/, and exits 0 when all
passed, 1 when one failed (or the check found errors), 2 when nothing could
run.

  <project folder>  default: the active project
  --feature         one feature, by file name without .feature (login-user)
  --scenario        one scenario, by title (an outline's as written, with
                    <column>) or by id (b11d3935)
  --row             one row of an outline: its number among the outline's
                    rows (2), its heading (\"General #2\") or its key
  --tags            e.g. \"@smoke and not @wip\"; tags above Feature, Rule
                    and Examples count for the scenarios below them
  --platform        pick a ready device of this platform
  --device          an adb serial or ios:<UDID>; default: the first ready one
  --boot            start this AVD or simulator (by name, as `waru devices`
                    lists it) and stop it again at the end if waru started it
  --install         install an iOS Simulator .app or an Android .apk first;
                    may be given more than once
  --keep-others     leave other emulators and simulators running (by default
                    they are shut down first, as in the app)
  --junit           also write a JUnit XML report, for CI
  --html            also write a report to open in a browser: one file, with
                    each step and the screen of each failed step";

const CHECK_USAGE: &str = "usage: waru check [<project folder>] [--feature <slug>]

Checks every feature of the project without a device: sentences the runner
does not know, Examples tables, files that do not parse. Prints
file:line: error|warning: message, and exits 1 when there is an error.";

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

/// The project in `root`, or the desktop app's active one; a folder that is
/// not a project says so.
fn open_project(root: Option<std::path::PathBuf>) -> Result<waru_core::project::Project, String> {
    use waru_core::project::Project;
    match root {
        Some(root) => {
            if !root.join("waru.project.json").is_file() {
                return Err(format!(
                    "{} is not a waru. project folder (it has no waru.project.json). `waru projects` lists the projects the desktop app knows.",
                    root.display()
                ));
            }
            Project::open(&root).map_err(|e| e.to_string())
        }
        None => waru_core::project::Workspace::open_default()
            .map_err(|e| e.to_string())?
            .active
            .ok_or_else(|| "No active project: pass the project folder".to_string()),
    }
}

/// `--feature` names a feature of the project, or says which there are.
fn check_feature_name(
    features: &[waru_core::feature::FeatureSummary],
    slug: Option<&str>,
) -> Result<(), String> {
    let Some(slug) = slug else { return Ok(()) };
    if features.iter().any(|f| f.slug == slug) {
        return Ok(());
    }
    let names: Vec<&str> = features.iter().map(|f| f.slug.as_str()).collect();
    Err(if names.is_empty() {
        format!("There is no feature {slug}: this project has no features yet")
    } else {
        format!(
            "There is no feature {slug} (features/{slug}.feature); this project has: {}",
            names.join(", ")
        )
    })
}

/// Lint findings for `waru check` and before `waru run`.
struct Findings {
    lines: Vec<String>,
    errors: usize,
    warnings: usize,
    features: usize,
}
fn check_project(project: &waru_core::project::Project, feature: Option<&str>) -> Findings {
    use waru_core::scenario::Scenario;
    let mut found = Findings {
        lines: vec![],
        errors: 0,
        warnings: 0,
        features: 0,
    };
    let rel = |path: &std::path::Path| {
        path.strip_prefix(&project.root)
            .unwrap_or(path)
            .display()
            .to_string()
    };
    for f in project.features() {
        if feature.is_some_and(|slug| slug != f.slug) {
            continue;
        }
        found.features += 1;
        let file = rel(&f.path);
        if let Some(error) = &f.error {
            found.errors += 1;
            found
                .lines
                .push(format!("{file}: {}: {error}", paint(RED, "error")));
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f.path) else {
            continue;
        };
        for problem in Scenario::check_project_feature(&text) {
            let (kind, color) = if problem.is_warning() {
                found.warnings += 1;
                ("warning", YELLOW)
            } else {
                found.errors += 1;
                ("error", RED)
            };
            let at = if problem.line == 0 {
                file.clone()
            } else {
                format!("{file}:{}", problem.line)
            };
            let source = problem
                .line
                .checked_sub(1)
                .and_then(|i| text.lines().nth(i))
                .map(|l| format!("\n    {}", l.trim()))
                .unwrap_or_default();
            found.lines.push(format!(
                "{at}: {}: {}{source}",
                paint(color, kind),
                problem.message
            ));
        }
        for note in &f.notes {
            found.warnings += 1;
            found
                .lines
                .push(format!("{file}: {}: {note}", paint(YELLOW, "warning")));
        }
    }
    if feature.is_none() {
        // Run results and recordings are this computer's; in git they clash.
        let tracked = std::process::Command::new("git")
            .arg("-C")
            .arg(&project.root)
            .args(["ls-files", "--", "runs", "recordings"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false);
        if tracked {
            found.warnings += 1;
            found.lines.push(format!(
                "{}: {}: runs/ or recordings/ is committed to git; they are this computer's results (`git rm -r --cached runs recordings`, and list them in .gitignore)",
                project.root.display(),
                paint(YELLOW, "warning")
            ));
        }
    }
    found
}
fn findings_summary(found: &Findings) -> String {
    format!(
        "{} error{}, {} warning{} in {} feature{}",
        if found.errors > 0 {
            paint(RED, &found.errors.to_string())
        } else {
            "0".into()
        },
        if found.errors == 1 { "" } else { "s" },
        found.warnings,
        if found.warnings == 1 { "" } else { "s" },
        found.features,
        if found.features == 1 { "" } else { "s" },
    )
}

/// `waru check …`; returns the exit code.
fn check_cli(args: &[String]) -> i32 {
    let (mut root, mut feature) = (None, None);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{CHECK_USAGE}");
                return 0;
            }
            "--feature" => match rest.next() {
                Some(v) => feature = Some(v.clone()),
                None => {
                    eprintln!("--feature needs a value\n\n{CHECK_USAGE}");
                    return 2;
                }
            },
            other if other.starts_with('-') => {
                eprintln!("Unknown option {other}\n\n{CHECK_USAGE}");
                return 2;
            }
            other if root.is_none() => root = Some(std::path::PathBuf::from(other)),
            other => {
                eprintln!("Unexpected {other}\n\n{CHECK_USAGE}");
                return 2;
            }
        }
    }
    let project = match open_project(root) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    if let Err(e) = check_feature_name(&project.features(), feature.as_deref()) {
        eprintln!("{e}");
        return 2;
    }
    let found = check_project(&project, feature.as_deref());
    for line in &found.lines {
        println!("{line}");
    }
    println!(
        "{}{} · {}",
        if found.lines.is_empty() { "" } else { "\n" },
        verdict(found.errors == 0),
        findings_summary(&found)
    );
    if found.errors == 0 { 0 } else { 1 }
}

/// `waru devices`: what `--device` and `--boot` can name.
fn devices_cli() -> i32 {
    let devices = Devices::discover();
    let targets = devices.targets(&Cancellation::default());
    if targets.is_empty() {
        println!("No devices, AVDs or simulators found (Android SDK and Xcode missing?)");
        return 0;
    }
    for platform in [
        waru_core::feature::Platform::Android,
        waru_core::feature::Platform::Ios,
    ] {
        let of: Vec<_> = targets.iter().filter(|t| t.platform == platform).collect();
        if of.is_empty() {
            continue;
        }
        println!("{}", paint(BOLD, platform.label()));
        for t in of {
            let state = if t.running {
                paint(GREEN, "running")
            } else {
                "off    ".into()
            };
            let runtime = if t.runtime.is_empty() {
                String::new()
            } else {
                format!(" · {}", t.runtime)
            };
            let serial = t
                .serial
                .as_deref()
                .map(|s| format!("  {s}"))
                .unwrap_or_default();
            println!("  {state}  {:<9} {}{runtime}{serial}", t.kind, t.name);
        }
    }
    println!(
        "\n--device takes a running one's serial; --boot <name> starts an emulator or simulator by name."
    );
    0
}

/// The device's screen as a small JPEG (390 points wide), for the HTML report;
/// `None` when it cannot be taken.
fn failure_screen(devices: &Devices, serial: &str, cancel: &Cancellation) -> Option<Vec<u8>> {
    let shot = devices
        .screenshot(
            serial,
            cancel,
            std::time::Instant::now() + std::time::Duration::from_secs(15),
        )
        .ok()?;
    let image = image::RgbaImage::from_raw(shot.width, shot.height, shot.rgba)?;
    let width = shot.width.min(390);
    let height = (shot.height as u64 * width as u64 / shot.width.max(1) as u64) as u32;
    let small = image::imageops::thumbnail(&image, width, height.max(1));
    let rgb = image::DynamicImage::ImageRgba8(small).to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 72)
        .encode_image(&rgb)
        .ok()?;
    Some(jpeg)
}

/// Why a run found nothing: other platform, the tag filter, the row, drafts.
fn why_nothing(
    project: &waru_core::project::Project,
    filter: &waru_core::feature::RunFilter,
) -> String {
    use waru_core::feature::{Platform, RunFilter};
    let on = filter.platform;
    if let Some(other) = [Platform::Android, Platform::Ios]
        .into_iter()
        .filter(|p| *p != on)
        .find(|p| {
            !project
                .plan_run(&RunFilter {
                    platform: *p,
                    ..filter.clone()
                })
                .is_empty()
        })
    {
        return format!(
            "Nothing to run on {}: the scenarios asked for are tested on {} (see the feature's platforms). Use a {} device (--platform, --device or --boot).",
            on.label(),
            other.label(),
            other.label()
        );
    }
    if filter.tags.is_some() {
        let all = project.plan_run(&RunFilter {
            tags: None,
            ..filter.clone()
        });
        if !all.is_empty() {
            return format!(
                "The tag filter matches none of the {} scenario run(s) on {}.",
                all.len(),
                on.label()
            );
        }
    }
    if let Some(row) = &filter.row {
        let all = project.plan_run(&RunFilter {
            row: None,
            ..filter.clone()
        });
        let rows: Vec<String> = all
            .iter()
            .filter(|r| r.row.is_some())
            .enumerate()
            .map(|(i, r)| format!("{} {}", i + 1, r.title))
            .collect();
        return if rows.is_empty() {
            format!("--row {row}: the scenario asked for is not an outline with rows")
        } else {
            format!(
                "--row {row} matches no row; the rows are: {}",
                rows.join("; ")
            )
        };
    }
    format!(
        "No scenario with steps to run on {}: the scenarios asked for are drafts without steps.",
        on.label()
    )
}

fn run_project(args: &[String]) -> Result<bool, String> {
    use waru_core::{
        feature::{Platform, RunFilter},
        replay::{JunitCase, Outcome, Runner, junit_xml, report_json},
        tags::TagExpr,
    };
    let (mut root, mut feature, mut scenario, mut row, mut tags, mut platform) =
        (None, None, None, None, None, None);
    let (mut device, mut boot, mut junit, mut installs, mut keep_others) =
        (None, None, None, Vec::new(), false);
    let mut html: Option<std::path::PathBuf> = None;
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
            "--scenario" => scenario = Some(value("--scenario")?),
            "--row" => row = Some(value("--row")?),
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
            "--boot" => boot = Some(value("--boot")?),
            "--install" => installs.push(std::path::PathBuf::from(value("--install")?)),
            "--keep-others" => keep_others = true,
            "--junit" => junit = Some(std::path::PathBuf::from(value("--junit")?)),
            "--html" => html = Some(std::path::PathBuf::from(value("--html")?)),
            other if other.starts_with('-') => {
                return Err(format!("Unknown option {other}\n\n{RUN_USAGE}"));
            }
            other if root.is_none() => root = Some(std::path::PathBuf::from(other)),
            other => return Err(format!("Unexpected {other}\n\n{RUN_USAGE}")),
        }
    }
    if device.is_some() && boot.is_some() {
        return Err("Pass --device or --boot, not both".into());
    }
    if row.is_some() && scenario.is_none() {
        return Err("--row picks a row of one outline: pass --scenario too".into());
    }
    for path in &installs {
        if !path.exists() {
            return Err(format!("--install: {} does not exist", path.display()));
        }
    }
    let project = open_project(root)?;
    let features = project.features();
    check_feature_name(&features, feature.as_deref())?;
    if let Some(wanted) = &scenario {
        let probe = RunFilter {
            scenario: Some(wanted.clone()),
            ..RunFilter::on(Platform::Android)
        };
        let in_scope: Vec<&waru_core::feature::FeatureSummary> = features
            .iter()
            .filter(|f| feature.as_ref().is_none_or(|slug| *slug == f.slug))
            .collect();
        let known = in_scope.iter().any(|f| {
            waru_core::feature::FeatureFile::load(&f.path)
                .is_ok_and(|file| file.doc.scenarios.iter().any(|s| probe.picks_scenario(s)))
        });
        if !known {
            let titles: Vec<String> = in_scope
                .iter()
                .flat_map(|f| f.scenarios.iter().map(|s| format!("“{}”", s.title)))
                .collect();
            return Err(format!(
                "There is no scenario “{wanted}”{}; the scenarios are: {}",
                feature
                    .as_ref()
                    .map(|f| format!(" in feature {f}"))
                    .unwrap_or_default(),
                if titles.is_empty() {
                    "none yet".into()
                } else {
                    titles.join(", ")
                }
            ));
        }
    }
    // A sentence the runner does not know fails the run anyway: say so before
    // a device is touched.
    let found = check_project(&project, feature.as_deref());
    if found.errors > 0 {
        for line in &found.lines {
            println!("{line}");
        }
        println!(
            "\n{} · the check found {}; fix them (waru check lists them) before running",
            verdict(false),
            findings_summary(&found)
        );
        return Ok(false);
    }
    let devices = Devices::discover();
    let cancel = Cancellation::default();
    // Kept until the end: dropping it stops a target that --boot started.
    let mut booted = None;
    let serial = match (device, &boot) {
        (Some(serial), _) => serial,
        (None, Some(name)) => {
            println!("Booting {name}…");
            let b = devices
                .boot(name, keep_others, &cancel)
                .map_err(|e| e.message)?;
            println!(
                "{} {} ({}){}",
                paint(GREEN, "✓"),
                b.name,
                b.serial,
                if b.started { "" } else { " was already running" }
            );
            let serial = b.serial.clone();
            booted = Some(b);
            serial
        }
        (None, None) => devices
            .list_devices(&cancel)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|d| d.state == waru_core::ConnectionState::Ready)
            .map(|d| d.serial)
            .find(|s| platform.is_none_or(|p| Devices::platform(s) == p))
            .ok_or("No ready device (of that platform): start an emulator or simulator, or pass --boot <name> (waru devices lists them)")?,
    };
    let on = Devices::platform(&serial);
    if platform.is_some_and(|p| p != on) {
        return Err(format!(
            "{serial} is not an {} device",
            platform.unwrap().label()
        ));
    }
    let filter = RunFilter {
        platform: on,
        feature: feature.clone(),
        scenario,
        row,
        tags,
    };
    let planned = project.plan_run(&filter);
    if planned.is_empty() {
        return Err(why_nothing(&project, &filter));
    }
    if booted.is_none() && !keep_others {
        devices
            .stop_other_targets(Some(&serial), &cancel)
            .map_err(|e| e.to_string())?;
    }
    // Every app is checked first, so a wrong one installs none.
    for path in &installs {
        Devices::can_install(&serial, path).map_err(|e| e.message)?;
    }
    for path in &installs {
        let installed = devices
            .install(&serial, path, &cancel)
            .map_err(|e| e.message)?;
        println!("{} installed {installed}", paint(GREEN, "✓"));
    }
    let driver = devices.app_driver(&serial);
    println!(
        "{} · {} scenario run(s) on {serial} ({})",
        project.name(),
        planned.len(),
        on.label()
    );
    let device_label = match &booted {
        Some(b) => format!("{} ({serial})", b.name),
        None => serial.clone(),
    };
    let run_started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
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
            background: run.scenario.background,
            not_run: run.scenario.steps[results.len().min(run.scenario.steps.len())..]
                .iter()
                .map(|s| s.sentence())
                .collect(),
            // Only the HTML report shows it; the screen is as the step left it.
            screenshot: if passed || html.is_none() {
                None
            } else {
                failure_screen(&devices, &serial, &cancel)
            },
            steps: results,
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
    if let Some(path) = &html {
        let page = waru_core::report::html(&waru_core::report::RunReport {
            project: project.name().to_string(),
            platform: on.label().to_string(),
            device: device_label,
            started_unix_ms: run_started,
            cases: cases.clone(),
        });
        std::fs::write(path, page)
            .map_err(|e| format!("HTML report not written to {}: {e}", path.display()))?;
        println!("HTML report: {}", path.display());
    }
    if let Some(path) = junit {
        std::fs::write(&path, junit_xml(&cases))
            .map_err(|e| format!("JUnit report not written to {}: {e}", path.display()))?;
        println!("JUnit report: {}", path.display());
    }
    if let Some(b) = booted.take()
        && b.started
    {
        println!("Stopping {} (started for this run)", b.name);
        drop(b);
    }
    Ok(failed.is_empty())
}
