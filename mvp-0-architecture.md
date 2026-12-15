# waru. — MVP 0 Architecture

**People change. Knowledge stays.**

One context. Connected work. Verified software.

**Status:** Proposed architecture v0.1 — 9 Desember 2026  
**Scope:** Android device inspector, desktop macOS dengan Rust + GPUI.  
**Related:** [Hasil implementasi dan verifikasi awal](mvp-0-verification.md)

## 1. Tujuan dan batas MVP

Pengguna memilih device Android yang sudah terhubung, mengambil screenshot dan UI hierarchy, memilih elemen, melihat properties dan menyalin nilainya. Inspector harus menjelaskan ketika data tidak tersedia atau tidak dapat dipetakan ke gambar.

MVP 0 selesai ketika pengguna bisa inspect layar aplikasi target tanpa membaca output ADB/XML secara manual.

Termasuk:

- Daftar device, status koneksi dan pilihan satu device aktif.
- Refresh manual untuk screenshot dan accessibility hierarchy.
- Preview screenshot, tree yang bisa expand/collapse, panel properties.
- Pemilihan node dari tree dan pemilihan kandidat node lewat klik screenshot.
- Highlight bounds, copy individual property dan copy properties sebagai JSON.
- Error/retry, timestamp capture, serta status partial/stale yang terlihat.

Ditunda: tap/swipe/input ke device, live streaming, recorder, selector generation, assertions, replay, test management/CI integration, iOS, Web, feature memory, database dan shared backend. Klik preview hanya memilih node di inspector. Navigasi aplikasi tetap dilakukan di emulator/device.

Host awal macOS. Target awal default display pada satu emulator Android yang disepakati. Device fisik yang sudah authorized dapat ditemukan melalui ADB, tetapi baru disebut didukung setelah diuji. Pairing Wi-Fi, instalasi APK dan menjalankan emulator belum menjadi fitur MVP.

## 2. Keputusan arsitektur

| Keputusan | Alasan |
|---|---|
| GPUI untuk desktop | Sesuai arah produk; state dan rendering tetap di main/UI thread |
| Rust core tanpa dependency GPUI | Parsing, capture policy dan hit testing dapat diuji tanpa window |
| ADB subprocess sebagai transport awal | Memakai Platform Tools existing; belum membutuhkan custom device agent |
| UIAutomator XML untuk hierarchy | Memulai dari accessibility tree yang tersedia pada device |
| Satu device dan satu capture aktif | Menghindari hasil yang tertukar dan command yang saling tumpang tindih |
| Refresh manual | Scope awal cukup untuk inspect; belum menjanjikan hierarchy real-time |
| In-memory snapshot | Belum memerlukan database atau penyimpanan histori |
| Tiga crate dalam satu Cargo workspace | Memisahkan UI, domain dan Android adapter tanpa service terpisah |

GPUI masih pre-1.0. Pin versi/revision yang lolos build macOS dan commit Cargo.lock saat implementasi; jangan memakai dependency wildcard. Library XML/PNG/error handling dipilih saat bootstrap dan mengikuti versi yang dapat dibangun.

## 3. Komponen dan dependency

```mermaid
flowchart TD
  User[Pengguna] --> UI[waru-desktop: GPUI views dan InspectorState]
  UI --> Core[waru-core: capture coordinator dan domain model]
  Core --> Port[DeviceInspector port]
  Android[waru-android: ADB adapter dan XML normalization] -. implements .-> Port
  Android --> Process[Command executor: timeout, cancel, output limits]
  Process --> ADB[Android SDK adb]
  ADB --> Device[Android default display]
  Device --> Raw[PNG dan UIAutomator XML]
  Raw --> Android
  Core --> Snapshot[Immutable snapshot / capture outcome]
  Snapshot --> UI
```

Dependency compile-time: `waru-desktop → waru-core`, `waru-desktop → waru-android`, `waru-android → waru-core`. Desktop merakit adapter konkret dan memberikannya kepada coordinator. Core mendefinisikan port; core tidak mengimpor adapter Android.

