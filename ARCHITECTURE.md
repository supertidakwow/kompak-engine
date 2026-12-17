# Arsitektur kompak

## 1. Gambaran lapisan

```
        aplikasi / CLI (main.rs)
   compress() · Encoder<W> · compress_stream()      decompress() · Decoder<R> · decompress_stream()
              │                                                   ▲
              ▼                                                   │
┌────────────────────────── stream.rs ───────────────────────────────────┐
│ framing (header · blok · end marker) · Limits · CRC per blok · Stats     │
└───────┬───────────────────────────────────────────────┬─────────────────┘
        │ pilih codec per blok                          │ decode_block()
        ▼                                               │
   adaptive.rs  ──►  codec/mod.rs  ──►  rle.rs · lz.rs · huff.rs · lzh.rs
 (analisis + Picker)   (dispatch + Scratch)               │        │
                                                   huffman.rs ◄── bitio.rs      crc32.rs · config.rs · error.rs
```

Aturan ketergantungan (satu arah, tanpa siklus): `stream → adaptive → codec → {huffman, bitio}`.
`config` dan `error` dipakai semua; `codec/*` **tidak** boleh mengimpor `stream`.

## 2. Modul

| Modul | Tanggung jawab |
|-------|----------------|
| `config.rs` | `Codec`, `Mode`, `Config`, `Limits`; normalisasi config; estimasi memori `encoder_memory()` / `decoder_memory()`. |
| `error.rs` | Satu enum `Error`; konversi ke/dari `io::Error`; `unwrap_io` memulihkan `Error` asli. |
| `stream.rs` | Format container, `Encoder`, `Decoder`, helper `compress/decompress[_stream]`, `Stats`. |
| `adaptive.rs` | `analyze()` (entropi + fraksi run pada sampel) dan `compress_block()` (Picker). |
| `codec/rle.rs` | PackBits: literal 1..128, run 3..130. |
| `codec/lz.rs` | LZ77 byte-oriented gaya LZ4; hash table 4-byte, skip acceleration, offset ≤ 65535. |
| `codec/huff.rs` | Huffman order-0: 256 panjang kode (nibble) + bitstream. |
| `codec/lzh.rs` | LZ77 hash-chain + lazy + 2 tabel Huffman (286 lit/len, 30 dist), window 32 KiB, token u32. |
| `huffman.rs` | Panjang kode terbatas 15 bit, kode kanonik, tabel dekode satu-lookup, cek Kraft. |
| `bitio.rs` | Bit reader/writer LSB-first. |
| `crc32.rs` | CRC-32 IEEE untuk checksum per blok. |
| `main.rs` | CLI: `c`, `d`, `info`, `bench`; stdin/stdout; sintetik benchmark. |

## 3. Format stream (`KPK1`)

```
header : "KPK1" | flags u8 (bit0 = CRC per blok) | log2(block_size) u8 | 0 0        (8 byte)
blok   : codec u8 | raw_len u32 LE | payload_len u32 LE | payload | [crc32(raw) u32 LE]
akhir  : 0xFF | total_raw u64 LE
```

ID codec: `0 Store · 1 Rle · 2 Lz · 3 Huffman · 4 Lzh`. `0xFF` = end marker.

Sifat penting:

- **Blok independen** — tidak ada window lintas-blok. Akibatnya: memori terbatas oleh ukuran blok,
  kerusakan tidak menjalar, paralelisasi mudah; harganya rasio sedikit lebih buruk.
- **`payload_len ≤ raw_len`** selalu (encoder memakai `Store` bila tidak mengecil); `Store` ⇒ `payload_len == raw_len`.
- **Tanpa end marker = stream terpotong** (`Error::Truncated`).
- Perubahan apa pun pada layout di atas **wajib** menaikkan magic/versi (lihat `01-architect.md`).

## 4. Kontrak codec

```rust
// Kembalikan false bila hasil tidak bisa < limit. `out` harus kosong saat masuk.
fn encode_block(codec, input, out, limit, level, scratch) -> bool;
// Hasilkan TEPAT raw_len byte (append ke out) atau Err. Tidak boleh panic.
fn decode_block(codec, input, out, raw_len) -> Result<()>;
```

Invarian encoder: `out.len() < limit` setiap saat (cek **sebelum** menulis) → memori terbatas dan abort dini.
Invarian decoder: setiap indeks/offset/panjang divalidasi terhadap `input.len()`, `raw_len`, dan jumlah byte yang sudah ditulis;
tabel Huffman divalidasi (Kraft ≤ 1, panjang ≤ 15); kode tak dikenal ⇒ `Error::Corrupt`.

## 5. Alur data

**Kompresi** — `write_data()` mengisi buffer blok → penuh → `adaptive::compress_block()` mencoba kandidat dengan
`limit = ukuran terbaik saat ini` → tulis header blok + payload (atau data mentah bila `Store`) + CRC → cek `max_output`.
`finish()` menulis sisa blok dan end marker.

**Dekompresi** — baca header → cek `decoder_memory(block_size) ≤ max_memory` → per blok: validasi `raw_len`/`payload_len`,
cek `max_output` **sebelum** alokasi → baca payload → `decode_block` → cek CRC → serahkan data.

## 6. Model sumber daya

