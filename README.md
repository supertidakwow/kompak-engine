# kompak

Library kompresi **lossless** native Rust, tanpa dependency. Rust 1.75+.
[Panduan Flutter, uji file lokal dan demo enkripsi KripPGC](bindings/flutter/README.md)


- **4 codec**: `Rle` (PackBits), `Lz` (LZ77 byte-oriented gaya LZ4), `Huffman` (order-0 kanonik),
  `Lzh` (LZ77 hash-chain + lazy matching + 2 tabel Huffman, gaya DEFLATE). `Store` adalah fallback frame.
- **API terpadu**: `Config` + `Limits` yang sama untuk semua codec.
- **Streaming**: `Encoder<W: Write>` dan `Decoder<R: Read>`; memori O(ukuran blok).
- **Adaptif**: `Mode::Auto` memilih codec per blok.
- **Batas**: `Limits { max_memory, max_output }`.
- **CLI + benchmark**: `kompak c | d | info | bench`.

## API

```rust
use kompak::{compress, decompress, Config, Limits, Codec, Encoder, Decoder};
use std::io::{Read, Write};

// Sekali jalan
let packed = compress(&data, &Config::auto().level(6))?;
let data   = decompress(&packed, &Limits::default())?;

// Codec tetap + batas sumber daya
let cfg = Config::fixed(Codec::Lz).block_size(1 << 16).max_memory(8 << 20).max_output(1 << 30);

// Streaming
let mut enc = Encoder::new(File::create("x.kpk")?, Config::auto())?;
enc.write_all(b"...")?;                  // boleh berkali-kali, sebesar apa pun
let (_file, stats) = enc.finish()?;      // wajib: menulis penutup stream
let mut dec = Decoder::new(File::open("x.kpk")?, &Limits::default())?;
dec.read_to_end(&mut out)?;
// Atau: compress_stream(reader, writer, &cfg) / decompress_stream(reader, writer, &limits)
```

## Cara kerja adaptif

Per blok: analisis cepat (entropi order-0 + fraksi run pada sampel) lalu `Lz` dicoba dulu;
`Rle` ditambahkan bila run tinggi; `Lzh` (level >= 3) bila `Lz` menemukan redundansi atau entropi
rendah, selain itu `Huffman` (level 2). Setiap percobaan dibatasi ukuran kandidat terbaik saat ini,
sehingga codec yang jelas kalah berhenti lebih awal. Bila tidak ada yang lebih kecil: `Store`.
Level 1-2 sengaja memilih jalur cepat (mis. run >= 90% langsung `Rle`).

## Batas sumber daya

- `max_memory`: batas atas memori kerja buffer utama (blok masuk + 2 buffer keluaran + scratch codec;
  lihat `encoder_memory()` / `decoder_memory()`). Encoder **memperkecil blok otomatis** (min 4 KiB);
  bila tetap tidak muat -> `Error::MemoryLimit`. Decoder menolak stream yang butuh blok lebih besar
  dari batas, sebelum mengalokasikan apa pun.
- `max_output`: kompresi = total byte stream terkompresi; dekompresi = total byte data asli
  (decompression bomb ditolak per blok **sebelum** didekode -> `Error::OutputLimit`).
  Ukuran blok/payload di header divalidasi ketat.

## Format

```
header : "KPK1" | flags u8 (bit0 = CRC per blok) | log2(block_size) u8 | 0 0
blok   : codec u8 | raw_len u32 | payload_len u32 | payload | [crc32(raw) u32]
akhir  : 0xFF | total_raw u64          (tanpa ini stream dianggap terpotong)
```
Blok independen (tanpa window lintas-blok): memori terbatas, kerusakan tidak menjalar, dan
blok bisa diparalelkan nanti. Konsekuensinya rasio sedikit turun dibanding satu window panjang.

## Batasan

Single-thread; Lzh paling lambat untuk kompresi (puluhan MB/s pada data redundan, turun di level tinggi);
estimasi memori mencakup buffer utama, bukan alokasi kecil (tabel Huffman, heap pohon).

## Pengembangan

    cargo test --release     # 15 test integrasi + doctest
    cargo run --release -- bench --size 4m
    cargo run --release -- bench file1 file2

## Keamanan file CLI

Gunakan direktori tepercaya dan path tujuan baru. Perintah `c` dan `d` menolak
file tujuan yang sudah ada, termasuk file sumber sendiri. Hasil disiapkan di
direktori tujuan lalu dipublikasikan dengan hard link setelah sukses. Jika
filesystem tidak mendukung hard link, pilih lokasi lain. Crash dapat meninggalkan
file sementara. Perintah `d` dan `info` memerlukan satu stream KPK1 hingga EOF.
Untuk stdout, buang seluruh hasil jika proses gagal karena sebagian byte mungkin
sudah terkirim. Jangan gunakan pengalihan shell ke sumber atau file penting.

Untuk [konversi foto ke WebP dan thumbnail](bindings/flutter/README.md#foto-untuk-duodle)
gunakan API Flutter `compressPhoto`. Perintah CLI KPK1 tetap lossless.