| Modul | Tanggung jawab |
|---|---|
| Desktop composition | Bootstrap GPUI, resolve konfigurasi ADB dan buat coordinator/adapter |
| InspectorState | Device terpilih, request generation, capture state, snapshot dan selection |
| Device picker | Daftar device dan status ready/offline/unauthorized |
| Preview | Render gambar, transform koordinat dan overlay bounds |
| Hierarchy tree | Tree rows, expansion state, selection dan reveal selected node |
| Properties | Raw attributes + normalized fields, copy text/JSON |
| Core coordinator | Capture lifecycle, identitas request dan validasi pasangan capture |
| Core geometry | Bounds, viewport transform dan daftar kandidat hit test |
| Android adapter | Enumerasi device, capture PNG/XML dan normalisasi Android data |
| Command executor | Spawn proses, drain stdout/stderr, deadline, cancel, kill/reap dan batas output |

Command ADB dan XML tidak diproses di event handler rendering. Kerja blocking berjalan di worker/background task; completion diterapkan ke state GPUI melalui UI task. GPUI entity tidak dibawa langsung ke worker.

## 4. Data model dan kontrak

Berikut kontrak konseptual, belum berupa API Rust final.

```text
DeviceDescriptor
  serial, model?, connection_state

DeviceSession
  serial, session_generation

CaptureRequest
  session, request_id, deadline

CaptureOutcome
  request_identity
  screenshot: Result<CapturedImage, CaptureError>
  hierarchy: Result<CapturedHierarchy, CaptureError>
  mapping_status: Supported | Unverified | Unsupported(reason)
  warnings[]

CapturedImage
  encoded_png, width_px, height_px
  capture_started_at, capture_finished_at

CapturedHierarchy
  nodes[], roots[], rotation?
  capture_started_at, capture_finished_at
  source = AndroidAccessibility

UiNode
  id: snapshot-local node index
  parent_id?, child_ids[]
  text?, content_description?, resource_id?, class_name?, package_name?
  bounds?: Rect in device display pixels
  clickable?, enabled?, focusable?, focused?, selected?
  checkable?, checked?, scrollable?, password?
  raw_attributes: map<string, string>

InspectionSnapshot
  session, request_id, image, hierarchy
  mapping_status, warnings, capture time range

Selection
  snapshot_request_id, node_id
```

Node ID hanya berlaku pada snapshot tersebut. Resource ID bisa kosong atau berulang, sehingga tidak dipakai sebagai primary key. Atribut yang tidak dikirim driver tetap unknown, tidak otomatis false. Atribut tambahan disimpan agar parser tidak membuang informasi baru.

Port minimal: `list_devices`, `capture_screenshot(session)`, `capture_hierarchy(session)` dan operasi cancellation. Coordinator menggunakan port untuk membentuk satu capture outcome. Fake implementation mengembalikan fixture yang sama untuk pengujian tanpa device.

## 5. Android transport

Resolve executable ADB dari konfigurasi eksplisit, lalu lokasi SDK dari environment, lalu PATH. Bila tidak ditemukan, tampilkan kebutuhan Platform Tools dan pilihan path. Jangan mengunduh ADB atau mengubah konfigurasi mesin otomatis.

Rencana command, harus dibuktikan pada target pilot:

```text
adb devices -l
adb -s <serial> exec-out screencap -p
adb -s <serial> shell uiautomator dump /data/local/tmp/waru-<request-token>.xml
adb -s <serial> exec-out cat /data/local/tmp/waru-<request-token>.xml
adb -s <serial> shell rm -f /data/local/tmp/waru-<request-token>.xml
```

Pembaruan 9 Desember 2026: jalur utama hierarchy kini helper di device (`crates/waru-android/helper`) yang dijalankan sekali per device lewat `adb -s <serial> shell -T CLASSPATH=/data/local/tmp/waru-helper-<hash>.jar app_process …` dan melayani dump lewat stdin/stdout dengan satu koneksi UiAutomation. Urutan command di atas tetap menjadi fallback bila helper tidak bisa dipasang atau tersambung.

Token dibuat aplikasi dari karakter aman dan tidak berasal dari input bebas. Setiap command device memakai serial eksplisit. Jalankan executable dengan argument array; tidak menggunakan host shell. Path remote hanya dari template internal tersebut.

