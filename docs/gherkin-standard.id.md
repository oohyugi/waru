# Standar Gherkin waru.: Bahasa Indonesia

Standar lengkapnya ada di [gherkin-standard.md](gherkin-standard.md). Halaman ini hanya berisi padanan bahasa Indonesia dari paket bahasa [`lang/id.toml`](../crates/waru-core/lang/id.toml).

File `.feature` di disk selalu berbahasa Inggris. Bahasa Indonesia adalah tampilan di dalam waru.: pilih **ID** di tab Scenario, maka editor, hasil rekaman, dan hasil run tampil dalam bahasa Indonesia. Kalimat Indonesia yang diketik dibaca sebagai langkah yang sama dan disimpan dalam bahasa Inggris. Untuk membagikan feature dalam bahasa Indonesia, pakai **Copy as Bahasa Indonesia** di menu `⋯` feature.

Judul, acceptance criteria, dan kalimat yang tidak dikenali tidak diterjemahkan; isinya tetap seperti yang ditulis.

## Kata kunci

| English | Indonesia |
|---|---|
| `Feature` | `Fitur` |
| `Background` | `Latar` (juga `Dasar`) |
| `Scenario` | `Skenario` |
| `Scenario Outline` | `Skenario Konsep` |
| `Examples` | `Contoh` |
| `Given` | `Diasumsikan` (juga `Dengan`) |
| `When` | `Ketika` |
| `Then` | `Maka` |
| `And` / `But` | `Dan` / `Tapi` |

## Menyebut elemen

| English | Indonesia |
|---|---|
| `text "Masuk"` | `teks "Masuk"` (juga `dengan teks "Masuk"`) |
| `an element containing text "Masuk"` | `elemen yang mengandung teks "Masuk"` |
| `"Masuk"` | `"Masuk"` |
| `an element containing "Banner"` | `elemen yang mengandung "Banner"` |
| `tab "Explore"` | `tab "Explore"` |

Kata jenis elemen sebelum target boleh apa saja dan tidak mengubah pencarian, misalnya `menu navbar`, `tombol`, atau `halaman`. Keterangan `pada …` di akhir tap juga diabaikan (`pengguna tap menu teks "Explore" pada tab bar`).

Arah: `up` = `atas`, `down` = `bawah`, `left` = `kiri`, `right` = `kanan`.

## Langkah

| English (disimpan di file) | Indonesia |
|---|---|
| `the user opens the app "Settings"` | `pengguna membuka aplikasi "Settings"` |
| `the user taps <elemen>` | `pengguna tap <elemen>` |
| `the user long-presses <elemen>` | `pengguna tekan lama <elemen>` |
| `the user swipes "up" on <elemen A> to find <elemen>` | `pengguna swipe ke "atas" pada <elemen A> untuk mencari <elemen>` |
| `the user scrolls to <elemen>` | `pengguna scroll sampai menemukan <elemen>` |
| `the user taps <elemen> if <popup> appears` | `pengguna tap <elemen> jika <popup> muncul` |
| `the user swipes the screen "up"` | `pengguna geser layar ke "atas"` |
| `the user enters "Budi" into <elemen>` | `pengguna isi <elemen> dengan teks "Budi"` |
| `the user types "Budi"` | `pengguna ketik teks "Budi"` |
| `the user presses the back button` | `pengguna menekan tombol kembali` |
| `the user presses the home button` | `pengguna menekan tombol home` |
| `<elemen> is visible` | `<elemen> terlihat` |
| `the page "Explore" is shown` | `halaman "Explore" tampil` |
| `the user taps position "46%, 88%"` | `pengguna tap posisi "46%, 88%"` |
| `whenever <popup> appears, the user taps <elemen>` (di `Background:`) | `setiap kali muncul <popup>, pengguna tap <elemen>` (di `Latar:`) |

## Latar

`Latar:` berisi langkah dan aturan popup yang dipakai semua skenario di satu fitur. Langkahnya dijalankan sebelum langkah milik tiap skenario, sedangkan aturan popup (`setiap kali muncul …`) menutup popup kapan pun muncul. Hasil yang diharapkan (`Maka`) sebaiknya ada di skenario. Di tab Scenario, baris **BACKGROUND** berlaku untuk semua skenario di fitur itu, dan tombol **↥ Background** memindahkan langkah ke sana.

## Skenario Konsep

`Skenario Konsep:` dijalankan sekali untuk setiap baris tabel `Contoh:`, dengan tiap `<kolom>` diganti nilai baris itu. Tiap baris punya hasil run sendiri, dan konsepnya dianggap lulus kalau semua barisnya lulus. `<INPUT_1>` tetap dibaca sebagai rahasia, bukan nilai contoh. Di Features panel, baris-baris contoh tampil di bawah skenarionya: **Run all rows** menjalankan semuanya, sedangkan klik satu baris lalu **Run row** menjalankan baris itu saja. Tabel EXAMPLES di tab Scenario bisa diedit langsung (tambah/hapus baris, kolom, dan tabel). Ganti nama kolom ikut mengganti `<placeholder>`-nya di judul dan langkah. **⊞ Make Outline** mengubah skenario biasa jadi Skenario Konsep.

## Tag dan menjalankan dari terminal

Tag ditulis di baris di atas `Fitur:`, `Aturan:`, skenario, atau `Contoh:` (misalnya `@smoke`). Skenario mewarisi tag fitur dan aturannya, dan tiap baris konsep juga mewarisi tag tabel `Contoh:`-nya. Ekspresi tag seperti `@smoke and not @wip` memilih skenario. Ketik ekspresinya di kolom cari Features panel, maka **▶ Run all** hanya menjalankan yang cocok. Dari terminal atau CI, jalankan `waru run <folder proyek> --tags "@smoke" --junit hasil.xml`. Exit code-nya 0 kalau semua lulus, dan 1 kalau ada yang gagal. Platform fitur tetap diatur di pengaturan fitur, bukan lewat tag `@ios` di atas `Fitur:`.

Penjelasan setiap langkah, cara waru. merapikan rekaman, popup, dan label multi-baris ada di [standar lengkap](gherkin-standard.md).
