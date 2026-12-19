# Running waru. scenarios in CI

QA writes and keeps scenarios in the desktop app (`waru-desktop`); CI runs them with the `waru` command (crate `waru-cli`), which has no UI and needs no desktop app.

## From QA's computer to CI

1. **One app, one project.** Keep a waru. project per app under test, in the app's repository (for instance `qa/`) or in a separate automation repository with one folder per app. In the desktop app, **New project…** makes one in a folder you pick and **Open folder…** opens one that exists.
2. **Write the scenarios** in that project, in the desktop app or in an editor.
3. **Commit the text files and push:**

   ```
   qa/
     waru.project.json     the project's name
     features/*.feature    scenarios, Background, popup rules, Outline + Examples, tags
     features/*.json       the feature's platforms and its app names → bundle id / package
     .gitignore            runs/ and recordings/ (written by waru.)
   ```

   `runs/` (run history) and `recordings/` (recordings and Evidence) stay on QA's computer. CI makes its own results. The language picked in the desktop app does not matter, because feature files are always saved in English.
4. **CI checks out the project, builds or downloads the app under test, and runs:**

   ```sh
   waru check qa
   waru run qa --boot "iPhone 16" --install build/App.app --tags "@smoke" \
       --junit waru.xml --html waru.html
   ```

   `waru check` needs no device and fails fast on a sentence the runner does not know. `waru run` exits 0 when everything passed, 1 when a scenario failed, and 2 when nothing could run.

## What a job needs

| | iOS Simulator | Android Emulator |
|---|---|---|
| Runner | macOS with Xcode | macOS, or Linux with KVM |
| Device tools | Xcode's simulators, plus [idb_companion](https://fbidb.io) (`brew tap facebook/fb && brew install idb-companion`, or `WARU_IDB_COMPANION`) | Android SDK: platform-tools, emulator, a system image and an AVD |
| Starting the device | `--boot "<simulator name>"`, or boot it in an earlier step | `--boot <AVD name>`, or an emulator the CI starts (`--device emulator-5554`) |
| The app under test | `--install App.app` (a Simulator build) | `--install app.apk` |

`waru devices` lists the names `--boot` takes. Simulator names depend on the runner's Xcode, so run it once in the job to see them.

The `waru` command builds with `cargo build --release -p waru-cli` (target `target/release/waru`) or installs with `cargo install --git https://github.com/oohyugi/waru waru-cli`. It does not build the desktop app's UI toolkit. `waru.app` also carries it, as `waru.app/Contents/MacOS/waru`.

## Reports

- **JUnit XML** (`--junit`) is read by every CI: one test case per scenario (or outline row), the failed step as the failure, and each step's ✓/✗ line in `<system-out>`.
- **HTML** (`--html`) is one file to open in a browser, with no server or network needed. It shows each run's steps with their time and detail, the screen of each failed step, the steps that did not run, and a "Show failed only" switch. Keep it as a job artifact.
- The terminal log shows the same steps; in CI it is plain text.

Run results also go to `runs/` in the checkout, as on QA's computer. CI throws them away unless the job keeps them.

## GitHub Actions: iOS Simulator

```yaml
# .github/workflows/e2e-ios.yml in the app's repository; scenarios in qa/
name: e2e iOS
on: [pull_request]
jobs:
  e2e:
    runs-on: macos-15
    steps:
      - uses: actions/checkout@v4
      - name: Build the app for the simulator
        run: |
          xcodebuild -scheme MyApp -sdk iphonesimulator -configuration Debug \
            -derivedDataPath build CODE_SIGNING_ALLOWED=NO build
      - name: Install waru and idb_companion
        run: |
          brew tap facebook/fb && brew install idb-companion
          cargo install --git https://github.com/oohyugi/waru waru-cli
      - run: waru check qa
      - run: waru devices
      - name: Run the scenarios
        run: |
          waru run qa --boot "iPhone 16" \
            --install build/Build/Products/Debug-iphonesimulator/MyApp.app \
            --tags "@smoke and not @wip" --junit waru.xml --html waru.html
      - uses: actions/upload-artifact@v4
        if: always()
        with:
          name: waru-report
          path: |
            waru.xml
            waru.html
      - uses: dorny/test-reporter@v1
        if: always()
        with:
          name: waru scenarios
          path: waru.xml
          reporter: java-junit
```

## GitHub Actions: Android Emulator

The emulator is started by [android-emulator-runner](https://github.com/ReactiveCircus/android-emulator-runner), which needs KVM on a Linux runner.

```yaml
# .github/workflows/e2e-android.yml
name: e2e Android
on: [pull_request]
jobs:
  e2e:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Enable KVM
        run: |
          echo 'KERNEL=="kvm", GROUP="kvm", MODE="0666", OPTIONS+="static_node=kvm"' | sudo tee /etc/udev/rules.d/99-kvm4all.rules
          sudo udevadm control --reload-rules && sudo udevadm trigger --name-match=kvm
      - run: ./gradlew assembleDebug
      - run: cargo install --git https://github.com/oohyugi/waru waru-cli
      - run: waru check qa
      - uses: reactivecircus/android-emulator-runner@v2
        with:
          api-level: 34
          arch: x86_64
          script: waru run qa --device emulator-5554 --install app/build/outputs/apk/debug/app-debug.apk --tags "@smoke" --junit waru.xml --html waru.html
      - uses: actions/upload-artifact@v4
        if: always()
        with:
          name: waru-report
          path: |
            waru.xml
            waru.html
```

## GitLab CI

```yaml
e2e-ios:
  tags: [macos]          # a macOS runner with Xcode
  script:
    - brew tap facebook/fb && brew install idb-companion
    - cargo install --git https://github.com/oohyugi/waru waru-cli
    - waru check qa
    - waru run qa --boot "iPhone 16" --install build/MyApp.app --junit waru.xml --html waru.html
  artifacts:
    when: always
    paths: [waru.html]
    reports:
      junit: waru.xml
```

GitLab shows the JUnit results on the merge request; the HTML report is under the job's artifacts.

## Not tried yet

These examples have not been run in a real CI yet. The commands themselves were tried on a Mac against an iOS Simulator and an Android 36 AVD: `waru check`, `waru run` with `--boot` (from off and already running), `--install` (`.app` and `.apk`), `--junit` and `--html`. Building `waru-cli` on Linux has not been tried.
