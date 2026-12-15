# waru. — MVP 0 Verification

9 Desember 2026. Implementasi awal inspector Android tersedia dalam Cargo workspace di folder ini.

## Environment

| Komponen | Versi / target |
|---|---|
| Host | macOS 26.5.2, Apple Silicon |
| Rust | 1.100.1 |
| GPUI | 0.2.2, dipin dengan Cargo.lock |
| ADB | Platform Tools 37.0.0-14910828 |
| Device | emulator-5554, sdk_gphone64_arm64, Android 16 |
| Layar yang diuji | Android launcher, package com.google.android.apps.nexuslauncher |

## Build dan checks

| Check | Hasil |
|---|---|
| `cargo build --workspace --offline` | Passed |
| `cargo test --workspace --offline` | Passed: 10 tests, 0 failures |
| `cargo clippy --workspace --all-targets --offline -- -D warnings` | Passed |
| `cargo fmt --all -- --check` | Passed |
| `waru --smoke-test` | Passed; demo window dibuka, dirender dan ditutup otomatis |

Test core/adapter mencakup parsing XML, missing/unknown attributes, invalid bounds, DTD/malformed XML, hierarchy kosong, device state, PNG invalid, process timeout/cancel/output limit, transform koordinat/letterboxing, hit-test overlap dan capture parsial.

Smoke GPUI memanggil handler picking memakai koordinat hasil layout, memeriksa selected node dan overlap candidates, merender properties/overlay, lalu memeriksa tree selection, stale gating, late completion dan selection reset setelah refresh. Ini tidak menggantikan pengujian klik manual/native input atau pemeriksaan screenshot visual. Clipboard tidak diubah oleh smoke test.

Dependency transitif `block` dan `proc-macro-error2` menghasilkan pemberitahuan future Rust compatibility dari Cargo. Build dan checks pada toolchain saat ini berhasil.

## Probe Android nyata

Command: `./target/debug/waru --probe emulator-5554`.

```text
Devices: 1
Capture finished after 6.71s
Screenshot: 720 × 1280 pixels
Hierarchy: 28 nodes, rotation Some(0)
Nodes with resource ID: 20
Nodes with text/content description: 10
Mapping available (portrait): true
Capture duration: 6.71s
```

Probe memakai adapter dan coordinator yang sama dengan desktop, termasuk parsing XML dan decoding PNG. Angka 6,71 detik berasal dari satu run berhasil dan belum merupakan benchmark. Satu percobaan sebelumnya terkena timeout; penyebabnya belum dipastikan. Jalur error/timeout tersedia dan tidak dipresentasikan sebagai capture berhasil.

Build desktop terakhir juga menyelesaikan capture melalui UI: `hierarchy=100, screenshot=true, duration=3.41s`. Saat pengecekan fokus device sesudahnya, aplikasi yang terbuka adalah Chrome (`com.android.chrome`). Ini memverifikasi jalur background capture sampai state desktop; ketepatan overlay secara visual tetap belum diperiksa.

File XML spike sementara dibersihkan. Probe aplikasi tidak menyimpan screenshot atau hierarchy ke disk. Screenshot ADB langsung juga berhasil pada diagnosis terpisah.

## Belum diverifikasi

- Detail hierarchy pada build aplikasi target; probe awal memakai launcher Android, sedangkan pengecekan desktop berikutnya dilakukan saat device digunakan untuk Chrome.
- Ketepatan highlight secara visual dan klik manual pada semua panel. Pengambilan screenshot window macOS tidak tersedia di sesi ini.
- Clipboard lewat interaksi manual, banyak device sekaligus, physical device, disconnect/unauthorized pada device nyata.
- Landscape/rotation nonzero: picking/highlight sengaja dinonaktifkan pada MVP ini.
- Target OS lain, runtime-shaders, release packaging dan distribusi .app.

## Cara mencoba

Build desktop terakhir dibuka pada akhir implementasi. Navigasikan aplikasi lewat emulator, lalu gunakan **Refresh screen** pada waru. untuk mengambil snapshot baru. Pilih node dari tree atau screenshot, lalu gunakan **Copy** atau **Copy JSON**.

Untuk menjalankan ulang:

```sh
cargo run -p waru-desktop
```

Panduan lengkap ada di [README](README.md).

## Live emulator dan recorder (9 Desember 2026, lanjutan)

