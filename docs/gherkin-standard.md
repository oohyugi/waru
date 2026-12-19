# waru. Gherkin standard (Android, iOS, web)

Values from the screen are always quoted (`"…"`), text matches **exactly** (case and spaces), one step is one action, and a tap never scrolls by itself.

Step sentences do not depend on the platform. Elements are found only by what a user sees or a screen reader announces, so one `.feature` file runs on Android, iOS or the web. Technical ids (package, bundle id, URL) live in the feature's `.json` file, never in the sentences.

The vocabulary is defined once, in the language packs (`crates/waru-core/lang/*.toml`), and works both ways: waru. writes Gherkin from a recording, and reads `.feature` files (including ones QA edited) back into actions. A sentence outside the vocabulary is never guessed; the run stops at that step with "No mapping for this sentence yet".

## Languages

English is the base language. Feature files on disk, run reports and step fingerprints are always English, so the files work with any Gherkin tool.

Other languages are a view inside waru.: pick **EN / ID** in the Scenario tab and the editor, recording output and run results read in that language. A sentence typed in any language is read as the same step and saved in English. **Copy as …** in a feature's `⋯` menu copies the feature in any language, for sharing.

Titles, acceptance criteria and sentences no language knows are kept as written; they are not translated.

A language is one pack file: its Gherkin keywords, how elements are named, the sentence template of every step and its messages. [`lang/en.toml`](../crates/waru-core/lang/en.toml) explains the template syntax; [Bahasa Indonesia](gherkin-standard.id.md) lists the Indonesian sentences. Adding a language is adding a pack to `BUILT_IN` in `crates/waru-core/src/lang.rs`.

Older Indonesian files (`<slug>.id.feature`) are read and rewritten as English `<slug>.feature` when the project's features are listed. Scenario ids, tags and run results are kept, and runs stored before the change still count as up to date.

## Keywords

