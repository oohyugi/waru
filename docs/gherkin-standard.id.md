# Standar Gherkin waru. (Android, iOS, web)

Turunan dari *Apps Gherkin Standard*. Aturannya sama: kata kunci Bahasa Indonesia, nilai dari layar selalu di dalam `"…"`, pencocokan teks **persis sama** (huruf besar/kecil dan spasi), satu step satu aksi, dan `tap` tidak pernah scroll sendiri.

Bedanya: kalimat step tidak bergantung pada platform. Elemen hanya dicari lewat hal yang dilihat pengguna atau dibacakan *screen reader*, jadi satu file `.id.feature` bisa dijalankan di Android, iOS, atau web. ID teknis (package, bundle id, URL) disimpan terpisah di `scenario.json`, tidak pernah ditulis di kalimat.

Kosakata ini didefinisikan di satu tempat, `crates/waru-core/src/scenario.rs`, dan dipakai dua arah: waru menulis Gherkin dari rekaman, dan membaca `.id.feature` (termasuk yang diedit QA) kembali menjadi aksi. Kalimat di luar daftar ini tidak ditebak; replay berhenti di step itu dengan pesan "Belum ada mapping".

## Kata kunci

| Kata kunci | Dipakai untuk |
|---|---|
| `Fitur`, `Skenario` | judul |
| `Diasumsikan` / `Dengan` | prasyarat, mis. membuka aplikasi |
| `Ketika` | aksi pertama |
| `Maka` | hasil yang diharapkan pertama |
| `Dan` / `Tapi` | step berikutnya dari jenis yang sama |

## Cara menyebut elemen

Kata sebelum tanda kutip menentukan cara mencari, sama seperti di banyak framework automation:

| Tulisan | Dicari berdasarkan | Android | iOS | Web |
|---|---|---|---|---|
| `teks "Masuk"` | teks yang tampil, sama persis | `text`, atau `content-desc` yang sama persis atau salah satu barisnya | `label`/`value` yang tampil | `innerText` |
| `mengandung teks "Masuk"` | teks yang tampil, mengandung | `text` atau `content-desc` | sda | sda |
| `"Masuk"` | label aksesibilitas, sama persis | `content-desc` | `accessibilityLabel` | `aria-label` |
| `mengandung "Banner"` | label aksesibilitas, mengandung | `content-desc` | sda | sda |

`elemen yang mengandung …` dan `yang mengandung …` sama dengan `mengandung …`.

**Teks yang terlihat selalu ditulis sebagai `teks "…"`.** Banyak framework UI tidak mengisi `text` di dump Android. Teks yang tampil di layar justru muncul di `content-desc`, dan sebuah kartu atau tab menggabungkan beberapa teks dengan baris baru (`Explore` / `Tab 2 dari 4`). Karena itu, saat Run, `teks "Explore"` cocok dengan elemen yang `text`-nya "Explore", `content-desc`-nya "Explore", atau salah satu baris `content-desc`-nya "Explore". Kecocokan persis didahulukan, baru kemudian kecocokan satu baris. Baris posisi screen reader seperti `Tab 2 dari 4` tidak dianggap teks yang terlihat.

Kata jenis elemen sebelum target boleh apa saja dan tidak mengubah pencarian, misalnya `menu navbar`, `tombol`, `menu`, `fitur`, `halaman`, atau `tab`. Contoh: `pengguna tap menu navbar dengan teks "Explore"`, `halaman dengan teks "Cari produk" terlihat`. Keterangan `pada …` di akhir tap juga diabaikan (`pengguna tap menu teks "Explore" pada tab bar`). waru sendiri menulis tanpa kata jenis: `pengguna tap teks "Explore"`.

Ikon yang hanya punya label aksesibilitas (tanpa teks yang tampil) juga ditulis `teks "…"` oleh waru, karena dari dump Android keduanya tidak bisa dibedakan.

## Daftar step