| Check | Hasil |
|---|---|
| `waru --probe-live emulator-5554` | Passed: 720 × 1280, rotation 0, frame pertama 0,24 dtk |
| `waru --smoke-live` | Passed 3× berturut-turut setelah dua perbaikan di bawah |
| Evidence video (run terakhir) | `video_status=complete`, 147 frame / 9,8 dtk (15 fps), log encoder kosong |
| `cargo test`, `clippy -D warnings`, `fmt --check`, `--smoke-test` | Passed |

Perbaikan yang dilakukan:

- **Panic di preview** (`preview.rs`). Saat pindah ke Inspect sebelum screenshot snapshot tersedia, `render_image` masih terisi sementara ukuran gambar `None`. Akibatnya `unwrap()` panic. Sekarang preview tidak menggambar apa pun sampai ukuran tersedia.
- **Encoder tertinggal dari clock 15 fps** (`recording.rs`). Satu frame BGRA berukuran ±3,7 MB ditulis ke pipe non-blocking berbuffer ±64 KB dengan sleep 2 ms setiap `WouldBlock`, sehingga satu frame butuh lebih dari 66 ms. Sleep diganti `poll(POLLOUT)`. Sebelum perbaikan, video hanya 1,7 dtk dari sesi 16,9 dtk.
- Log capture sekarang menampilkan pesan error hierarchy/screenshot, bukan hanya `0`.

Catatan: satu run sebelum perbaikan encoder menghasilkan hierarchy gagal; penyebabnya tidak tercatat karena log lama belum menampilkan error. Pada tiga run berikutnya hierarchy berhasil (266 node), tetapi durasinya bervariasi 2,5–22 dtk. Belum diverifikasi: interaksi klik manual pada window, device fisik, rotation selain 0, dan sesi rekaman panjang.

## Manual test lewat UI dan pemetaan target elemen (9 Desember 2026)

Dua sesi dijalankan lewat window waru. (klik/drag di preview, tombol Back, Send text, Inspect, Assert visible, Stop & save) pada `emulator-5554`.

| | Sesi 1 (sebelum perbaikan) | Sesi 2 (sesudah perbaikan) |
|---|---|---|
| Video | complete, 364 dtk, 15 fps | complete, 310 dtk, 15 fps |
| Aksi dengan target elemen | 1 dari 8 | 5 dari 8 (dicek terhadap frame video) |
| Langkah Gherkin | 1 | 5, termasuk `Maka teks "Settings isn't responding" terlihat` |

**Penyebab target hilang:** target hanya dipakai jika hierarchy berumur di bawah 5 detik, dihitung sejak dump *dimulai*. Di emulator ini, `uiautomator dump` sendiri butuh 3,4–4,9 dtk saat idle dan 10–24 dtk saat sibuk, sehingga hierarchy hampir selalu sudah kedaluwarsa saat dipakai. Selain itu, dump diulang setiap 2 dtk selama perekaman.

**Perbaikan:**
- Validitas ditentukan secara visual oleh `LiveFrame::same_screen`. Status bar diabaikan, dan perubahan kurang dari 0,5% sampel (misalnya caret) dianggap sama.
- Hierarchy hanya diterima jika frame di awal dan di akhir dump sama.
- Target dipakai hanya jika frame saat tap masih sama dengan frame hierarchy tersebut.
- Dump ulang hanya dilakukan bila layar berubah.
- Header preview menampilkan `elements mapped`, `mapping elements…` atau `waiting for a stable screen`.
- Live smoke sekarang mensyaratkan `elements mapped` tercapai.

**Bug UI lain yang diperbaiki:** kolom input di tab Session menyusut menjadi kotak kecil; status tetap "Waiting for the first native frame" walaupun frame sudah tampil.

**Masih terbuka:**
- Swipe dan tombol Back (`GoBack`) tercatat beserta targetnya, tetapi generator skenario belum membuat langkah Gherkin untuk keduanya.
- Tap yang dilakukan sebelum `elements mapped` tetap tercatat sebagai koordinat.
- Aplikasi Settings di emulator ini beberapa kali ANR. Beban dump hierarchy berkurang setelah perbaikan, tetapi penyebab ANR belum dipastikan.

## Beban dump hierarchy dan ANR saat merekam (9 Desember 2026)

Pengukuran CPU guest diambil dari `/proc/stat` dan `/proc/<pid>/stat` selama 50 dtk, sementara skrip adb menavigasi dengan tempo QA: buka Settings, scroll, Back, Home, dan app drawer setiap ±2 dtk. Emulator memiliki 6 vCPU, sehingga batas maksimumnya 600%. ANR dihitung dari `dumpsys dropbox`.

