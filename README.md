# waru.

**QA automation for mobile apps: record a scenario once, run it again and again.**

waru. is a desktop app (macOS, Rust + GPUI) for QA teams. You record test scenarios straight from the screen of an Android Emulator or iOS Simulator. They are saved as readable, editable Gherkin and replayed on the device with a result for every step. Test evidence (video, screenshots, notes, report) is kept alongside.

![waru. with a project's features on the left, a live iOS Simulator in the middle and the Record panel on the right](docs/images/waru-live.png)

Elements are named by the text on screen or their accessibility label, never by coordinates or resource ids. The same scenario reads well for non-technical people and can run on more than one platform.

## Demo

Recording a scenario on the iOS Simulator: create a feature and a scenario, pick Settings as the app to test and press **Record into scenario**. waru. opens Settings from a clean state, **✓ Assert** on "Passwords" marks it green and becomes a `Then` step, and **Stop & save** writes the Gherkin.

![Recording "open setting" in waru.: create a feature and scenario, record Settings, assert Passwords is visible, save as Gherkin](docs/images/waru-demo.gif)

## QA workflow

1. **Project**: one folder per app under test, picked from the menu in the top bar. A QA can keep several projects in different folders.
2. **Feature**: created in the **Features** sidebar (**+ New feature**), with its acceptance criteria and target platforms (Android, iOS, Web).
3. **Scenario**: added to a feature (**+ New scenario**), starting as an empty draft. It can carry tags (`smoke, regression`) and be limited to some platforms.
4. **Record**: pick a scenario, press **Live**, then **● Record into scenario** in the **Record** tab. Taps, swipes and text sent through waru. become steps. Mark expected results with **✓ Assert** and popups that may show up on their own with **⚑ Popup**. **Stop & save** writes the steps into the scenario.
5. **Review**: the **Scenario** tab shows one step per row. Steps can be edited, added, removed, reordered, or edited as text. Sentences the runner does not understand are flagged right away.
6. **Run**: **▶ Run** runs one scenario. **▶ Run all** in a feature's `⋯` menu runs all its scenarios in order. Each platform's status shows in the tree (✓ passed, ✗ failed, ↻ steps changed since the last run), and a summary such as `A 3/4 · i 2/4` shows on the feature row.
7. **Evidence**: the **Evidence** tab shows the video, HTML report and timeline of a recording. For a bug report or a manual check without automation, choose **Evidence only** as the recording kind. These recordings are listed under **Evidence** in the sidebar.

The screen mode sits in the preview header: **Live** to interact with the device, **Inspect** to take a snapshot of the accessibility hierarchy and an element's properties.

## Format and storage

Scenarios follow the [waru. Gherkin standard](docs/gherkin-standard.md). Files are always English:

```gherkin
# language: en
Feature: Login
  Users sign in with their email and password

  @id-5d288c79 @android @smoke
  Scenario: Sign in with email
    Given the user opens the app "Sample App"
    When the user taps text "Sign in"
    And the user enters "qa@example.com" into the field "Email"
    Then text "Welcome back" is visible
```

Other languages are a view inside waru.: pick **EN / ID** in the Scenario tab and the editor, recording output and run results read in [Bahasa Indonesia](docs/gherkin-standard.id.md); what you type in either language is saved in English. **Copy as …** in a feature's `⋯` menu copies a feature in any language. Each language is a pack file in [`crates/waru-core/lang`](crates/waru-core/lang), so adding one needs no runner changes.

Older Indonesian `.id.feature` files are rewritten as English `.feature` files when a project is opened; scenario ids, tags and run results are kept.

The `@id-…` tag links a scenario to its run results; do not remove it. A project holds:

```text
<project>/
  waru.project.json
  features/<slug>.feature        # the feature and all its scenarios (English)
  features/<slug>.json           # target platforms and app bindings (package / bundle id)
  runs/<scenario-id>/<platform>/<time>.json   # the result of each run
  recordings/<session-id>/       # video, screenshots, events, report.html
```

The project list lives in `~/Library/Application Support/waru/projects.json`.

## Platforms

| Target | Live, record, run | Inspect |
| --- | --- | --- |
| Android Emulator | yes (native emulator gRPC) | yes |
| Physical Android device | run through `adb` (only tested on the emulator so far) | yes |
| iOS Simulator | yes (idb_companion, bundled) | yes |
| Physical iPhone, Web | not yet | not yet |

Android emulators can be created, started without an extra window, edited and deleted from the **Emulators** panel. iOS Simulators are managed from the same target picker. Only one emulator or simulator is active at a time; the others are stopped before switching. An iOS Simulator `.app` build can be installed by dropping it onto the window.

## Getting started

Requirements:

- macOS with Xcode (Metal toolchain) and stable Rust.
- Android: SDK Platform Tools, Emulator and Command-line Tools.
- iOS: an iOS runtime in Xcode. The packaged app carries [idb_companion](https://fbidb.io) inside, so nothing else is installed. When running from source, `brew install facebook/fb/idb-companion` once (the Python `idb` client is not needed).
- FFmpeg for video evidence.

```sh
cargo run -p waru-desktop
```

To build `target/release/waru.app` with idb_companion inside (set `CODESIGN_IDENTITY` to sign for distribution):

```sh
scripts/bundle-macos.sh
```

On first launch waru. creates a **Default** project in `~/Documents/waru/Default`. Older recordings in `./recordings` are moved into it.

### Command line (`waru`)

The `waru` command (crate `waru-cli`) runs scenarios without the desktop app and without its UI toolkit, for a terminal or CI. The desktop app is `waru-desktop`.

```sh
cargo build --release -p waru-cli                    # target/release/waru
waru check [<project>]                               # lint every feature, no device needed
waru run [<project>] [--feature <slug>] [--scenario <title|id>] [--row <n|name>] \
         [--tags "@smoke and not @wip"] [--platform android|ios] \
         [--device <serial> | --boot <AVD or simulator name>] [--install <app or apk>] \
         [--keep-others] [--junit report.xml] [--html report.html]
waru devices                                         # devices, AVDs and simulators to run on
waru replay <recording-folder> [serial]              # one recording (older Evidence)
waru rebuild <recording-folder>                      # print scenario.feature from session.json
waru projects                                        # the projects the desktop app knows
```

Exit code: 0 passed, 1 failed, 2 nothing could run. `waru run --help` lists the options. [docs/ci.md](docs/ci.md) shows how scenarios get from QA's computer to CI, with GitHub Actions and GitLab CI examples. Outside `waru.app`, iOS needs idb_companion from Homebrew or `WARU_IDB_COMPANION`; `scripts/bundle-macos.sh` puts `waru` inside the app next to the bundled one.

Development tools stay in the desktop binary:

```sh
cargo run -p waru-desktop -- --probe <serial>        # capture without a window
cargo run -p waru-desktop -- --probe-live <serial>
```

### Environment variables

| Variable | Purpose |
| --- | --- |
| `WARU_ADB`, `WARU_IDB_COMPANION`, `WARU_XCRUN`, `WARU_FFMPEG` | location of external tools |
| `WARU_CONFIG_DIR` | another location for the project list and emulator profiles |
| `WARU_OUTPUT` | force a recording folder |
| `WARU_INPUT_n` | value of a password field (`<INPUT_n>`) during replay |
| `WARU_HIERARCHY=dump` | use `uiautomator dump` instead of the helper |
| `WARU_PROBE_SECS` | stream length for `waru-desktop --probe-live` |

ADB is looked up in `WARU_ADB`, `ANDROID_HOME`, `ANDROID_SDK_ROOT`, the standard macOS SDK location, then `PATH`.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo run -p waru-desktop -- --smoke-test        # demo window, no device needed
cargo run -p waru-desktop -- --smoke-emulators   # emulator panel with sample data
```

The smoke runs below send input to a device, so use an emulator or simulator kept for testing. Each uses a temporary project: it creates a feature, records into a scenario, edits it and runs **Run all**. One unknown sentence is added on purpose to check how a failed run is reported.

```sh
cargo run -p waru-desktop -- --smoke-live              # a running Android Emulator
cargo run -p waru-desktop -- --smoke-ios ios:<UDID>
cargo test -p waru-android avd::tests::real_headless_lifecycle_and_live_stream -- --ignored --nocapture
cargo test -p waru-ios real_simulator_lifecycle -- --ignored --nocapture
```

## Limitations

- A recording only captures input sent through waru.; actions taken directly in the emulator are not recorded. A recording is a draft to review.
- Elements come from the platform accessibility tree (Android / iOS accessibility). Text and labels are available only when the app exposes them.
- Live and recording support portrait orientation. An Inspect snapshot (screenshot, then hierarchy) is not atomic, so keep the screen still while capturing.
- Runner messages (why a step failed or how it passed) are English in every language.
- The ↻ status only appears for runs saved after step fingerprints were introduced.
- No test management or CI integration yet.

## Code layout

- `crates/waru-core`: project, feature and scenario model (Gherkin), replay runner, recording sessions.
- `crates/waru-android`: ADB, hierarchy helper, emulator/AVD, Live gRPC, Android replay driver.
- `crates/waru-ios`: simctl, idb_companion gRPC, Live and replay driver for the iOS Simulator.
- `crates/waru-desktop`: the GPUI app: projects, Features sidebar, preview, Record, Scenario, Evidence.

More: [Gherkin standard](docs/gherkin-standard.md) ([Bahasa Indonesia](docs/gherkin-standard.id.md)), [MVP 0 architecture](mvp-0-architecture.md), [MVP 0 verification](mvp-0-verification.md).