| Kalimat | Aksi |
|---|---|
| `pengguna membuka aplikasi "Settings"` | mulai aplikasi dari keadaan bersih (dihentikan dulu bila sedang berjalan) |
| `pengguna tap <elemen>` | tunggu elemen terlihat (maks. 5 dtk), tap di tengahnya |
| `pengguna tekan lama <elemen>` | tekan lama di tengah elemen |
| `pengguna swipe ke "atas" pada <elemen A> untuk mencari <elemen>` | geser jari ke arah itu (`atas`, `bawah`, `kiri`, `kanan`) di area scroll tempat A berada, berulang sampai elemen terlihat; di ujung area arahnya dibalik sekali. A adalah elemen yang terlihat sebelum geseran pertama. Tanpa `pada …`, area terbesar yang dipakai |
| `pengguna scroll sampai menemukan <elemen>` | format lama: sama dengan swipe ke "atas" tanpa `pada` |
| `pengguna tap <elemen> jika <popup> muncul` | langkah opsional: tunggu popup sampai 5 dtk, lalu tap (atau `pengguna menekan tombol kembali jika …`). Bila popup tidak muncul, langkah dilewati dan tetap lolos |
| `pengguna geser layar ke "atas"` | geser layar (`atas`, `bawah`, `kiri`, `kanan`) |
| `pengguna isi <elemen> dengan teks "Budi"` | tap field, lalu ketik |
| `pengguna ketik teks "Budi"` | ketik ke field yang sedang aktif |
| `pengguna menekan tombol kembali` | Back (Android), back navigasi (web/iOS) |
| `pengguna menekan tombol home` | Home |
| `<elemen> terlihat` | hasil: elemen terlihat dalam 5 dtk |
| `halaman "Explore" tampil` | hasil: teks judul `"Explore"` terlihat |
| `pengguna tap posisi "46%, 88%"` | tap posisi relatif layar. Hanya cadangan untuk elemen tanpa teks/label; perlu review |

Nilai rahasia tidak disimpan. waru menulisnya sebagai `"<INPUT_1>"`, dan saat replay nilainya dibaca dari variabel lingkungan `WARU_INPUT_1`.

## Dari rekaman ke skenario

Saat rekaman disimpan, waru merapikan langkahnya:

- Aplikasi yang dipilih di **App to test** sebelum merekam menjadi langkah pertama, `Diasumsikan pengguna membuka aplikasi "<nama di launcher>"`, dan waru membukanya dari keadaan bersih saat rekaman dimulai.
- Tap ikon di launcher juga menjadi `Diasumsikan pengguna membuka aplikasi "<nama ikon>"`. Package aplikasi yang terbuka disimpan di `scenario.json` (`apps.<nama>.android`).
- Swipe beruntun sebelum aksi atau assert pada elemen bernama digabung menjadi satu `pengguna swipe ke "<arah>" pada <elemen di titik awal geseran pertama> untuk mencari <elemen>`. Langkah ini mengulang swipe sendiri sampai elemen terlihat, jadi target yang jauh tetap cukup satu langkah. Swipe di launcher dan swipe di akhir rekaman dibuang.
- Baris list tanpa teks sendiri (mis. item Settings) disebut dengan teks unik di dalamnya.
- Elemen tanpa teks maupun label menjadi `tap posisi "x%, y%"` dengan komentar `# Perlu review`.

Hasil yang diharapkan (`Maka …`) tidak pernah ditebak. Saat merekam, nyalakan **✓ Assert** di bawah layar device lalu klik elemennya (klik tidak dikirim ke device), atau pilih elemen di mode Inspect lalu **Assert visible**. Elemen dinamai dari elemen terdalam di titik klik yang punya teks atau label aksesibilitas; bila tidak ada sama sekali, assert ditolak dengan pesan. Bisa juga ditulis sendiri di file.

## Menjalankan

- Di aplikasi: setelah Stop & save, tekan **Run scenario**. Status tiap step tampil di tab Scenario.
- Dari terminal/CI: `waru --replay <folder rekaman> [serial]`. Exit code 0 bila semua step lolos. Hasil disimpan sebagai `replay-<waktu>.json` di folder rekaman.
- `waru --rebuild-scenario <folder rekaman>` membuat ulang `scenario.id.feature` dan `scenario.json` dari `session.json` (menimpa hasil edit).

## Platform lain