| Keyword | Used for |
|---|---|
| `Feature`, `Scenario` | titles |
| `Given` | preconditions, such as opening the app |
| `When` | the first action |
| `Then` | the first expected result |
| `And` / `But` | each following step of the same kind |
| `Background` | steps and popup rules shared by every scenario of a feature (see [Background](#background)) |
| `Scenario Outline`, `Examples` | one scenario run once per row of a table (see [Scenario Outline](#scenario-outline)) |

## Naming an element

The words before the quote decide the search:

| Written | Searched by | Android | iOS | Web |
|---|---|---|---|---|
| `text "Login"` | visible text, exact | `text`, or a `content-desc` equal to it or with a line equal to it | shown `label`/`value` | `innerText` |
| `an element containing text "Login"` | visible text, contains | `text` or `content-desc` | same | same |
| `"Login"` | accessibility label, exact | `content-desc` | `accessibilityLabel` | `aria-label` |
| `an element containing "Banner"` | accessibility label, contains | `content-desc` | same | same |

`element containing …` and `containing …` are the same as `an element containing …`.

**Visible text is always written as `text "…"`.** Many UI frameworks leave `text` empty in the Android dump. The text on screen shows up in `content-desc` instead, and a card or tab joins several texts with line breaks (`Explore` / `Tab 2 of 4`). So at run time `text "Explore"` matches an element whose `text` is "Explore", whose `content-desc` is "Explore", or with a `content-desc` line that is "Explore". Exact matches come first, then single-line matches. Screen-reader position lines such as `Tab 2 of 4` do not count as visible text.

Lowercase words naming the kind of element before the target are free and do not change the search, for example `the button`, `menu`, `the field` or `the tab bar item`: `the user taps the button with text "Sign in"`. A trailing `on …` after a tap is ignored as well (`the user taps text "Explore" on the tab bar`). waru. itself writes no kind words: `the user taps text "Explore"`.

An icon that only has an accessibility label (no visible text) is also written as `text "…"` by waru., because the Android dump cannot tell the two apart.

## Steps

| Sentence | Action |
|---|---|
| `the user opens the app "Settings"` | start the app from a clean state (stopped first if it is running) |
| `the user taps <element>` | wait for the element (up to 5 s), tap its centre |
| `the user long-presses <element>` | long-press the element's centre |
| `the user swipes "up" on <element A> to find <element>` | move the finger that way (`up`, `down`, `left`, `right`) on the scroll area holding A, again and again until the element is visible; at the end of the area the direction turns once. A is an element visible before the first swipe. Without `on …`, the largest area is used |
| `the user scrolls to <element>` | older form: the same as swiping "up" without `on` |
| `the user taps <element> if <popup> appears` | optional step: wait up to 5 s for the popup, then tap (or `the user presses the back button if …`). When the popup does not appear the step is skipped and still passes |
| `the user swipes the screen "up"` | swipe the screen (`up`, `down`, `left`, `right`) |
| `the user enters "Budi" into <element>` | tap the field, then type |
| `the user types "Budi"` | type into the focused field |
| `the user presses the back button` | Back (Android), back navigation (web/iOS) |
| `the user presses the home button` | Home |
| `<element> is visible` | result: the element is visible within 5 s |
| `the page "Explore" is shown` | result: the title text `"Explore"` is visible (saved as `text "Explore" is visible`) |
| `the user taps position "46%, 88%"` | tap a position relative to the screen. Only a fallback for elements without text or label; needs review |

Secret values are not stored. waru. writes them as `"<INPUT_1>"`, and at run time reads the value from the `WARU_INPUT_1` environment variable.

## From a recording to a scenario

When a recording is saved, waru. tidies its steps:

- The app picked in **App to test** before recording becomes the first step, `Given the user opens the app "<launcher name>"`, and waru. opens it from a clean state when recording starts.
- A tap on a launcher icon also becomes `Given the user opens the app "<icon name>"`. The package of the app that opened is stored in the feature's `.json` file (`apps.<name>.android`).
- Consecutive swipes before an action or assert on a named element become one `the user swipes "<direction>" on <element at the first swipe's start> to find <element>`. The step repeats the swipe itself until the element is visible, so a far target is still one step. Swipes on the launcher and at the end of a recording are dropped.
- A list row without text of its own (a Settings item, for instance) is named by a unique text inside it.
- An element with neither text nor label becomes `taps position "x%, y%"` with a `# Review` comment.

Expected results (`Then …`) are never guessed. While recording, turn on **✓ Assert** below the device screen and click the element (the click is not sent to the device), or pick the element in Inspect and choose **Assert visible**. The element is named after the deepest element under the click that has text or an accessibility label; when there is none, the assert is refused with a message. They can also be written by hand.

## Running

- In the app: **▶ Run** in the Scenario tab, or **▶ Run all** in a feature's `⋯` menu. Each step's status shows in the Scenario tab.
- From a terminal or CI, with the `waru` command (crate `waru-cli`, no desktop app needed): `waru run [<project folder>] [--feature <slug>] [--scenario <title|id>] [--row <n|name>] [--tags <expression>] [--platform android|ios] [--device <serial> | --boot <name>] [--install <app or apk>] [--keep-others] [--junit <file.xml>]`. It first checks the features as `waru check` does and stops when that finds an error. Then it runs the project's scenarios with steps (each row of an outline) on one device, in file order, and saves each result where the app reads it, so the Features panel shows them. Other booted emulators and simulators are shut down first, unless `--keep-others`. `--boot <name>` starts an AVD or simulator by name (`waru devices` lists them) and stops it again at the end if it started it; `--install` installs an iOS Simulator `.app` or an Android `.apk` before the run. `--row` needs `--scenario`: a row by its number among the outline's rows, its heading (`General #2`) or its key. In a terminal the step that is running shows as ⏳ with the seconds it has waited, then ✓ in green or ✗ in red; a CI log or a file gets plain text, as does `NO_COLOR=1`. Exit code: 0 when everything passed, 1 when a scenario failed or the check found an error, 2 when nothing could run (no device, no matching scenario, a bad option; the message says which features, scenarios or rows there are). `--junit` also writes a JUnit XML report for CI: one test case per scenario (or row), with the failed step as its failure and each step's ✓/✗ line in `<system-out>`. `--html` writes a report to open in a browser: one file with each step, the screen of each failed step and a "Show failed only" switch. [ci.md](ci.md) has CI examples. `waru run --help` lists the options.
- `waru check [<project folder>]` checks every feature without a device and prints `file:line: error|warning: message`; exit 1 when there is an error. A scenario without steps, a column no step uses and a platform tag above `Feature:` are warnings. It also warns when `runs/` or `recordings/` is committed to git: a new project gets a `.gitignore` for them, and an older one when the desktop app opens it.
- One recording: `waru replay <recording folder> [serial]`. The exit code is 0 when every step passes. The result is saved as `replay-<time>.json` in the recording folder.
- `waru rebuild <recording folder>` rebuilds `scenario.feature` and `scenario.json` from `session.json` (overwriting edits).

## Tags

A tag is a word that starts with `@`, on the line above `Feature:`, `Rule:`, a scenario or `Examples:`. A scenario carries its own tags and those above its feature and rule; each row of an outline also carries those above its `Examples:` table. waru adds `@id-…` to each scenario itself (do not change it) and `@android` / `@ios` / `@web` to a scenario limited to some platforms.

A tag expression picks scenarios: `@smoke`, `@smoke and not @wip`, `(@login or @cart) and @fast`. `not` binds tightest, then `and`, then `or`.

- `waru run --tags "<expression>"` runs only the matching scenarios (and rows).
- In the app, type the expression in the Features panel's search (it starts with `@`, `(` or `not`). The panel shows only what matches, and **▶ Run all** of a feature runs only that.

A feature's platforms come from its settings, not from tags: `@ios` above `Feature:` only tags its scenarios, and the Features panel says so below the feature.

## Other platforms

The runner (`waru-core/src/replay.rs`) only uses the `AppDriver` trait: read the screen as a list of elements (text, accessibility label, position, scrollable), tap, long-press, swipe, type, Back/Home and open an app. Android implements it in `waru-android/src/automation.rs`, the iOS Simulator in `waru-ios`. For the web (Playwright, for instance) implement the same trait and fill `apps.<name>.web`; scenarios and their vocabulary stay the same.

## Background

`Background:` holds what every scenario of a feature shares:

```gherkin
Feature: Checkout

  Background:
    Given the user opens the app "Shop"
    And whenever text "Rate us" appears, the user presses the back button
    When the user taps text "Sign in"

  Scenario: Empty cart
    When the user taps text "Cart"
    Then text "Your cart is empty" is visible
```

- **Steps** run before each scenario's own steps, in the order written. A run of "Empty cart" opens the app, signs in, then taps Cart. Results show the Background steps first; a run counts them in its fingerprint, so editing the Background marks the feature's runs as changed.
- **Popup rules** (`whenever … appears, …`) are not steps: the runner closes that popup whenever it shows (see [Popups](#popups-that-show-up-on-their-own)).
- Keywords follow from each row like in a scenario; a popup rule reads as `Given`.
- Expected results (`Then`) belong in scenarios; one in the Background is flagged, because it is checked before every scenario.
- A scenario with no steps of its own stays a draft; the Background alone is not run.
- In the Scenario tab, the **BACKGROUND** rows are shared by every scenario of the feature: editing them edits the feature. **↥ Background** on a step moves it there.
- A recording written into a feature leaves out the steps at its start that repeat the Background's steps (opening the app, for instance).

## Scenario Outline

A `Scenario Outline` runs its steps once per row of its `Examples` tables, with each `<column>` replaced by that row's value:

```gherkin
  Scenario Outline: Log in as <role>
    When the user enters "<email>" into text "Email"
    And the user enters "<INPUT_1>" into text "Password"
    Then text "Hello <role>" is visible

    Examples: staff
      | role  | email          |
      | admin | admin@test.dev |
      | guest | guest@test.dev |
```

- Each row is a run of its own, titled `<title> — <Examples name> #<n>` (here `Log in as guest — staff #2`), after the Background steps like any scenario.
- Only names in an Examples header are replaced. `<INPUT_1>` stays a secret, read when the run starts; a column named `INPUT_1` is flagged.
- A row's results are kept under `runs/<id>/<platform>/<row key>/`, where the key is a hash of the row's column names and values: moving a row keeps its history, while changing a value or renaming a column starts a new one.
- The outline fails while one of its rows does, and passes once every row passed.
- The lint flags a `<name>` without a column, a column no step uses, an outline without Examples, and a row whose values make an unknown step (on that row's line).
- In the Features panel the rows show below the outline with their status. **Run all rows** runs every row; a click on a row in the panel, or on the mark in front of it in the Scenario tab's EXAMPLES table, picks it, and **Run row** runs only that one.
- The EXAMPLES tables are edited in place: cells, **+ Add row**, **+** for a column, **×** to remove a row, column or table, and **+ Add Examples table** (it starts with the first table's columns). Renaming a column renames its `<placeholder>` in the title and steps once the field loses focus, unless another table still has a column of the old name. A step that uses columns shows them, with the sentence it makes with the picked (or first) row.
- **⊞ Make Outline**, below the steps of a plain scenario, turns it into an outline with a `value` column to rename and fill in.

## Editing a scenario

A recorded scenario may be edited, in waru.'s Scenario tab (per step, or the whole file with **Edit as text**) or in another editor. Saved from the per-step view, waru. rewrites keywords and review comments to match each sentence. The runner always reads the saved file. `Scenario::check_feature` checks every line with the same sentence table as the runner, so lines that would fail or be ignored show up before a run.

## Multi-line labels

Some UI frameworks merge all the texts of a card or tab into one multi-line accessibility label, for example `Daily Picks` followed by its description, or `Explore` / `Explore` / `Tab 2 of 4`. waru. names such an element by one of its lines that no other element on screen contains, title line first: `text "Daily Picks"`. A tab is named by its name: `text "Explore"`. Older recordings that did not store the chosen line use the first line as `an element containing text "…"`; check similar elements again.

Older files using `tab "Explore"` still run. That phrase looks for an element whose label has a `Tab N of M` line and a line that is exactly "Explore".

The same assert repeated without an action in between counts as one step.

## Popups that show up on their own

Login, rating and promo popups can appear a few seconds after the app opens, or not at all. Such a popup is written as a normal step where it shows up, ending in `if … appears`:

```gherkin
    Given the user opens the app "Sample App"
    When the user taps text "Close" if text "Today's special offer" appears
    And the user taps text "Explore"
```

- **Trigger:** any element, named as usual.
- **Closing action:** `the user taps …`, `the user taps position …` or `the user presses the back button`.
- **On that step:** the runner waits up to 5 seconds for the trigger. When it appears the action runs ("popup appeared and was closed"); otherwise the step is skipped and still passes ("popup did not appear, skipped").
- **On other steps:** a popup that appears later is still closed whenever the runner reads the screen, and noted on the step where it appeared. When the same popup still shows after being closed 3 times in one step, that step fails.
- **While recording:** press **⚑ Popup** below the device screen, click the popup's title or message (not sent to the device), then close the popup as usual. The next tap or Back becomes the `… if … appears` step.
- **Other automation** needs its own mapping for this sentence (tap when the trigger is visible). A plain `tap` rule would reject it because it holds two values.

A rule written under `Background:` (`whenever "…" appears, the user taps "Close"`) works the same way for every scenario of the feature.

The first step after `opens the app` may wait up to 30 seconds for its element (other steps 5 seconds), because an app's first screen can stay on a splash screen for a while.
