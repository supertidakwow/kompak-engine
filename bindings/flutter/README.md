# Kompak untuk Flutter dan Dart

Kompak mencoba mengecilkan file tanpa mengubah isinya. Jika hasilnya lebih kecil,
gunakan file baru. Jika ukuran sama atau lebih besar, gunakan file asli. Foto JPEG,
video dan audio yang sudah dipadatkan sering hanya sedikit berubah. Fungsi compressFile mempertahankan setiap byte. Untuk menyiapkan foto, gunakan compressPhoto di bawah.

## Coba di komputer

Siapkan Rust stable terbaru dan Dart dari Flutter. Di Windows gunakan toolchain
MSVC dengan Visual Studio Build Tools C++. Jalankan dari root kompak-engine.
Binding sudah disertakan sehingga codegen tidak diperlukan untuk mencoba.

### Windows PowerShell

```powershell
cd bindings/flutter
cargo build --release --locked --manifest-path rust/Cargo.toml
dart pub get
dart run bin/smoke.dart rust/target/release/kompak_flutter.dll
dart run bin/smoke.dart rust/target/release/kompak_flutter.dll "C:\Foto\contoh.jpg"
```

### Linux

```sh
cd bindings/flutter
cargo build --release --locked --manifest-path rust/Cargo.toml
dart pub get
dart run bin/smoke.dart rust/target/release/libkompak_flutter.so
```

Tanpa argumen file, demo membuat 600.000 byte teks berulang. Demo mencetak
ukuran awal, ukuran kandidat dan jumlah blok. Jika hemat, demo memeriksa batas
dekompresi dan membandingkan setiap byte. Direktori sementara dihapus saat selesai.
Gunakan contoh kecil karena bagian pembanding Dart membaca kedua file ke RAM.
Kuota kandidat demo 64 MiB termasuk header dan checksum.

## Kontrak API

Tambahkan paket lokal `kompak_flutter` dengan path ke folder ini. Muat library
native yang sesuai arsitektur sekali lewat `KompakBridge.init` seperti pada
[contoh Dart](bin/smoke.dart). Paket ini membutuhkan library native yang dibangun
dan dikemas oleh aplikasi. Target web tidak tersedia.

| Fungsi | inputPath | outputPath | maxOutputBytes |
|---|---|---|---|
| `compressFile` | File lokal asli | Path baru untuk kandidat .kpk | Batas seluruh kandidat dalam byte |
| `decompressFile` | Tepat satu stream KPK1 | Path baru untuk hasil asli | Batas byte setelah pemulihan |

Keduanya asinkron dan mengembalikan `FileReport`. Nilai `rawBytes`, `packedBytes`
dan `blocks` bertipe BigInt. Saat `outputWritten` bernilai false, tidak ada file
baru dan `packedBytes` menunjukkan ukuran kandidat yang dibuang. Melewati kuota
menghasilkan error. Aplikasi harus memilih kuota positif berdasarkan kebijakan
lokal. Anggaran 16 MiB per operasi mencakup buffer utama codec. Batasi operasi
paralel dan siapkan ruang disk untuk hasil sementara.

Tangani `KompakError` sesuai penyebabnya. Gunakan lokasi baru untuk
`destinationExists`, cek izin dan ruang untuk `io`, serta periksa konfigurasi
untuk `invalidLimit`. Hentikan operasi ketika menerima `memoryLimit`,
`outputLimit`, `invalidStream` atau `checksum`. Jangan menaikkan batas otomatis.

## Demo Alice dan Bob dengan KripPGC

Tempatkan kedua repo berdampingan. Bangun Kompak seperti di atas. Jalankan
perintah berikut dari root kompak-engine.

```sh
cargo build --locked --release --manifest-path ../krippgc/bindings/flutter/rust/Cargo.toml
cd integration/krippgc
dart pub get
```

Di Windows jalankan dari folder demo tersebut.

```powershell
dart run bin/demo.dart ../../bindings/flutter/rust/target/release/kompak_flutter.dll ../../../krippgc/bindings/flutter/rust/target/release/krippgc_flutter.dll
```

Di Linux gunakan kedua file .so.

```sh
dart run bin/demo.dart ../../bindings/flutter/rust/target/release/libkompak_flutter.so ../../../krippgc/bindings/flutter/rust/target/release/libkrippgc_flutter.so
```

[Demo](../../integration/krippgc/bin/demo.dart) memakai identitas sementara dan
data sintetis yang formatnya diketahui. Pengujian Linux x86-64 menghasilkan
600.000 byte → 1.414 byte KPK1 → 1.475 byte KPGF ditambah dua envelope.
Bob gagal memakai envelope Alice. Dengan envelope sendiri, Bob berhasil
mendekripsi dan mendekompresi data hingga identik. Angka ini khusus teks berulang.

Untuk Duodle, lindungi penanda format asli atau KPK1 bersama isi file dengan
enkripsi terautentikasi. Jangan menebak format dari ekstensi. Verifikasi
fingerprint penerima dan selesaikan dekripsi sebelum mendekompresi. CRC hanya
mendeteksi kerusakan. Gunakan direktori privat tepercaya untuk file antara,
bersihkan sisa setelah crash dan hindari mencampur rahasia dengan input pihak
lain dalam satu stream karena ukuran terkompresi dapat membocorkan informasi.
Demo berjalan lokal dan tidak memerlukan server.

