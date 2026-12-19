# Rencana: pisahin CLI dan desktop

Status: fase 1, 2 dan 3 selesai · 2026-12-19

## Kondisi sekarang

Satu binary `waru` (crate `waru-desktop`, [main.rs](../crates/waru-desktop/src/main.rs)) sekaligus jadi aplikasi desktop dan CLI. Aplikasinya jalan kalau nggak ada argumen. Kalau ada argumen tertentu, programnya keluar sebelum GPUI start:

| Perintah | Isinya | Dipakai buat |
|---|---|---|
| `waru run …` | run scenario project: filter tag/feature/platform, JUnit, exit code | CI |
| `waru --replay <folder> [serial]` | run scenario dari satu folder rekaman (Evidence lama) | CI / maintenance |
| `waru --rebuild-scenario <folder>` | bikin ulang `scenario.feature` dari `session.json` | maintenance |
| `waru --projects` | daftar project terdaftar dan yang aktif | info |
| `waru --probe [serial]`, `--probe-live` | cek koneksi device dan live view | dev |
| `--smoke-test`, `--smoke-emulators`, `--smoke-live`, `--smoke-ios` | smoke test UI | dev |

Masalahnya:

- **CI harus build GPUI**, padahal CLI nggak pakai UI sama sekali. Build-nya jadi lama dan binary-nya gede. Di Linux juga butuh library grafis, padahal cuma mau run Android.
- **Gabungan device Android + iOS** (`Devices`, [devices.rs](../crates/waru-desktop/src/devices.rs)) ada di crate desktop, jadi CLI terpaksa ikut di situ. Kode boot-nya sendiri udah ada di `waru-android` (`avd.rs`) dan `waru-ios` (`boot`).
- **iOS butuh `idb_companion`.** Sekarang dicari di app bundle, di sebelah executable, atau di Homebrew (`companion.rs`). CLI di luar app bundle cuma nemu kalau ada di Homebrew atau `WARU_IDB_COMPANION` di-set.
- **Peran desktop dan CLI belum jelas**, jadi fitur baru bisa masuk ke dua-duanya tanpa aturan.
- **Project belum siap masuk git.** Project baru nggak dapat `.gitignore`, jadi `runs/` dan `recordings/` ikut ke-commit kalau QA jalanin `git add .`.
- **CLI belum bisa install aplikasi yang mau dites.** Desktop bisa install `.app` ke simulator lewat drag-and-drop (`IosInspector::install_app`). Install APK belum ada di dua-duanya.

## Prinsip

1. **Desktop buat bikin dan merawat test. CLI buat ngejalanin test.**
2. **Satu sumber kebenaran: folder project** (`features/`, `*.json`, `runs/`). Desktop dan CLI nggak punya state sendiri-sendiri.
3. **Satu runner.** Run dari desktop dan CLI pakai `waru-core` yang sama, filter tag yang sama, dan format hasil yang sama. Scenario yang lulus di satu tempat harus lulus juga di tempat lain.
4. **CLI nggak pernah ngubah `.feature` atau config project.** Yang ditulis cuma hasil run dan report.
5. **CLI nggak bergantung ke state desktop.** Di CI nggak ada config waru, jadi folder project dikasih lewat argumen. "Project aktif" cuma jadi fallback buat pemakaian lokal.
6. **Output CLI bisa dibaca orang dan mesin.** Terminal dapat warna dan ⏳. Log CI dan file dapat teks polos. Hasilnya keluar lewat exit code dan report yang jelas.

## Peran

**Desktop, tempat kerja QA.** Interaktif dan visual, buat orang yang lagi ngerancang test. Isinya live view, inspect elemen, rekam, edit, dan debug step yang gagal sambil lihat layarnya.

**CLI, eksekusi tanpa orang.** Tanpa UI dan hasilnya bisa diulang persis, buat CI, cron, atau script. Isinya validasi, run, report, dan exit code.

## Fitur per sisi