| Kondisi | CPU guest | system_server | ANR baru |
|---|---|---|---|
| Navigasi saja, tanpa waru (3 run) | 453–541% | 53–173% | 1, 1, 1 |
| + dump tiap 2 dtk (kebijakan awal) | 534% | 237% | 0; hanya 4 dump selesai dalam 62 dtk |
| + waru merekam, dump setelah layar diam tanpa pembatalan | 577% | 257% | 4 |
| + waru merekam, dump dibatalkan saat layar berubah atau ada input (2 run) | 527–557% | 81–146% | 0, 1 |

Temuan:

- **Dump saat layar beranimasi sangat berat.** Saat animasi dibuka-tutup tanpa stream, system_server mencapai 101–368% dan hanya 1 dump yang selesai dalam 20 dtk. Saat layar diam, 10 dump selesai dengan tambahan beban ±20%.
- **Dump yang timeout tetap berjalan di device.** Menghentikan adb di host tidak menghentikan `uiautomator`. Proses itu juga tidak bisa dicocokkan lewat argumennya karena `app_process` mengganti nama dirinya.
- **Emulator ini sudah kelebihan beban tanpa waru.** Navigasi biasa saja sudah memicu ANR, dengan surfaceflinger 188–336% dan sebagian besar di kernel. Pengukuran live stream (720p maupun 360p) tidak konsisten, jadi stream tidak diubah.

Perbaikan:

- Dump di latar hanya dimulai setelah layar tampak sama selama ≥1 dtk.
- Dump dibatalkan begitu layar berubah, ada input dari waru, atau live dihentikan.
- Batas waktu dump 10 dtk, dengan jeda 2→4→8 dtk setelah dump gagal atau dibuang.
- Dump yang dibatalkan atau timeout dihentikan di device lewat PID-file (`echo $$ > …pid; exec uiautomator dump …`). Hanya proses milik waru yang dihentikan, dan hanya saat dump terputus, untuk menghindari PID yang sudah dipakai ulang.
- Setiap dump dicatat di stderr sebagai `[waru] element map …`.
- `WARU_PROBE_SECS=<n>` pada `--probe-live` menahan stream selama n dtk lalu melaporkan fps (diagnostik).

Saat navigasi terus-menerus, tidak ada dump yang berhasil, sehingga tap tercatat sebagai koordinat. Begitu pengguna berhenti, layar terpetakan dalam 2,6–4,2 dtk. Penyebab dasarnya adalah biaya `uiautomator dump`: setiap dump memulai proses baru dan menyambungkan UiAutomation dari awal. Solusi strukturalnya adalah helper di device dengan sesi UiAutomation yang tetap tersambung, seperti pendekatan Appium UiAutomator2 server. Solusi itu dikerjakan di bagian berikut.

## Helper hierarchy persisten (9 Desember 2026)

`uiautomator dump` per-pemanggilan diganti helper di device (`crates/waru-android/helper`). Helper berupa jar dex kecil yang dijalankan sekali per device lewat `adb shell -T … app_process`. Satu koneksi UiAutomation tetap terbuka, dan dump dilayani lewat stdin/stdout. XML-nya identik atribut demi atribut dengan `uiautomator dump` (diperiksa di launcher, 28 node, dan Settings, 57 node), jadi `parse_hierarchy` tidak berubah. Bila helper tidak bisa dipasang atau koneksinya ditolak (mis. Appium/Maestro sedang tersambung), waru. kembali ke `uiautomator dump` selama 60 dtk. `WARU_HIERARCHY=dump` memaksa jalur lama.

Keputusan desain yang didasarkan pada pengukuran:

- **Tanpa berlangganan event aksesibilitas (`eventTypes = 0`, API 34+).** Dengan event default (`TYPES_ALL_MASK`), system_server naik dari 29% ke 96% selama koneksi terbuka. App terus mengirim event, dan system_server meneruskannya ke helper. Cache dibersihkan sebelum tiap dump, jadi event tidak diperlukan. Kesegaran hasil diperiksa: setelah scroll dan pindah app, dump berikutnya langsung mencerminkan layar baru.
- **Tidak menunggu idle.** `uiautomator dump` memanggil `waitForIdle` yang membebani saat layar beranimasi. waru. sudah memeriksa bahwa frame sebelum dan sesudah dump sama.
- **Startup di thread sendiri (batas 15 dtk), terlepas dari deadline dump.** Startup yang timeout tidak memicu fallback, hanya jeda 5 dtk. Saat emulator kelebihan beban, fallback ke `uiautomator dump` justru menaikkan system_server (terukur 343%).
- **Dump yang dibatalkan atau timeout tidak membunuh sesi.** Balasan yang terlambat dibaca dan dibuang oleh permintaan berikutnya. Helper keluar sendiri saat stdin ditutup, setelah 60 dtk tanpa permintaan, atau bila satu dump macet >15 dtk. waru. hanya menghentikan klien adb miliknya sendiri, bukan proses di device.