Gunakan uncompressed hierarchy secara default untuk mempertahankan node yang disediakan dump. Output status dump terpisah dari XML yang dibaca dari file. Keberhasilan ditentukan dari exit status, output dan parsing; exit code saja tidak cukup. File unik mencegah pembacaan dump lama ketika capture gagal. Cleanup best effort saat selesai, gagal atau cancel; jangan menghapus file milik tool lain.

Default awal yang configurable: timeout enumeration 5 detik, PNG 10 detik, dump 20 detik, read/cleanup 5 detik; deadline keseluruhan capture 45 detik. Nilai disesuaikan lewat pengukuran, bukan janji latency. Batasi output XML/PNG dan decoded image allocation; data di luar batas dilaporkan secara eksplisit. Nonaktifkan XML external entity resolution.

Tidak menjalankan `adb kill-server` untuk recovery karena server bisa dipakai tool lain. Host process yang dihentikan belum tentu menghentikan pekerjaan remote; cancellation harus menandai hasil invalid dan tidak memulai capture berikutnya sampai local worker selesai serta cleanup terbatas dicoba.

## 6. Capture lifecycle dan konsistensi

```mermaid
sequenceDiagram
  participant U as Pengguna
  participant V as GPUI state
  participant C as Coordinator / worker
  participant A as Android adapter
  U->>V: Pilih device / Refresh
  V->>V: Buat session generation + request ID
  V->>C: Capture request
  C->>A: Capture hierarchy + timing/rotation
  A-->>C: Parsed tree atau error
  C->>A: Capture screenshot + timing/dimensions
  A-->>C: PNG atau error
  C->>C: Validasi geometry dan capture outcome
  C-->>V: Outcome dengan identitas request
  V->>V: Terapkan hanya jika request/session masih aktif
  V-->>U: Preview/tree atau partial/error
```

Capture serial dipilih agar perilaku awal mudah diperiksa. Screenshot dan hierarchy tetap diambil pada waktu berbeda; snapshot adalah pasangan best effort, bukan capture atomik. Tampilkan rentang waktu dan minta layar diam saat refresh. Animasi/perpindahan layar dapat menyebabkan mismatch meski dimensi sama.

Refresh dinonaktifkan selama capture; Cancel tetap tersedia. Pergantian device membatalkan request, menaikkan generation dan mengosongkan selection. Completion dari request lama dibuang, termasuk decode gambar yang terlambat.

Hasil baru mengganti pasangan snapshot sekaligus. Bila hanya satu komponen berhasil, tampilkan hasil sebagai partial dengan highlight/picking nonaktif. Jangan memasangkan screenshot baru dengan tree lama. Snapshot sebelumnya boleh dipertahankan sebagai tampilan stale yang jelas, dengan interaksi selection nonaktif selama refresh/gagal.

| State | Tampilan dan tindakan |
|---|---|
| NoAdb / NoDevice | Petunjuk setup atau refresh daftar device |
| DeviceUnavailable | Offline/unauthorized; pilih device lain atau perbaiki koneksi |
| Idle | Device ready, belum ada snapshot |
| Capturing | Progress tahap capture dan Cancel |
| Ready | Preview/tree/properties dengan timestamp |
| Partial | Komponen yang tersedia terlihat; overlay/picking nonaktif |
| Failed | Alasan dan Retry; snapshot lama ditandai stale bila dipertahankan |

## 7. Koordinat, highlight dan pemilihan node

Simpan bounds dalam pixel koordinat display yang diberikan hierarchy. Screenshot menjadi dasar ukuran gambar; ukuran viewport GPUI menggunakan logical pixels. Density Android tidak dikalikan ulang.

Untuk gambar berukuran `W × H` dan area preview `Vw × Vh`:

```text
scale = min(Vw / W, Vh / H)
offset_x = preview_origin_x + (Vw - W * scale) / 2
offset_y = preview_origin_y + (Vh - H * scale) / 2

image_x = (pointer_x - offset_x) / scale
image_y = (pointer_y - offset_y) / scale

view_rect = image_rect * scale + offset
```