| Fitur | Desktop | CLI | Catatan |
|---|---|---|---|
| Live view, inspect elemen | ✅ | – | butuh layar |
| Rekam scenario, Evidence (bug report, cek manual) | ✅ | – | butuh orang |
| Edit scenario, Background, Outline/Examples, popup, mapping app | ✅ | – | CLI cuma baca. Edit manual di IDE tetap boleh |
| Kelola project (bikin, pindah, project aktif) | ✅ | `projects` (baca) | |
| Kelola emulator/simulator (bikin, edit, start, stop) | ✅ | `devices`, `--boot` | CLI cuma lihat daftar device dan boot yang udah ada, nggak bikin AVD |
| Install aplikasi yang mau dites (`.app`, `.apk`) | ✅ drag-and-drop | ✅ `--install` | kode install dipakai bareng, ditaruh di `waru-devices` |
| Cek project tanpa device (lint) | ✅ inline | ✅ `check` | langkah pertama di CI, murah |
| Run satu scenario atau satu baris | ✅ | ✅ `--scenario`, `--row` | |
| Run banyak + filter tag | ✅ Run all + filter panel | ✅ `--tags`, `--feature` | `RunFilter` / `TagExpr` yang sama |
| Progres run | ✅ di layar | ✅ log terminal | |
| Histori run | ✅ ditampilkan | ✅ ditulis | format `runs/` sama |
| Exit code, JUnit XML | – | ✅ | khusus CI |
| Report HTML | ekspor (nanti) | ✅ `--html` | |
| Replay rekaman, rebuild scenario | – | ✅ | maintenance |
| `--probe`, `--smoke-*` | ✅ | – | tool dev, tetap di binary desktop |

## Struktur crate

```
waru-core      Gherkin, project, runner, hasil run, tag, JUnit/HTML      (tanpa UI)
waru-android   adb, AVD, driver Android                                  (tanpa UI)
waru-ios       simctl, idb_companion, driver iOS                         (tanpa UI)
waru-devices   BARU: gabungan Android + iOS (pindahan devices.rs)        (tanpa UI)
waru-cli       BARU: binary CLI                                          (tanpa GPUI)
waru-desktop   aplikasi GPUI, pakai waru-devices
```

Aturan ketergantungan: `waru-cli` dan `waru-desktop` boleh pakai `waru-devices` dan `waru-core`, tapi nggak boleh saling pakai. Logika yang dibutuhin keduanya, kayak daftar run, filter, atau report, ditaruh di `waru-core` atau `waru-devices`.

## Perintah CLI (target)

```
waru check   [<project>]                           lint semua feature; exit 1 kalau ada error
waru run     [<project>] [--feature <slug>] [--scenario <judul|id>] [--row <n|kunci>]
             [--tags <expr>] [--platform android|ios] [--device <serial>] [--boot <nama>]
             [--install <app/apk>]...
             [--junit <file>] [--html <file>] [--keep-others]
waru devices                                       device yang terhubung, AVD, dan simulator
waru replay  <folder rekaman> [serial]             pengganti --replay
waru rebuild <folder rekaman>                      pengganti --rebuild-scenario
waru projects                                      pengganti --projects
```

Exit code dipakai sama di semua perintah: **0** semua lulus, **1** ada scenario atau lint yang gagal, **2** nggak ada yang bisa jalan (argumen salah, project atau feature nggak ada, nggak ada device).

## Fase

### Fase 1: pisahin, tanpa ubah perilaku

**Status: selesai** (branch `feat/waru-cli`). Catatan:
- `waru-cli` (binary `waru`) butuh 96 paket, sedangkan `waru-desktop` 464. `gpui` nggak ada di tree CLI.
- Binary desktop sekarang `waru-desktop`. Flag `run`, `--replay`, `--rebuild-scenario`, dan `--projects` dihapus tanpa masa transisi (keputusan 4). Yang tersisa di desktop cuma `--probe`, `--probe-live`, dan `--smoke-*`.
- `scripts/bundle-macos.sh` naruh `waru` di `waru.app/Contents/MacOS` juga, di sebelah `waru-desktop`, jadi CLI di dalam app nemu `idb_companion` yang dibawa app.
- `Workspace::open_default()` (waru-core) dan `Devices::discover()` (waru-devices) dipakai bareng sama desktop dan CLI.

- Bikin crate `waru-devices`. Pindahin `Devices` dari `waru-desktop/src/devices.rs`, terus desktop pakai crate itu.
- Bikin crate `waru-cli`. Pindahin `run`, `--replay`, `--rebuild-scenario`, dan `--projects` jadi `run`, `replay`, `rebuild`, dan `projects`.
- Di binary desktop, flag lama tetap jalan buat sementara, plus pesan di stderr: "`--replay` pindah ke `waru replay`". `--probe` dan `--smoke-*` tetap di desktop.
- Nama binary: lihat keputusan 1. Kalau binary desktop ganti nama, `scripts/bundle-macos.sh` (`CFBundleExecutable`) dan README ikut diubah.
- `idb_companion` buat CLI: cara nyarinya tetap sama. Docs-nya bilang: install lewat `brew install idb-companion` atau set `WARU_IDB_COMPANION`.