Runner (`waru-core/src/replay.rs`) hanya memakai trait `AppDriver`: baca layar sebagai daftar elemen (teks, label aksesibilitas, posisi, bisa digulir), tap, tekan lama, geser, ketik, Back/Home, dan buka aplikasi. Android diimplementasikan di `waru-android/src/automation.rs`. Untuk web (mis. Playwright) atau iOS (XCUITest/WebDriverAgent), cukup implementasikan trait yang sama dan isi `apps.<nama>.web` atau `apps.<nama>.ios`; skenario dan kosakatanya tidak berubah.

## Mengedit scenario

Scenario hasil rekaman boleh diedit, di tab Scenario waru (per langkah, atau seluruh file lewat **Edit as text**) atau di editor lain. Saat disimpan dari mode per langkah, waru menulis ulang kata kunci dan komentar review sesuai jenis setiap kalimat. Runner selalu membaca `scenario.id.feature` yang tersimpan. `Scenario::check_feature` memeriksa setiap baris dengan tabel kalimat yang sama dengan runner, jadi baris yang akan gagal atau diabaikan sudah ketahuan sebelum dijalankan.

## Label multi-baris

Sebagian framework UI menggabungkan semua teks sebuah kartu atau tab menjadi satu label aksesibilitas multi-baris, misalnya `Daily Picks` diikuti deskripsinya, atau `Explore` / `Explore` / `Tab 2 dari 4`. waru menamai elemen seperti itu dengan satu barisnya yang tidak dimuat elemen lain di layar, dengan baris judul didahulukan: `teks "Daily Picks"`. Tab dinamai dengan nama tabnya: `teks "Explore"`. Rekaman lama yang tidak menyimpan pilihan baris memakai baris pertama sebagai `mengandung teks "…"`, jadi periksa lagi elemen yang mirip.

File lama yang memakai `tab "Explore"` masih bisa dijalankan. Frasa itu mencari elemen yang labelnya punya baris `Tab N dari M` dan salah satu barisnya persis "Explore".

Assert yang sama berturut-turut, tanpa aksi di antaranya, dihitung sebagai satu langkah.

## Popup yang muncul sendiri

Popup login, rating, promo, dan sejenisnya bisa muncul beberapa detik setelah aplikasi dibuka, atau tidak muncul sama sekali. Popup seperti ini ditulis sebagai langkah biasa di posisi munculnya, dengan akhiran `jika … muncul` (pola yang sama dengan `pengguna menyetujui pop up autentikasi jika muncul` yang umum di suite automation):

```gherkin
    Diasumsikan pengguna membuka aplikasi "Sample App"
    Ketika pengguna tap teks "Tutup" jika teks "Nikmati promo spesial hari ini" muncul
    Dan pengguna tap teks "Explore"
```

- **Pemicu:** elemen apa pun dengan frasa elemen biasa.
- **Aksi penutup:** `pengguna tap …`, `pengguna tap posisi …`, atau `pengguna menekan tombol kembali`.
- **Di langkah itu:** runner menunggu pemicu sampai 5 detik. Kalau muncul, aksinya dijalankan ("popup muncul dan ditutup"). Kalau tidak, langkah dilewati dan tetap lolos ("popup tidak muncul, dilewati").
- **Di langkah lain:** popup yang baru muncul belakangan tetap ditutup setiap kali runner membaca layar, dan dicatat di langkah tempat ia muncul. Kalau popup yang sama masih muncul setelah ditutup 3 kali dalam satu langkah, langkah itu gagal.
- **Saat merekam:** tekan **⚑ Popup** di bawah layar device, klik judul atau pesan popup (tidak dikirim ke device), lalu tutup popup seperti biasa. Tap atau Back berikutnya menjadi langkah `… jika … muncul`.
- **Automation lain** perlu mapping sendiri untuk kalimat ini (tap bila pemicu terlihat). Aturan `tap` biasa akan menolaknya karena ada dua nilai.

File lama yang menulis aturan di bagian `Latar:` (`setiap kali muncul "…", pengguna tap "Tutup"`) masih dijalankan dengan cara yang sama.

Langkah pertama sesudah `membuka aplikasi` boleh menunggu elemennya sampai 30 detik (langkah lain 5 detik), karena layar pertama sebuah aplikasi bisa lama tertahan di splash screen.