| Besaran | Rumus (batas atas, untuk blok `B`) |
|---------|------------------------------------|
| Memori encoder | `3B + scratch + 16 KiB` — blok masuk + `best` + `trial`; scratch: Lz 256 KiB, Huffman 8 KiB, Lzh `4B + 256 KiB + 16 KiB` |
| Memori decoder | `2B + 256 KiB + 16 KiB` — buffer payload + buffer hasil + tabel dekode |
| `max_memory` | Encoder memperkecil `B` (pangkat dua, min 4 KiB) hingga muat, jika tidak: `MemoryLimit`. Decoder menolak header yang meminta lebih. |
| `max_output` | Kompresi: total byte stream. Dekompresi: total byte asli; ditolak per blok sebelum dekode. |

Buffer memakai `reserve_exact` agar pertumbuhan `Vec` tidak melewati estimasi.

## 7. Kebijakan adaptif (`Mode::Auto`)

| Kondisi | Aksi |
|---------|------|
| level ≤ 2 dan fraksi run ≥ 0.9 | `Rle` saja |
| selain itu | coba `Lz` dulu |
| fraksi run ≥ 0.3 | juga coba `Rle` |
| level ≥ 3 dan (rasio `Lz` < 0.97 atau entropi ≤ 7.5) | coba `Lzh` |
| selain itu, level ≥ 2 dan entropi ≤ 7.5 | coba `Huffman` |
| tidak ada yang lebih kecil dari aslinya | `Store` |

Setiap percobaan memakai `limit = ukuran kandidat terbaik`, jadi pecundang berhenti dini.

## 8. Keputusan desain (ADR ringkas)

| Keputusan | Alasan | Konsekuensi |
|-----------|--------|-------------|
| Blok independen | Memori terbatas, ketahanan, paralelisasi | Rasio turun sedikit |
| CRC per blok (bukan total) | Deteksi sebelum data diserahkan ke pemanggil | +4 byte/blok; bisa dimatikan |
| Lzh tanpa EOB | `raw_len` sudah ada di header blok | Decoder berhenti berdasarkan panjang |
| Token Lzh dipak u32 | 4 byte/token, tanpa enum | Batas: len ≤ 511, dist ≤ 65536 |
| Tanpa dependency | Audit mudah, build cepat, Rust 1.75 | Semua primitif ditulis sendiri |
| `Store` sebagai fallback frame | Data acak tidak membengkak | Satu ID codec khusus |

## 9. Menambah codec baru — checklist

1. Tambah varian di `Codec` (ID baru, jangan pakai ulang) + `name()` / `from_name()` / `from_id()`.
2. Implement `encode`/`decode` di `codec/<nama>.rs` sesuai kontrak §4.
3. Daftarkan di `codec/mod.rs`; tambahkan `encode_scratch()` di `config.rs` dan perbarui estimasi memori.
4. Tentukan aturan masuk di `adaptive.rs` + tulis alasannya di §7.
5. Tes: roundtrip semua korpus, payload sampah (`garbage_payload_for_every_codec_never_panics`), kasus tepi.
6. Benchmark pada korpus sintetis **dan** data nyata; catat di `README` baseline.
7. Perbarui dokumen ini. Format berubah ⇒ ikuti prosedur versi di `01-architect.md`.

## 10. ADR 001 — adapter file Flutter terpisah

Keputusan. Paket opsional di `bindings/flutter` menggunakan Flutter Rust Bridge 2.12.0.
Cargo.toml inti, MSRV inti, codec dan format KPK1 tetap sama. Dependensi bridge dan
kode FFI hasil generator hanya dibangun dalam crate adapter. Generator mengelola
operasi pointer ABI yang diperlukan Dart. Tidak ada unsafe tulisan tangan.
Pengujian ABI dilakukan melalui program Dart yang memuat library hasil build.

- `rust/src/api.rs` memakai compress_stream dan decompress_stream dengan batas memori
  kerja 16 MiB dan kuota output positif dari aplikasi. File sementara di direktori
  tujuan dipublikasikan tanpa menimpa file lama setelah operasi lengkap.
- `compress_file` menghasilkan keputusan penggunaan KPK1 berdasarkan ukuran total.
  Saat tidak hemat, aplikasi menggunakan file asli. Aplikasi wajib melindungi penanda
  pilihan ini bersama data sebelum mengirim. Tidak ada deteksi otomatis dari magic.
- `decompress_file` memerlukan tepat satu stream. Byte tambahan ditolak.
  `bin/smoke.dart` menguji kontrak dari sisi pemanggil termasuk kasus gagal.
- Pemrosesan menggunakan path lokal agar byte media tidak perlu disalin ke Dart.
  File antara tetap berupa data sensitif dan aplikasi harus mengelola masa hidupnya.

## 11. ADR 002 — foto dan publikasi file

Tambahkan compressPhoto di adapter Flutter. image, webp dan kamadak-exif hanya
digunakan di adapter. API memilih WebP atau sumber bersih, menghasilkan thumbnail
dan mengembalikan waktu terpisah. Foto diproses di memori dengan batas input
tersendiri. KPK1, API streaming dan MSRV core tetap. CLI memerlukan tepat satu
stream dan memublikasikan file baru melalui hard link setelah sukses.
