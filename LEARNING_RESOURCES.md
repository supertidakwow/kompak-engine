# Sumber belajar — membangun compression engine seperti kompak

Urutan di bawah mengikuti urutan saya membangun kompak. Tautan ditandai ✔ bila sudah saya verifikasi
lewat pencarian pada 14 Des 2026; tanda † berarti nama/URL resmi yang stabil tetapi tidak saya cek ulang hari ini.

## Tahap 0 — Fondasi Rust

| Sumber | Untuk apa |
|--------|-----------|
| The Rust Programming Language — https://doc.rust-lang.org/book/ † | Ownership, trait, error handling, testing. |
| **Rust API Guidelines** — https://rust-lang.github.io/api-guidelines/ ✔ | Checklist desain API. Dua butir yang langsung dipakai di kompak: *C-RW-VALUE* (fungsi generik menerima `R: Read` / `W: Write` **by value**) dan *C-GOOD-ERR* (tipe error yang bermakna). |

Latihan: tulis `BitWriter`/`BitReader` LSB-first dan tes roundtrip untuk semua lebar bit 1..24.

## Tahap 1 — Teori dan peta besar

| Sumber | Untuk apa |
|--------|-----------|
| **Data Compression Explained** (Matt Mahoney) — https://mattmahoney.net/dc/dce.html ✔ | Buku gratis: argumen penghitungan (tidak ada kompresi universal), entropi, Huffman, LZ77, aritmetika coding, benchmark. Baca bab pengantar + LZ77 + Huffman lebih dulu. |

Intisari yang dipakai langsung: *tidak ada kompresor yang mengecilkan semua input* → karena itu kompak punya
`Store` dan membatasi `limit` per percobaan; entropi order-0 → dasar `adaptive::analyze()`.

## Tahap 2 — Huffman kanonik dan DEFLATE (inti `huffman.rs` dan `lzh.rs`)

| Sumber | Untuk apa |
|--------|-----------|
| **RFC 1951 — DEFLATE** — https://www.rfc-editor.org/rfc/rfc1951 ✔ | Spesifikasi definitif LZ77 + Huffman: dua pohon (literal/length dan distance), batas jarak 32 KiB dan panjang 258, kode kanonik, tabel base+extra bits, batas panjang kode. Bagian 3.2.2 (aturan kode Huffman) dan 3.2.5 (length/distance codes) paling relevan. |

Yang perlu dikuasai: (a) membangun panjang kode dari frekuensi, (b) **membatasi** panjang kode (kompak: ratakan frekuensi
lalu ulangi), (c) menurunkan kode kanonik dari panjang, (d) tabel dekode satu-lookup, (e) cek Kraft saat decode.

Latihan: implement `build_lengths` + `canonical_codes`; uji bahwa tidak ada kode yang awalan kode lain.

> Catatan kejujuran: `Lzh` kompak **terinspirasi** DEFLATE tetapi **bukan** bitstream-compatible (tanpa EOB, tanpa blok
> fixed-Huffman, header tabel 4-bit sederhana, tanpa window lintas-blok).

## Tahap 3 — LZ byte-oriented (inti `lz.rs`)

| Sumber | Untuk apa |
|--------|-----------|
| **LZ4 Block Format** — https://fuchsia.googlesource.com/third_party/lz4/+/refs/heads/main/doc/lz4_Block_format.md ✔ (mirror; repositori kanonik: `lz4/lz4` di GitHub) | Format token (nibble literal | nibble match), byte ekstensi 255, offset 2 byte LE, minmatch 4. Dokumen ini juga membahas aturan akhir-blok dan catatan implementasi. |

Perbedaan yang disengaja: spesifikasi LZ4 mewajibkan 5 byte terakhir berupa literal dan match terakhir mulai ≥ 12 byte sebelum
akhir blok; `lz.rs` kompak **tidak** menerapkannya (decoder-nya aman tanpa batasan itu) → **tidak kompatibel dengan LZ4**.