Gunakan satu transform untuk rendering gambar, overlay dan inverse picking. Klik pada letterbox diabaikan. Bounds malformed, zero-area atau sepenuhnya di luar gambar tidak ikut hit test. Tree/properties tetap dapat menampilkan node tersebut dengan alasan tanpa highlight.

MVP tidak crop system bars. Portrait/landscape hanya dinyatakan didukung setelah mapping divalidasi pada target. Rotasi selama capture, koordinat yang tidak dapat diverifikasi, multi-display dan transform khusus menonaktifkan overlay/picking dengan penjelasan; jangan menebak koreksi offset/rotasi. Uji kesesuaian dimensi dan bounds; metadata yang tersedia belum membuktikan layar tidak berubah selama capture.

Klik screenshot menghasilkan semua node dengan bounds yang mencakup titik. Urutkan kandidat berdasarkan kedalaman paling besar, area terkecil, lalu traversal index sebagai tie-break deterministik. Pilih kandidat pertama dan sediakan daftar kandidat untuk overlap. Hierarchy XML tidak memberikan jaminan visual z-order; hasil picking adalah kandidat. Pemilihan dari tree selalu tersedia.

Tree dan preview berbagi satu selection milik InspectorState. Pilihan preview membuka ancestor dan me-reveal node di tree. Refresh menghapus selection; jangan mengasumsikan node index yang sama mewakili elemen yang sama pada snapshot berikutnya.

## 8. Layout UI

```text
┌ waru. ─ Device [emulator ▼] ─ Refresh devices ─ Refresh / Cancel ┐
│ Capture time / connection state / warning                      │
├──────────────────┬──────────────────────┬──────────────────────┤
│ Hierarchy        │ Screenshot           │ Properties           │
│ expandable tree │ fit to available area│ raw + normalized     │
│ selected row     │ selected bounds      │ copy value / JSON    │
│                  │ overlap candidates   │ missing/invalid data │
├──────────────────┴──────────────────────┴──────────────────────┤
│ Capture status / timings / error and retry                     │
└───────────────────────────────────────────────────────────────┘
```

Tree memakai flattened visible rows agar expand/collapse dan scroll tidak merender seluruh subtree besar. Image decode dilakukan di background; cache gambar lama dilepas saat snapshot diganti. Memory dipakai untuk snapshot aktif dan sementara maksimal satu hasil capture baru, tanpa history tak terbatas.

Property yang kosong ditampilkan sebagai tidak tersedia. Copy individual property menyalin nilai yang ditampilkan; copy JSON menyertakan snapshot identity dan raw attributes. Resource ID adalah data inspect, bukan janji selector unik.

## 9. Keterbatasan sumber data

Inspector menampilkan Android accessibility hierarchy yang disediakan UIAutomator. Ini tidak setara dengan widget tree internal framework UI aplikasi. Elemen aksesibilitas dapat digabung, dikecualikan atau tidak diekspos oleh aplikasi; WebView/custom rendering juga perlu diuji langsung.

Tidak menambahkan SDK/instrumentation ke aplikasi untuk jalur awal. Bila elemen target tidak muncul, laporkan keterbatasannya dan simpan diagnosis dari dump aktual. Perubahan label aksesibilitas pada aplikasi atau driver lain merupakan keputusan berikutnya berdasarkan hasil spike.

Password/text sensitif dan screenshot tetap dapat mengandung data pengguna. Snapshot tidak otomatis ditulis ke disk atau log. Log default hanya command category, duration, error code dan request ID, tanpa XML/text/PNG. File sementara remote dibersihkan best effort. Clipboard hanya diisi melalui tindakan Copy pengguna.

## 10. Struktur repository yang diusulkan

```text
waru/
  Cargo.toml                    # workspace
  Cargo.lock
  crates/
    waru-core/src/
      lib.rs
      device.rs                 # device/session + port
      snapshot.rs               # capture outcome + normalized data
      capture.rs                # coordinator
      geometry.rs               # transform + hit test
      error.rs
    waru-android/src/
      lib.rs
      adb.rs                    # transport commands
      process.rs                # bounded process lifecycle
      hierarchy.rs              # XML parsing/normalization
    waru-desktop/src/
      main.rs                   # composition root
      inspector.rs              # state + async task integration
      device_picker.rs
      preview.rs
      hierarchy_tree.rs
      properties.rs
  fixtures/android/             # sanitized XML and small synthetic PNG
  mvp-0-architecture.md
```

