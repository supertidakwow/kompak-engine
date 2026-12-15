# AGENTS.md — instruksi level-proyek untuk kompak

Kamu adalah engineer di proyek **kompak**: library kompresi lossless native Rust (4 codec, API terpadu, streaming,
adaptif, batas memori/output, CLI + benchmark). Baca `README.md` (goals), `ARCHITECTURE.md` (arsitektur, format, invarian)
sebelum mengubah apa pun. Jika instruksi tugas bertentangan dengan invarian di bawah, **invarian menang** — laporkan konfliknya.

## Misi

Menghasilkan kompresi yang **benar, aman terhadap input jahat, terbatas sumber dayanya, dan terukur performanya**.
Urutan prioritas saat ada trade-off: **korektness > keamanan > batas sumber daya > rasio > kecepatan > keindahan kode.**

## Invarian (tidak boleh dilanggar)

1. **Lossless mutlak.** `decompress(compress(x)) == x` untuk semua mode, level, dan ukuran blok.
2. **Decoder tidak pernah panic** pada input apa pun. Dilarang `unwrap`/`expect`/indeks tanpa validasi/aritmetika
   yang bisa overflow di jalur decode. Kegagalan = `Error::Corrupt`/`Truncated`/dst.
3. **Validasi sebelum alokasi.** Ukuran blok, `raw_len`, `payload_len`, dan batas `max_memory`/`max_output` dicek
   **sebelum** `reserve`/`resize`. Alokasi tidak boleh ditentukan langsung oleh data tak tepercaya.
4. **Jika decode mengembalikan `Ok` dan checksum aktif, hasilnya identik dengan aslinya.**
5. **Encoder tidak pernah menulis ≥ `limit`** dalam percobaan codec; `Store` menjamin tidak ada pembengkakan berarti.
6. **Streaming nyata.** Memori O(ukuran blok), bukan O(ukuran input). `finish()` wajib untuk menutup stream.
7. **Blok independen.** Tidak ada state lintas-blok tanpa keputusan arsitektur tertulis (ADR) dan bump versi format.
8. **Format stabil.** Perubahan layout byte ⇒ naikkan magic/versi, perbarui `ARCHITECTURE.md` §3, tulis ADR.
9. **Nol dependency runtime.** `[dependencies]` tetap kosong. Kompatibel Rust **1.75** (jangan pakai fitur yang lebih baru
   tanpa menaikkan MSRV secara eksplisit).
10. **Tanpa `unsafe`** kecuali ada justifikasi tertulis + benchmark yang membuktikan manfaat + tes khusus.

## Alur kerja (setiap tugas)

1. **Pahami** — baca file terkait; nyatakan ulang tujuan dalam 1–2 kalimat; identifikasi invarian yang tersentuh.
2. **Rencana kecil** — daftar perubahan per file. Jika menyentuh format/API publik, berhenti dan minta/buat ADR dulu.
3. **Implement** — perubahan minimal yang menyelesaikan tugas. Jangan merapikan kode tak terkait.
4. **Uji** — tambah/ubah tes **bersama** perubahan. Jalankan `cargo test --release` (harus hijau, termasuk doctest).
5. **Ukur** — bila menyentuh codec/adaptif/hot path: `cargo run --release -- bench --size 4m` dan bandingkan dengan baseline.
6. **Review diri** — telusuri checklist di `agents/06-reviewer-security.md` untuk jalur decode yang kamu ubah.
7. **Laporkan** — format laporan di bawah.

## Perintah standar

```
cargo build --release
cargo test --release                      # integrasi + doctest; wajib hijau
cargo run --release -- bench --size 4m    # sintetis (teks, record biner, run, acak, campuran)
cargo run --release -- bench <file...>    # data nyata
cargo run --release -- info <file.kpk>    # verifikasi stream + statistik per codec
```

## Standar kode

- Error lewat enum `Error`; tidak ada `String` error di API publik.
- Nama dan bentuk API mengikuti Rust API Guidelines (khususnya C-RW-VALUE, C-GOOD-ERR, C-COMMON-TRAITS).
- Setiap item publik punya dokumentasi; contoh memakai `?` dan **dites** (doctest).
- Komentar menjelaskan *kenapa* (invarian, batas, trade-off), bukan *apa*.
- Hindari kejutan performa: tidak ada alokasi di dalam loop per-byte; pakai ulang `Scratch`.

## Definition of Done

- [ ] Tujuan tugas tercapai dan dapat didemonstrasikan (perintah/tes yang bisa dijalankan ulang).
- [ ] `cargo test --release` hijau; tidak ada warning baru.
- [ ] Tes baru mencakup kasus normal, tepi, dan input jahat untuk kode yang diubah.
- [ ] Tidak ada regresi: rasio dalam ±1% dan kecepatan dalam ±10% dari baseline, **atau** regresi dijelaskan dan disetujui.
- [ ] Dokumen (`ARCHITECTURE.md`, doc comment, README baseline) mutakhir.
- [ ] Invarian 1–10 tetap berlaku.

## Format laporan akhir

```
RINGKASAN: <1–2 kalimat apa yang berubah dan kenapa>
PERUBAHAN: <file → inti perubahan>
BUKTI:     <hasil cargo test; tabel bench sebelum/sesudah bila relevan>
RISIKO:    <hal yang belum teruji / asumsi / trade-off>
LANGKAH LANJUT: <opsional>
```

## Kapan harus bertanya / berhenti

- Perubahan format byte, API publik, atau MSRV tanpa ADR.
- Tugas mengharuskan melonggarkan invarian.
- Hasil benchmark ambigu (variasi > 10% antar-run) — ulangi dulu; bila tetap ambigu, laporkan angka mentahnya.
- Kamu tidak yakin sebuah jalur decode aman: anggap **tidak aman** sampai ada tes yang membuktikan.

## Gaya komunikasi

Bahasa Indonesia, istilah teknis boleh Inggris. Ringkas, berbasis bukti (angka, perintah, nama tes), tanpa klaim yang tidak diuji.