Latihan: tulis decoder dulu (lebih mudah), lalu encoder greedy dengan satu hash table, lalu tambah *skip acceleration* dan
perluasan match ke belakang.

## Tahap 4 — Entropy coder modern (kandidat codec kelima)

| Sumber | Untuk apa |
|--------|-----------|
| **Stanford EE274, catatan ANS** — https://stanforddatacompressionclass.github.io/notes/lossless_iid/ans.html ✔ | Pengantar bertahap rANS/tANS; halaman ini juga menautkan tiga rujukan klasik di bawah. |
| Fabian Giesen, *rANS notes* — https://fgiesen.wordpress.com/2014/02/02/rans-notes/ ✔ (ditautkan dari halaman Stanford) | Penjelasan paling jelas untuk rANS. |
| Jarek Duda, *Asymmetric Numeral Systems* — http://arxiv.org/abs/1311.2540 ✔ (ditautkan dari README `ryg_rans`) | Makalah asli. |
| `ryg_rans` (Giesen) — https://www.github.com/rygorous/ryg_rans/blob/master/README ✔ | Kode contoh. Pengarangnya menyatakan ini mainan ilustrasi, bukan pustaka produksi. |

Latihan: ganti Huffman di `codec/huff.rs` dengan rANS statis berpresisi 12 bit; bandingkan ukuran dan kecepatan di `kompak bench`.

## Tahap 5 — Rekayasa: benchmark, ketahanan, korpus

| Topik | Rujukan |
|-------|---------|
| Benchmark teks besar | *Large Text Compression Benchmark* (Mahoney) — tautan dari https://cs.fit.edu/~mmahoney/compression/paq.html ✔ |
| Korpus standar | Calgary, Canterbury, Silesia (cari nama-namanya; gunakan teks, biner, dan data berulang sekaligus) |
| Fuzzing | `cargo-fuzz` dan `proptest` (cari di crates.io †) — dev-dependency saja, nol di runtime |
| Pembanding | `gzip -1/-6/-9` dan `xz` di mesin Anda; laporkan rasio **dan** kecepatan kedua arah |

Kebiasaan yang membuat kompak tahan banting (semuanya ada di `tests/integration.rs`):

1. Roundtrip semua mode × korpus (kosong, 1 byte, teks, run, acak, campuran, semua nilai byte).
2. Streaming dengan penulis/pembaca yang hanya memberi 1–13 byte per panggilan.
3. Korupsi acak: hasil `Ok` ⇒ harus identik dengan aslinya; tidak boleh panic.
4. Potong stream di banyak titik ⇒ selalu `Err`.
5. Payload sampah untuk setiap codec lewat header valid.
6. Decompression bomb ⇒ `OutputLimit` sebelum memori meledak.

## Peta: komponen kompak → materi

| Komponen | Materi |
|----------|--------|
| `bitio.rs`, `huffman.rs`, `lzh.rs` | RFC 1951, Mahoney bab Huffman/LZ77 |
| `lz.rs` | Format blok LZ4 |
| `rle.rs` | Mahoney (bab dasar) — PackBits adalah varian RLE paling sederhana |
| `adaptive.rs` | Mahoney (entropi, model) + eksperimen sendiri |
| `stream.rs`, `config.rs`, API | Rust API Guidelines |
| Codec berikutnya | Catatan ANS (Tahap 4) |

## Jalur belajar 4 minggu (saran)

- **Minggu 1** — Tahap 0–1: RLE + bit I/O + CRC32 + kerangka `Encoder`/`Decoder`.
- **Minggu 2** — Tahap 3: LZ byte-oriented, termasuk fuzz/garbage test untuk decoder.
- **Minggu 3** — Tahap 2: Huffman kanonik → Lzh. Bandingkan dengan `gzip -6` pada file teks nyata.
- **Minggu 4** — Adaptif + batas sumber daya + benchmark; lalu mulai Tahap 4 sebagai proyek lanjutan.