Mulai sebagai satu desktop binary. Headless CLI dapat memakai core dan adapter yang sama kemudian; belum membuat CLI publik, plugin system atau generic automation engine pada MVP 0.

## 11. Urutan implementasi dan verifikasi

1. **Spike transport pada aplikasi target.** Temukan satu device, ambil PNG/XML, periksa detail elemen dan bounds. Catat OS, build dan Platform Tools. Jika hierarchy tidak cukup, putuskan jalur perbaikannya sebelum membangun UI lengkap.
2. **Bootstrap workspace dan core.** Pin GPUI, bangun window macOS, model snapshot, parser dan geometry. Adapter fake memakai fixture untuk pengembangan UI tanpa device.
3. **Adapter Android.** Device list, serial targeting, capture, timeout/cancel, cleanup dan typed errors.
4. **Inspector UI.** Tree, preview, properties, selection dua arah, copy dan manual refresh.
5. **Validasi target nyata.** Layar statis, perubahan layar, disconnect, unauthorized, capture parsial, rotation dan hierarchy kosong/gagal. Catat batas dukungan.

Pengujian otomatis difokuskan pada parser XML (missing/unknown attributes, bounds invalid), geometry round-trip dengan letterboxing, overlap candidates, stale completion setelah ganti device dan partial capture yang tidak mencampur snapshot. Process adapter diuji dengan fake executor untuk timeout/nonzero exit/malformed output. Ini melindungi jalur yang dapat menghasilkan highlight salah atau UI menggantung.

Acceptance MVP 0:

- Memilih satu device yang ready tanpa salah mengirim command ke device lain.
- Refresh menghasilkan screenshot/tree dari request yang sama dengan timing terlihat.
- Memilih elemen dari tree menampilkan properties dan highlight yang sesuai pada layar statis pilot.
- Memilih titik di screenshot menampilkan kandidat dan selection yang sama di tree.
- Text, content description, resource ID, class, bounds dan flags dapat dilihat/disalin bila tersedia.
- UI tetap responsif selama capture; timeout/cancel/disconnect menghasilkan state yang dapat dipulihkan.
- Tidak ada pencampuran snapshot antar-device/request dan tidak ada klaim full widget-tree support.

## 12. Hal yang perlu dibuktikan sebelum implementation scope dikunci

- Build aplikasi, emulator dan versi OS untuk spike pertama.
- Detail elemen yang benar-benar muncul dalam dump aplikasi target.
- Dukungan path dump, screenshot dan metadata koordinat pada target.
- Kesesuaian bounds di portrait/landscape, system bars dan keyboard.
- Latency capture serta ukuran hierarchy untuk menentukan timeout dan batas memory.
- Versi GPUI/Rust dan kebutuhan build macOS yang lolos bootstrap.

## 13. Referensi teknis

- [Android ADB documentation](https://developer.android.com/tools/adb): discovery, serial targeting dan capture PNG melalui `exec-out screencap -p`.
- [AOSP UIAutomator DumpCommand](https://android.googlesource.com/platform/frameworks/testing/+/refs/heads/main/uiautomator/cmds/uiautomator/src/com/android/commands/uiautomator/DumpCommand.java): dump ke file, opsi compressed, active-window root, idle timeout dan rotation. Source ini menjelaskan baseline; perilaku binary target tetap perlu diverifikasi.
- [GPUI documentation](https://docs.rs/gpui/0.2.2/gpui/): application, entities, rendering, executor dan status pre-1.0.

Referensi diperiksa pada 9 Desember 2026. Arsitektur ini disusun sebelum implementasi. Status build, capture device, batas dukungan aktual dan hal yang belum diverifikasi dicatat dalam [hasil verifikasi MVP 0](mvp-0-verification.md); hasil capture awal belum merupakan benchmark.