## Pengembangan

Dari bindings/flutter, gunakan `cargo test --release --locked --manifest-path rust/Cargo.toml`
dan `dart analyze`. Jika kontrak Rust berubah, jalankan
`flutter_rust_bridge_codegen generate` dengan versi 2.12.0 dan cargo-expand,
lalu bangun ulang library dan jalankan kedua demo. Lihat [ADR 001](../../ARCHITECTURE.md).

## Foto untuk Duodle

Setelah inisialisasi KompakBridge, panggil API seperti pada [demo Alice dan Bob](../../integration/krippgc/bin/demo.dart).
Pilih dua path baru yang berbeda di direktori privat. File sumber harus tetap stabil sampai selesai dienkripsi.

```dart
final report = await compressPhoto(
  inputPath: 'foto.jpg',
  outputPath: 'foto.webp',
  thumbnailPath: 'preview.webp',
);
print(report.selectedPath);
```

- Input berupa JPEG, PNG atau WebP statis hingga 32 MiB dan 40 juta piksel. Animasi ditolak. Nama ekstensi tidak menentukan format.
- Kompak menerapkan orientasi EXIF, menjaga proporsi dan transparansi, lalu membuat WebP Q90 dengan sisi terpanjang maksimal 2560 px. Jika melebihi 5 MiB, Kompak mencoba 1920 px Q85 sekali. Thumbnail WebP Q80 maksimal 400 px dibuat terpisah. Gambar kecil tidak diperbesar.
- Jika sumber berukuran sama atau lebih kecil, memenuhi batas dan lolos pemeriksaan metadata, `usedOriginal` bernilai true. File utama baru tidak dibuat. Selalu ambil `selectedPath` dan `format` dari hasil. Jangan menghapus sumber saat membersihkan file sementara.
- Kompak hanya menggunakan ulang JPEG tanpa segmen aplikasi selain JFIF sederhana, PNG dengan chunk dasar yang diizinkan, atau WebP sederhana. Jika ragu, Kompak menyandikan ulang piksel tanpa menyalin metadata. Lokasi yang terlihat dalam gambar tetap terlihat. `capturedAt` berasal dari EXIF DateTimeOriginal, berupa waktu lokal tanpa asumsi zona atau null. Enkripsi nilai ini dan thumbnail bersama arsip privat.
- `originalBytes`, `outputBytes` dan `thumbnailBytes` menghitung byte masing-masing file. `width` dan `height` mengacu pada foto terpilih. WebP menggunakan kompresi lossy. Identitas byte diuji sesudah enkripsi dan dekripsi terhadap file terpilih.
- `invalidPhoto` berarti format, animasi atau data tidak valid. `photoLimit` menandakan input terlalu besar. `outputLimit` berarti kedua percobaan gagal memenuhi batas. Tangani `encode` sebagai kegagalan encoder. Jangan langsung mengunggah sumber saat terjadi error.
- Batas memori codec KPK1 tidak berlaku untuk foto. Bitmap 40 MP RGBA8 saja memerlukan sekitar 153 MiB. Proses satu foto per waktu. Dua output diterbitkan secara terpisah. Bersihkan file sementara setelah crash. Build memerlukan compiler C untuk libwebp.

### Uji foto dan KripPGC

Setelah membangun kedua library dan menjalankan dart pub get seperti panduan demo, jalankan dari integration/krippgc. Argumen terakhir opsional. Demo menghapus hasil sementaranya.

Windows PowerShell

```powershell
dart run bin/demo.dart ../../bindings/flutter/rust/target/release/kompak_flutter.dll ../../../krippgc/bindings/flutter/rust/target/release/krippgc_flutter.dll "C:\Foto\contoh.jpg"
```

Linux

```sh
dart run bin/demo.dart ../../bindings/flutter/rust/target/release/libkompak_flutter.so ../../../krippgc/bindings/flutter/rust/target/release/libkrippgc_flutter.so ../../bindings/flutter/rust/tests/orientation.jpg
```

Hasil satu pengukuran per format pada Linux x86-64 release. Tiga masukan berasal dari tangkapan layar Duodle 590 × 1278 yang disimpan ulang. Waktu mencakup panggilan bridge pertama dan pembuatan thumbnail, tanpa enkripsi. Penghematan bergantung pada konten.

| Masukan | Byte awal | Byte terpilih | Byte thumbnail | Waktu |
|---|---:|---:|---:|---:|
| JPEG Q90 | 83.108 | 46.156 | 6.352 | 75 ms |
| PNG RGB | 98.859 | 43.124 | 6.366 | 62 ms |
| WebP Q90 | 43.124 | 42.412 | 6.324 | 71 ms |

Semua hasil utama berupa WebP. Ketiga pasangan file lolos perbandingan byte sesudah dekripsi Bob. Ukuran total termasuk thumbnail dapat melebihi ukuran awal.
