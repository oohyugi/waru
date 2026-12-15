# waru. hierarchy helper

Helper di device yang menggantikan `uiautomator dump` per-pemanggilan. Satu proses `app_process` menjaga satu koneksi UiAutomation tetap tersambung dan melayani permintaan `dump` lewat stdin/stdout sesi `adb shell -T`. XML yang dihasilkan sama atribut demi atribut dengan `uiautomator dump` (`AccessibilityNodeInfoDumper`), sehingga `parse_hierarchy` tetap dipakai.

- `src/dev/waru/helper/Main.java`: sumber helper (tanpa dependensi selain framework Android; API tersembunyi dipanggil lewat reflection).
- `waru-helper.jar`: dex hasil build, di-embed ke `waru-android` dengan `include_bytes!`, jadi `cargo build` tidak memerlukan Android SDK.
- `build.sh`: membangun ulang jar (butuh JDK 11+, build-tools `d8`, platform android-34+). Jalankan setelah mengubah sumber, lalu commit jar-nya.

Perilaku:

- Dipasang otomatis ke `/data/local/tmp/waru-helper-<hash isi>.jar` (push ke `.part` lalu `mv`) dan dijalankan dengan `CLASSPATH=… app_process /system/bin dev.waru.helper.Main`.
- Terhubung dengan `FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES`, jadi TalkBack dan layanan aksesibilitas lain tetap berjalan.
- Tidak menunggu idle seperti `uiautomator dump`; waru sendiri memastikan layar sama sebelum dan sesudah dump. Cache aksesibilitas dibersihkan sebelum tiap dump (API 34+), dan root diambil dengan prefetch hybrid (API 33+). Bila jendela aktif belum diketahui (tepat setelah connect atau setelah aplikasi di depan di-restart), helper mencoba ulang sampai 6× per 250 ms dan memakai root jendela aplikasi yang aktif/fokus/terbesar dari `getWindows()`; tanpa ini, replay yang me-restart aplikasi mendapat `null root node`.
- Keluar saat stdin ditutup (waru keluar atau sesi dibuang), setelah 60 dtk tanpa permintaan, atau bila satu dump macet >15 dtk. Koneksi UiAutomation ikut dilepas saat proses mati.
- Selama helper tersambung, tool lain yang memakai UiAutomation (mis. `uiautomator dump`, Appium, Maestro) tidak bisa tersambung bersamaan. Sebaliknya, bila tool lain sedang tersambung, helper gagal start dan waru kembali ke `uiautomator dump` selama 60 dtk sebelum mencoba lagi. waru tidak pernah menghentikan proses di device; yang dihentikan hanya klien adb yang dijalankannya sendiri.

Protokol: satu permintaan per baris. `dump` → `OK <jumlah byte>\n<XML>` atau `ERR <pesan>\n`; `quit` → keluar. Saat start, helper menulis `READY <versi> <SDK>` atau `ERR connect: …`.

`WARU_HIERARCHY=dump` memaksa jalur lama `uiautomator dump` (untuk perbandingan). Latensi dapat diukur dengan:

```sh
cargo run -p waru-android --example hierarchy_bench -- emulator-5554 10
```