Selesai kalau:
- `cargo build -p waru-cli` nggak nge-compile GPUI. Ini dicek lewat `cargo tree -p waru-cli`, dan `gpui` nggak boleh muncul.
- Run di simulator lewat CLI baru ngasih output, file `runs/`, dan JUnit yang sama kayak sekarang.
- Aplikasi desktop dan smoke test tetap jalan.

### Fase 2: siap buat CI

**Status: selesai** (branch `feat/cli-ci`). Catatan:
- Lint lama (`check_feature`) dibuat buat satu rekaman: cuma scenario pertama yang dicek. `waru check` pakai `Scenario::check_project_feature`, yang ngecek semua scenario. Di situ scenario tanpa step jadi warning, bukan error. `FeatureProblem` sekarang punya `key` dan `is_warning()`.
- `waru run` berhenti dengan exit 1 sebelum nyentuh device kalau check nemu error di feature yang dijalankan.
- `--row` wajib pakai `--scenario`. Baris bisa dipilih lewat nomor urutnya di antara semua baris outline (bukan per tabel), heading-nya, atau key-nya.
- `--boot`: kalau target-nya udah nyala, dipakai apa adanya dan nggak dimatiin di akhir. Kalau ada beberapa simulator dengan nama sama, yang lagi nyala dipilih duluan, terus runtime paling baru.
- Install `.apk` baru dibikin (`AdbInspector::install_apk`, `adb install -r`) dan dipakai juga waktu file di-drop ke desktop.
- `.gitignore` ditulis waktu bikin project dan waktu buka project (`Workspace::activate`). Kalau udah ada, file-nya nggak diubah.
- Sekalian dibenerin: nama runtime simulator dulu kebaca `iOS 17 5`, sekarang `iOS 17.5` (kelihatan juga di pemilih simulator desktop). Terus, CLI sekarang berhenti diam-diam kalau pipe-nya ditutup (`waru … | head`), nggak panic lagi.
- Dites di device: `--boot` AVD Android dari keadaan mati dan yang udah nyala, install `.apk` di AVD, boot simulator iOS yang mati, install `.app`, dan pakai simulator yang udah nyala. Kalau salah satu `--install` beda platform, nggak ada app yang di-install (semua dicek dulu).

- `waru check`: jalanin `Scenario::check_feature` ke semua feature. Error dan warning dicetak dengan `file:baris`, dan exit 1 kalau ada error. `waru run` juga jalanin check dulu dan berhenti kalau ada error.
- `--scenario <judul|id>` dan `--row <nomor|kunci>`: filter tambahan di `RunFilter`.
- Pesan error yang ngebantu:
  - Folder bukan project: "`<path>` bukan folder project waru (nggak ada waru.project.json); `waru projects` menampilkan daftarnya."
  - Feature nggak ada: "feature `checkout` nggak ada; project ini punya: setting, login-user."
  - Nggak ada scenario yang cocok: sebutin alasannya, apakah platform feature-nya beda, filter tag-nya nggak cocok, atau scenario-nya belum punya step.
- `waru devices`: daftar device yang terhubung dan statusnya, AVD, dan simulator.
- `--boot <nama AVD/simulator>`: boot kalau belum nyala, tunggu sampai ready, jalanin run, terus matiin lagi kalau tadi CLI yang nyalain.
- `--keep-others`: jangan matiin emulator atau simulator lain. Default-nya tetap dimatiin, sama kayak di desktop.
- `--install <path>` (boleh lebih dari sekali): install aplikasi ke device sebelum run. `.app` buat simulator iOS (pakai `install_app` yang udah ada), `.apk` buat Android (`adb install -r`, ini baru). Kalau platform file-nya nggak cocok sama device-nya, CLI berhenti dengan exit 2. Install APK juga dikasih ke desktop lewat drag-and-drop.
- `.gitignore` di project: `Project::create` nulis `.gitignore` berisi `runs/` dan `recordings/`, kalau belum ada. Project lama dapat `.gitignore` waktu dibuka di desktop (cuma kalau file-nya belum ada, isi yang udah ada nggak diubah). `waru check` kasih warning kalau `runs/` kelacak git.

