# Rencana: full support Gherkin

Status: draft · 2026-12-18

## Kondisi sekarang

waru. baru ngerti sebagian Gherkin:

| Konstruksi | Status | Catatan |
|---|---|---|
| `Feature`, deskripsi di bawah Feature | ✅ | |
| `Scenario` + tag (`@id-…`, platform, tag bebas) | ✅ | |
| `Given/When/Then/And/But/*` | ✅ | |
| `# language:` | ✅ | `Lang::detect` |
| `Background` | ⚠️ | cuma aturan popup (`whenever … appears, …`); step biasa ditandai error dan **tidak dijalankan** |
| Tag di atas `Feature` | ⚠️ | dibuang (`tags.clear()` di `FeatureDoc::parse`) |
| Komentar | ⚠️ | di-skip waktu parse, hilang waktu `compose` |
| `Scenario Outline` / `Scenario Template` + `Examples` / `Scenarios` | ❌ | header nggak dikenali, baris header + tabel masuk jadi step scenario sebelumnya → **file rusak waktu disimpan** |
| `Example:` (sinonim `Scenario:`) | ❌ | |
| `Rule:` | ❌ | cuma ada di `keywords.other` buat escape |
| Deskripsi di bawah Scenario/Background/Rule/Examples | ❌ | dibaca sebagai step |
| Doc string (`"""`, ```` ``` ````) | ❌ | tiap baris jadi step |
| Data table di bawah step | ❌ | tiap baris jadi step |
| Tag expression buat filter run | ❌ | |

### Masalah struktural yang harus dibereskan dulu

Ada **empat parser terpisah** yang masing-masing jalan baris per baris dengan aturannya sendiri:

- `FeatureDoc::parse` (feature.rs): banyak scenario, dipakai Features panel
- `FeatureDraft::parse` (scenario.rs): scenario pertama, dipakai editor
- `Scenario::parse_feature` (scenario.rs): scenario pertama, dipakai runner; `FeatureFile::runnable` juga lewat sini (`draft → compose → parse_feature`)
- `Scenario::check_feature` (scenario.rs): lint per baris

Di samping itu `compose` / `compose_in` / `FeatureDraft::compose` nulis ulang seluruh file. Akibatnya, apa pun yang nggak dimodelin bakal hilang atau rusak waktu disimpan. Kalau konstruksi baru ditambah ke empat tempat itu satu per satu, hasilnya bakal nggak konsisten. Karena itu fase 0 wajib dikerjakan duluan.

## Prinsip

1. **Satu parser dan satu AST.** Semua jalur (panel, editor, runner, lint) baca dari AST yang sama.
2. **Round-trip aman.** `parse → compose` atas file yang valid nggak boleh kehilangan informasi. Konstruksi yang dibaca tapi belum bisa dijalankan tetap ditulis balik apa adanya, ditambah peringatan dari lint.
3. **File di disk tetap bahasa Inggris** dan tetap valid buat tool Gherkin lain (Cucumber, dll).
4. **Fingerprint run berubah hanya kalau yang dijalankan berubah.** Background dan baris Examples ikut di-hash, sedangkan deskripsi dan komentar tidak.
5. **Kalimat yang nggak dikenali tetap nggak ditebak.** Aturan ini berlaku juga untuk step yang punya argumen.

## Fase

### Fase 0: modul `gherkin.rs` (parser + AST + composer)

Modul baru `crates/waru-core/src/gherkin.rs`:

```rust
pub struct GherkinDocument { pub lang: Lang, pub feature: Option<FeatureNode>, pub comments: Vec<Comment> }
pub struct FeatureNode {
    pub tags: Vec<Tag>, pub name: String, pub description: Vec<String>,
    pub background: Option<BackgroundNode>, pub children: Vec<Child>, pub line: usize,
}
pub enum Child { Scenario(ScenarioNode), Rule(RuleNode) }
pub struct RuleNode { tags, name, description, background: Option<BackgroundNode>, scenarios: Vec<ScenarioNode>, line }
pub struct BackgroundNode { name, description, steps: Vec<StepNode>, line }
pub struct ScenarioNode {
    pub tags: Vec<Tag>, pub keyword: ScenarioKind /* Scenario | Outline */,
    pub name: String, pub description: Vec<String>,
    pub steps: Vec<StepNode>, pub examples: Vec<ExamplesNode>, pub line: usize,
}
pub struct StepNode { pub keyword: StepKeyword, pub text: String, pub argument: Option<StepArgument>, pub line: usize }
pub enum StepArgument { DocString { media_type: Option<String>, content: String, delimiter: Delim }, DataTable(Vec<Vec<String>>) }
pub struct ExamplesNode { tags, name, description, header: Vec<String>, rows: Vec<Vec<String>>, line }
```

- Parser: state machine per baris (Feature → Background → Rule/Scenario → Steps → Argument/Examples), nyimpen nomor baris dan menghasilkan `Vec<ParseError>`. Komentar disimpan sebagai komentar yang nempel ke node sesudahnya (leading comment).
- Keyword: tambah ke `[keywords]` di lang pack: `scenario_outline`, `examples`, `rule`, dan `Example` di `scenario`. Untuk bahasa Indonesia, keyword-nya disamakan dengan `gherkin-languages.json` resmi. Hati-hati, `Contoh` di sana artinya `Examples`, bukan `Example`. `alternation()` udah ngurutin dari yang paling panjang, jadi `Scenario Outline` / `Examples` aman.
- Composer: AST → teks (EN atau bahasa lain). Komentar buatan waru. (header `file_managed`, `# Review: …`, `draft_comment`) ditandai `generated`. Komentar generated dibuat ulang, komentar buatan user ditulis balik.
- Migrasi: `FeatureDoc`, `FeatureDraft`, `Scenario::parse_feature`, `check_feature` jadi lapisan tipis di atas AST. Perilaku harus **tetap sama** di fase ini.

**Status: selesai** (branch `feat/gherkin-ast`). Catatan implementasi:
- Yang belum dipakai runner disimpan di `FeatureDoc.extra` / `ScenarioDoc.extra` / `FeatureDraft.extra`: jenis scenario, deskripsi, argumen step (per indeks), Examples, Rule, dan tag Feature. Desktop ikut mempertahankan argumen waktu baris ditambah, dihapus atau dipindah.
- Step yang punya argumen, atau yang memakai nilai contoh (`<kolom>`), dibaca runner sebagai `Step::Unsupported`, jadi run berhenti di step itu. `<INPUT_n>` tetap dianggap secret.
- Teks tanpa keyword tepat di bawah `Scenario:`/`Background:` sekarang jadi deskripsi (sesuai Gherkin), bukan step. Lint menandainya kalau isinya terbaca sebagai step.
- Komentar buatan user di header, Background, scenario dan step masih dibuat ulang saat save (fase 4). Komentar di tabel Examples, di data table dan di Rule tetap ada.
- Keyword step ditulis ulang dari jenis kalimatnya, sama seperti sebelumnya (`*` jadi `Given/When/Then/And`).
- Pack ID nggak punya kata untuk `Example`, jadi tampilan ID menulis `Example:`.
- Risiko kompatibilitas: baris deskripsi yang diawali `Example:` atau `Aturan:` sekarang terbaca sebagai section, sama seperti di Cucumber.

**Selesai kalau:**
- Semua test yang ada tetap hijau.
- Ada corpus golden `crates/waru-core/tests/gherkin/*.feature` yang mencakup semua konstruksi di tabel atas. Tiap file lolos `parse → compose → parse` dengan AST identik, dan `compose` hasil ke-2 sama byte-per-byte dengan hasil ke-1.
- File yang ada Outline/Examples/doc string/data table **nggak rusak lagi waktu disimpan**, walaupun belum bisa dijalankan (lint: "belum didukung oleh runner").

### Fase 1: Background berisi step biasa

**Status: selesai** (branch `feat/gherkin-background`). Baris Background tetap satu daftar berurutan (`FeatureDoc.background`, sebelumnya `popups`): baris yang terbaca sebagai aturan popup jadi aturan, baris lain jadi step. Editor mengedit Background langsung di tab Scenario (bukan editor terpisah), karena perubahannya berlaku untuk seluruh feature.

- `BackgroundNode.steps` dipisah jadi dua:
  - kalimat yang cocok `PopupRule::parse` → `popups`, perilakunya sama seperti sekarang
  - kalimat lain → `background_steps`
- Runner: `FeatureFile::runnable` menaruh background steps di depan step scenario. `StepResult` dapat field `origin: Background | Scenario` supaya laporan dan UI bisa membedakan.
- Fingerprint ikut berubah dengan sendirinya karena background steps ada di `steps`. Akibatnya, edit Background bikin semua run di feature itu jadi outdated, dan memang itu yang benar.
- Aturan "langkah pertama setelah `opens the app` boleh tunggu 30 s" harus tetap jalan kalau `opens the app` ada di Background.
- Lint: hapus `popup_not_recognised` untuk step biasa di Background. Tambah peringatan kalau Background berisi `Then` (anti-pattern di Gherkin).
- Desktop:
  - Scenario tab: background steps tampil read-only (abu-abu) di atas step scenario, dengan tautan "Edit Background".
  - Editor Background per feature: reuse komponen editor step.
  - Recording: kalau awal rekaman sama dengan background steps, bagian itu nggak ditulis dua kali. Tambah aksi "Pindahkan ke Background" di menu step.
- Docs: perbarui `gherkin-standard.md` dan `.id.md`.

### Fase 2: `Example:`, `Scenario Outline` + `Examples`

**Status: selesai.** 2a di branch `feat/gherkin-outline`, 2b di `feat/gherkin-examples-editor`. Catatan 2b:
- Tabel Examples diedit langsung di tab Scenario (`ScenarioRows.examples`, satu field per sel). Komentar, tag, dan deskripsi tabel tetap dari file.
- Rename kolom diterapkan ke `<placeholder>` di judul dan step waktu field kolom kehilangan fokus (atau Enter), bukan tiap ketikan. Kalau tabel lain masih punya kolom dengan nama lama, step nggak diubah. Kunci baris ikut berubah, jadi histori run baris itu mulai baru.
- `<x>` di dalam field step belum di-highlight (komponen input-nya nggak mendukung). Gantinya, di bawah step tampil chip kolom yang dipakai plus kalimat hasil substitusi dengan baris yang dipilih (atau baris pertama).
- "⊞ Make Outline" di bawah step scenario biasa: jadi Outline dengan kolom `value` dan satu baris kosong.

Catatan implementasi 2a:
- Format hasil run: folder per baris, `runs/<id>/<platform>/<kunci baris>/<ms>.json`. Kunci = hash nama kolom + nilai (12 hex, `-2` dst. untuk baris kembar). Scenario biasa tetap di `runs/<id>/<platform>/<ms>.json`.
- `FeatureFile::runnable` mengembalikan `None` untuk Outline; yang dipakai `runnable_row(id, key)` / `runnables(id)`. Placeholder diganti sekali jalan (nilai yang berisi `<lain>` nggak diganti lagi), termasuk di judul dan argumen step.
- `ScenarioSummary` dapat `outline` dan `rows: Vec<RowSummary>`. Status Outline per platform: gagal kalau ada baris gagal, lulus kalau semua baris lulus, selain itu siap.
- Lint: `outline_without_examples`, `placeholder_without_column`, `column_not_used`, `column_named_input`, `examples_without_rows`, `example_row_not_recognised` (ditandai di baris Examples-nya). Recording (`scenario.feature`) tetap satu scenario, jadi step bernilai contoh di sana masih menghentikan run.
- Desktop: baris contoh tampil di bawah Outline di Features panel. "Run all rows" menjalankan semua baris, klik baris lalu "Run row" menjalankan satu baris. Tabel EXAMPLES read-only di tab Scenario (klik baris untuk memilih). "Run all" feature ikut meng-expand Outline. Hasil step di editor dicocokkan setelah `<kolom>` diganti nilai baris yang di-run.
- Tag di atas `Examples` belum diwariskan (fase 3).

- `Example:` cukup ditambah sebagai keyword (fase 0).
- Expansion: untuk tiap baris Examples, `<kolom>` di teks step dan di argumen step diganti nilai baris itu. Hasilnya satu `Scenario` runnable per baris. Judulnya `<judul> — <Examples name> #<n>`, dan `<kolom>` di judul juga ikut diganti.
- **Bentrok dengan secret `<INPUT_1>`:** yang diganti hanya nama yang ada di header Examples (sama seperti Cucumber). `<INPUT_N>` tetap literal dan dibaca dari env. Kalau ada kolom bernama `INPUT_N`, lint kasih peringatan.
- Lint:
  - placeholder yang nggak ada kolomnya → error
  - kolom yang nggak dipakai → peringatan
  - jumlah sel nggak sama dengan header → error
  - Outline tanpa Examples → error
  - tiap baris di-expand lalu dicek pakai `Step::parse`, supaya error nunjuk ke baris Examples yang bermasalah
- Run & hasil:
  - Satu `@id-…` per Outline. Hasil disimpan di `runs/<id>/<platform>/<ms>-<row>.json`, atau `<ms>.json` dengan array `rows`. Formatnya diputuskan di awal fase.
  - Identitas baris = hash isi baris, bukan indeksnya, supaya urutan bisa diubah tanpa kehilangan histori.
  - `ScenarioSummary` / `RunSummary`: agregat (3/4 baris lulus), status per baris tersedia buat UI.
  - "Run all" meng-expand Outline.
- Desktop:
  - editor tabel Examples (grid: tambah/hapus baris dan kolom, rename kolom → placeholder di step ikut di-rename)
  - placeholder `<x>` di-highlight di editor step
  - aksi "Jadikan Outline" dari scenario biasa
  - Run per baris
- Tag di atas `Examples` diwarisi ke baris-barisnya (dipakai fase 3).

### Fase 3: tag lengkap + filter run

**Status: selesai** (branch `feat/gherkin-tags-cli`). Catatan:
- Platform feature tetap dari `.json`. Tag `@android`/`@ios` di atas `Feature:` cuma jadi tag scenario-nya (bisa dipakai filter), dan Features panel kasih catatan di bawah feature-nya.
- `waru-core/src/tags.rs`: `TagExpr::parse`/`matches`. `FeatureDoc::tags_of`, `ScenarioSummary.all_tags`, `RowSummary.tags`, `Project::plan_run(RunFilter)` → `PlannedRun`, `replay::junit_xml`.
- `waru run` mematikan emulator/simulator lain dulu (sama seperti di app), dan exit code 2 kalau nggak ada yang bisa dijalankan.
- Filter di Features panel pakai kolom cari: kalau teksnya diawali `@`, `(` atau `not `, dibaca sebagai tag expression.

- Tag di atas `Feature` disimpan dan diwariskan: Feature → Rule → Scenario → Examples.
- Platform tag di level Feature ikut dihitung oleh `ScenarioDoc::targets`. Perlu diputuskan juga bagaimana hubungannya dengan daftar platform feature di `.json`, supaya sumber kebenarannya cuma satu.
- Tag expression (`@smoke and not @wip`, `(@a or @b)`): parser kecil di `waru-core`, plus test.
- CLI baru buat CI: `waru run <project> [--feature <slug>] [--tags <expr>] [--platform android|ios] [--device <serial>]`. Exit code 0 kalau semua lulus, hasil disimpan lewat `record_run` yang sama, plus output JUnit XML (opsional) supaya bisa dibaca CI.
- Desktop: filter tag di Features panel, dan "Run all" mengikuti filter itu.

### Fase 4: deskripsi & komentar

- Deskripsi di bawah Scenario/Background/Rule/Examples: disimpan di AST dan ditampilkan di editor sebagai catatan.
- Komentar buatan user tetap ada setelah save dari editor per-step: nempel ke step sesudahnya, dan ikut pindah kalau step dipindah. Kalau step-nya dihapus, komentarnya ikut terhapus.
- Uji: file editan QA dengan komentar di tengah step lolos round-trip setelah dibuka dan disimpan dari waru.

### Fase 5: argumen step (doc string & data table)

Dua langkah:

1. **Parse + simpan + tampilkan** (sudah sebagian dari fase 0). Editor menampilkan argumen di bawah step. Kalau step punya argumen padahal kalimatnya nggak menerima argumen, lint kasih error dan run berhenti di step itu.
2. **Vocabulary.** Ini perlu didesain dulu, dan butuh template baru di lang pack (`{docstring}`, `{table}`). Kandidat:
   - `the user enters into <element>:` + doc string → teks multi-baris
   - `the user fills in:` + tabel `| field | value |` → beberapa `enter_text`
   - `these are visible:` + tabel `| text |` → beberapa assert visible
   - `the user taps, in order:` + tabel → beberapa tap

   Tiap kalimat baru butuh: mapping `Step`, penulisan dari recording (kalau masuk akal), terjemahan ID, dan dokumentasi.
- Expansion Outline (fase 2) juga harus mengganti placeholder di dalam argumen.

### Fase 6: `Rule:`

- `FeatureDoc` dapat level `rules` (atau `Child` seperti di AST). Scenario di luar Rule tetap boleh ada.
- Background per Rule dijalankan setelah Background Feature.
- Desktop: Features panel mengelompokkan scenario per Rule, dengan aksi tambah/rename/hapus Rule dan pindahkan scenario antar Rule.
- `@id-…` tetap di level scenario, jadi histori run nggak terpengaruh kalau scenario dipindah antar Rule.

## Di luar scope

- `waru --replay <recording folder>` dan `scenario.feature` per-rekaman tetap satu scenario. Lint `only_first_scenario` tetap ada. Full Gherkin berlaku untuk `features/<slug>.feature` di project.
- Hook (`Before`/`After`) dan step definition kustom: waru. sengaja punya vocabulary tetap.
- Keyword bahasa selain EN/ID: cukup lewat lang pack.

## Urutan & perkiraan

| Fase | Bergantung pada | Ukuran kira-kira |
|---|---|---|
| 0. Parser + AST | — | besar (refactor 4 jalur + corpus golden) |
| 1. Background step | 0 | sedang |
| 2. Outline + Examples | 0 (1 disarankan) | besar (format run + editor tabel) |
| 3. Tag + CLI `run` | 0 | sedang |
| 4. Deskripsi & komentar | 0 | kecil–sedang |
| 5. Argumen step | 0; vocab setelah 2 | sedang + desain vocab |
| 6. Rule | 0, 1 | sedang |

Fase 1, 3 dan 4 bisa jalan paralel setelah fase 0 merge, karena sentuhannya beda-beda (runner, CLI/tag, composer/editor). Fase 2 sebaiknya setelah fase 1 karena sama-sama mengubah `runnable` dan format hasil run.

## Keputusan yang perlu diambil

1. Format hasil run untuk Outline: satu file per baris, atau satu file dengan `rows`?
2. ~~Sumber kebenaran platform feature~~: tetap `.json` (fase 3).
3. Vocabulary data table / doc string (fase 5): kalimat mana yang mau didukung duluan?
4. Komentar buatan user di editor per-step: tampil di UI (bisa diedit), atau cuma dipertahankan diam-diam?