Latensi dan biaya per dump, layar Settings diam, dump beruntun selama 30 dtk (`cargo run -p waru-android --example hierarchy_bench`):

| Kondisi emulator | Jalur | Dump/30 dtk | Median | CPU guest di atas idle |
|---|---|---|---|---|
| Ringan | `uiautomator dump` | 14 | 2.176 ms | ≈0,32 CPU-dtk per dump |
| Ringan | helper | 612 | 17 ms | ≈16 CPU-ms per dump |
| Berat | `uiautomator dump` | 6 | 3.826 ms | ≈12 CPU-dtk per dump |
| Berat | helper | 274 | 104 ms | ≈0,15 CPU-dtk per dump |

Startup helper: 0,3–0,6 dtk bila jar sudah terpasang dan emulator tenang, 2,5–4,8 dtk saat sibuk. Dump pertama setelah connect bisa 0,4–4,8 dtk karena app baru mulai melayani aksesibilitas.

Perekaman waru. (`--smoke-live` dengan `WARU_SMOKE_HOLD_SECS=62`) sambil skrip navigasi yang sama berjalan 60 dtk. CPU diukur dari `/proc` selama 50 dtk, dan ANR dihitung dari `dumpsys dropbox`. Pasangan dijalankan berselang-seling karena beban emulator berubah-ubah sepanjang sesi: surfaceflinger 98–321% tanpa perubahan apa pun dari waru.

| Run (binary final, pasangan berurutan) | system_server | ANR baru | Map berhasil / dibuang / gagal |
|---|---|---|---|
| helper | 23% | 0 | 13 / 0 / 0 (median 0,0 dtk) |
| `uiautomator dump` | 87% | 3 | 1 / 9 / 0 (2,4 dtk) |
| helper | 102%* | 0 | 11 / 2 / 1 (0,1 dtk) |
| `uiautomator dump` | 55%* | 0 | 1 / 12 / 1 (2,7 dtk) |

\* Pada dua run ini, CPU surfaceflinger yang terukur melebihi total CPU guest, sehingga sampel `/proc` tidak konsisten. Angka CPU-nya hanya indikatif.

Run sebelumnya (helper sebelum startup asinkron dan tanpa jeda timeout) memberi pola yang sama: helper 6–14 map berhasil per run, jalur lama 1 map per run (umumnya diambil sebelum navigasi mulai), dengan system_server helper 42–118% vs jalur lama 29–304%. ANR terjadi di kedua jalur (0–3 per run) dan juga muncul saat navigasi tanpa waru, jadi ANR belum bisa dipisahkan dari beban dasar emulator.

Temuan:

- **Tap saat navigasi terus-menerus kini bisa tercatat dengan elemen.** Dengan helper, layar terpetakan dalam ±0,1 dtk setelah syarat diam 1 dtk terpenuhi, sebelum aksi berikutnya pada tempo QA ±2 dtk.
- **Saat emulator kelebihan beban, helper juga melambat.** IPC aksesibilitas ke app yang sedang tersendat bisa timeout 5 dtk per panggilan, sehingga muncul `null root node` atau dump 4–10 dtk. Ini bukan biaya startup proses, melainkan app yang tidak responsif. Dalam kondisi ini `screencap` pun timeout.
- **Smoke dengan hold kadang gagal di jalur mana pun.** Kegagalannya selalu di akhir, ketika capture Inspect mendapat `null root node` atau `screencap` timeout karena device kelebihan beban. `--smoke-live` biasa lolos dengan helper maupun dengan `WARU_HIERARCHY=dump`.

Masih terbuka:

- Selama helper tersambung, tool lain yang memakai UiAutomation tidak bisa tersambung. Koneksi dilepas setelah 60 dtk tanpa permintaan atau saat waru. keluar.
- Di device API <34, cache tidak bisa dibersihkan, sehingga helper tetap berlangganan event (`TYPES_ALL_MASK`) dan menanggung beban system_server yang lebih tinggi. Belum diuji di device API <34.
- `SETTLE` tetap 1 dtk. Dengan helper, nilai ini bisa diturunkan, tetapi belum diukur.
- Jar helper versi lama dan berkas `waru-*.xml`/`.pid` sisa proses waru. yang terhenti mendadak tetap tertinggal di `/data/local/tmp`.