Selesai kalau:
- Di project yang nggak punya device, `waru check` lulus atau gagal dengan benar.
- `waru run --boot "iPhone 16 Pro Max" --install MyApp.app` jalan dari keadaan simulator mati dan aplikasi belum ter-install. Hal yang sama dicek buat AVD + `.apk`.
- Project baru dan project lama yang dibuka di desktop punya `.gitignore`, dan `git status` setelah run tetap bersih.
- Tiap pesan error di atas punya test.

### Fase 3: report dan contoh CI

**Status: selesai** (branch `feat/html-report`), kecuali contoh CI belum dijalanin di CI beneran. Catatan:
- `waru-core/src/report.rs` (`RunReport`, `html`). Hasilnya satu file HTML tanpa script dan tanpa apa pun yang di-load dari luar. Isinya: verdict, ringkasan, bar lulus/gagal, kasus per feature (yang gagal kebuka sendiri), tiap step (Background ditandain), step yang belum jalan, plus filter "Show failed only" (CSS, tanpa JS). Ikut mode terang/gelap sistem.
- Screenshot diambil CLI lewat `Devices::screenshot` setelah step gagal, cuma kalau ada `--html`. Ukurannya dikecilin jadi JPEG lebar 390 dan ditanam di HTML. Runner nggak diubah.
- `JunitCase` dapat `steps`, `background`, `not_run`, `screenshot`. Dipakai bareng sama JUnit dan HTML.
- Panduan dan contoh: [ci.md](ci.md), isinya alur QA → CI, kebutuhan job per platform, GitHub Actions iOS dan Android, plus GitLab CI.
- Belum dicoba: contoh workflow di CI beneran, dan build `waru-cli` di Linux.

- `--html <file>`: satu file HTML mandiri yang bisa dibuka tanpa server. Isinya ringkasan per feature, step dengan ✓/✗ dan durasinya, plus screenshot di step yang gagal. Screenshot-nya butuh runner nyimpan gambar waktu step gagal, dan ini perlu dicek dulu.
- Alur QA → CI di docs: bikin scenario di desktop, commit `waru.project.json` dan `features/`, push, terus CI ngejalanin `waru check` dan `waru run`.
- Contoh konfigurasi di docs:
  - GitHub Actions di runner macOS: install idb-companion, `waru check`, `waru run --boot … --install … --junit --html`, upload artifact, test reporter.
  - GitLab CI: `artifacts: reports: junit:`.
  - Android di runner Linux pakai emulator dari CI (misalnya android-emulator-runner).
- Kalau keputusan 2 milih import: desktop bisa buka hasil CI.

Selesai kalau contoh GitHub Actions-nya jalan di repo contoh, dan report HTML kebuka dan kebaca tanpa koneksi internet.

## Di luar scope

- CLI buat rekam atau edit scenario. Itu tugas desktop.
- Run paralel di banyak device sekaligus. Bisa ditambah nanti di atas `plan_run`.
- Server atau dashboard hasil run.
- Run di device fisik iOS.

## Keputusan yang perlu diambil

1. ✅ **Nama binary:** CLI `waru`, desktop `waru-desktop`. Saran awal: CLI jadi `waru` (yang diketik orang di terminal dan CI), sedangkan desktop jadi `waru-desktop` di dalam `waru.app`. Konsekuensinya, script bundle dan README ikut berubah. Opsi lain: CLI `waru-cli` dan desktop tetap `waru`.
2. **Hasil run di CI.** Saran: cukup jadi artifact (JUnit, HTML, dan `runs/` kalau perlu), sedangkan histori di desktop tetap lokal (`runs/` di-gitignore). Opsi lain: desktop bisa import folder hasil CI, atau `runs/` di-commit.
3. **Boot device di CI.** Saran: dukung dua-duanya, device yang dinyalain CI sendiri dan `--boot` dari CLI.
4. ✅ **Flag lama di binary desktop:** langsung dihapus. (Saran awal: tetap jalan dengan peringatan selama satu rilis.)
5. **Distribusi CLI.** Opsi: `cargo install --path crates/waru-cli`, binary di GitHub Releases, atau Homebrew tap. Saran: mulai dari `cargo install`, terus tambah GitHub Releases waktu fase 3.

## Urutan & perkiraan

| Fase | Isi | Perkiraan |
|---|---|---|
| 1 | crate `waru-devices` + `waru-cli`, perintah dipindah | kecil–sedang |
| 2 | `check`, `--scenario`/`--row`, pesan error, `devices`, `--boot` | sedang |
| 3 | `--html`, contoh CI | sedang |

Fase 1 harus duluan karena semua yang lain dibangun di atasnya. Fase 2 dan 3 bisa dikerjain bergantian.
