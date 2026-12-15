use kompak::*;
use std::io::{self, Read, Write};

// ---------------------------------------------------------------- util

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn text(n: usize, seed: u64) -> Vec<u8> {
    let words = ["rust", "kompresi", "data", "blok", "stream", "memori", "adaptif", "huffman", "dan", "yang", "untuk", "the", "of"];
    let mut r = Rng(seed);
    let mut v = Vec::with_capacity(n + 16);
    while v.len() < n {
        v.extend_from_slice(words[(r.next() % words.len() as u64) as usize].as_bytes());
        v.push(if r.next() % 9 == 0 { b'\n' } else { b' ' });
    }
    v.truncate(n);
    v
}

fn runs(n: usize, seed: u64) -> Vec<u8> {
    let mut r = Rng(seed);
    let mut v = Vec::new();
    while v.len() < n {
        let b = r.next() as u8;
        let len = 1 + (r.next() % 600) as usize;
        v.extend(std::iter::repeat(b).take(len));
    }
    v.truncate(n);
    v
}

fn random(n: usize, seed: u64) -> Vec<u8> {
    let mut r = Rng(seed);
    (0..n).map(|_| r.next() as u8).collect()
}

fn mixed(n: usize) -> Vec<u8> {
    let mut v = text(n / 3, 1);
    v.extend(random(n / 3, 2));
    v.extend(runs(n - v.len(), 3));
    v
}

fn corpora() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("kosong", vec![]),
        ("1 byte", vec![42]),
        ("2 byte", vec![1, 1]),
        ("kecil", b"abcabcabcabc".to_vec()),
        ("teks", text(300_000, 7)),
        ("runs", runs(300_000, 8)),
        ("acak", random(150_000, 9)),
        ("campuran", mixed(900_000)),
        ("nol", vec![0u8; 1_000_000]),
        ("semua byte", (0..=255u8).cycle().take(70_000).collect()),
    ]
}

/// Writer yang hanya menerima potongan kecil (menguji streaming sebenarnya).
struct Dribble<W>(W, usize);
impl<W: Write> Write for Dribble<W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = b.len().min(self.1);
        self.0.write(&b[..n])
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Reader yang hanya mengembalikan potongan kecil.
struct Slow<R>(R, usize);
impl<R: Read> Read for Slow<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = b.len().min(self.1);
        self.0.read(&mut b[..n])
    }
}

fn all_modes() -> Vec<Config> {
    let mut v = vec![Config::auto().level(1), Config::auto().level(6), Config::auto().level(9)];
    for c in Codec::ALL {
        v.push(Config::fixed(c).level(5).block_size(1 << 16));
    }
    v.push(Config::fixed(Codec::Store));
    v
}

// ---------------------------------------------------------------- tests

#[test]
fn roundtrip_all_modes_and_corpora() {
    for (name, data) in corpora() {
        for cfg in all_modes() {
            let packed = compress(&data, &cfg).unwrap_or_else(|e| panic!("{name} {:?}: {e}", cfg.mode));
            let back = decompress(&packed, &Limits::default())
                .unwrap_or_else(|e| panic!("{name} {:?}: {e}", cfg.mode));
            assert_eq!(back, data, "{name} {:?} level {}", cfg.mode, cfg.level);
        }
    }
}

#[test]
fn never_much_larger_than_input() {
    let data = random(500_000, 5);
    let packed = compress(&data, &Config::auto()).unwrap();
    // overhead: header 8 + per blok 13 + penutup 9
    assert!(packed.len() <= data.len() + 8 + 9 + 13 * 3, "{}", packed.len());
}

#[test]
fn streaming_with_tiny_chunks_matches_oneshot_roundtrip() {
    // Data pendek agar chunk=1 tetap cepat.
    let data = mixed(30_000);
    for chunk in [1usize, 7, 4096, 100_000] {
        let cfg = Config::auto().block_size(1 << 12);
        let mut enc = Encoder::new(Dribble(Vec::new(), 3), cfg).unwrap();
        for piece in data.chunks(chunk) {
            enc.write_all(piece).unwrap();
        }
        let (Dribble(packed, _), stats) = enc.finish().unwrap();
        assert_eq!(stats.raw_bytes, data.len() as u64);
        assert_eq!(stats.compressed_bytes, packed.len() as u64);
        for rd in [1usize, 13, 5000, 1 << 20] {
            let mut dec = Decoder::new(Slow(&packed[..], 5), &Limits::default()).unwrap();
            let mut out = Vec::new();
            let mut buf = vec![0u8; rd];
            loop {
                let n = dec.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n]);
            }
            assert_eq!(out, data, "chunk {chunk} read {rd}");
        }
    }
}

#[test]
fn stream_helpers_and_stats() {
    let data = text(700_000, 11);
    let mut packed = Vec::new();
    let s1 = compress_stream(&data[..], &mut packed, &Config::auto()).unwrap();
    assert_eq!(s1.raw_bytes, data.len() as u64);
    assert_eq!(s1.compressed_bytes, packed.len() as u64);
    assert_eq!(s1.codec_blocks.iter().sum::<u64>(), s1.blocks);
    let mut out = Vec::new();
    let s2 = decompress_stream(&packed[..], &mut out, &Limits::default()).unwrap();
    assert_eq!(out, data);
    assert_eq!(s2.raw_bytes, s1.raw_bytes);
    assert_eq!(s2.compressed_bytes, s1.compressed_bytes);
    assert_eq!(s2.codec_blocks, s1.codec_blocks);
}

#[test]
fn adaptive_picks_sensible_codecs() {
    let stats = |data: &[u8], level: u8| {
        let mut sink = Vec::new();
        compress_stream(data, &mut sink, &Config::auto().level(level)).unwrap()
    };
    // data acak -> semua Store
    let s = stats(&random(600_000, 1), 6);
    assert_eq!(s.codec_blocks[Codec::Store.id() as usize], s.blocks, "{s}");
    // run panjang pada level cepat -> Rle
    let s = stats(&vec![7u8; 600_000], 1);
    assert_eq!(s.codec_blocks[Codec::Rle.id() as usize], s.blocks, "{s}");
    // teks pada level default -> Lzh mendominasi, dan mengecil banyak
    let t = text(600_000, 2);
    let s = stats(&t, 6);
    assert!(s.codec_blocks[Codec::Lzh.id() as usize] >= 1, "{s}");
    assert!(s.ratio() < 0.35, "{s}");
    // campuran -> lebih dari satu jenis codec
    let s = stats(&mixed(1_500_000), 6);
    let kinds = s.codec_blocks.iter().filter(|&&n| n > 0).count();
    assert!(kinds >= 2, "{s}");
    // auto tidak pernah lebih buruk dari Lz tetap (+ overhead kecil)
    let m = mixed(1_500_000);
    let auto = compress(&m, &Config::auto().level(6)).unwrap().len();
    let lz = compress(&m, &Config::fixed(Codec::Lz).level(6)).unwrap().len();
    assert!(auto <= lz + 64, "auto {auto} lz {lz}");
}

#[test]
fn output_limit_stops_decompression_bomb() {
    let bomb = compress(&vec![0u8; 50_000_000], &Config::auto()).unwrap();
    assert!(bomb.len() < 500_000, "bom seharusnya sangat kecil: {}", bomb.len());
    let lim = Limits { max_output: 1_000_000, ..Limits::default() };
    assert!(matches!(decompress(&bomb, &lim), Err(Error::OutputLimit { .. })));
    // streaming: berhenti tanpa menulis melebihi batas
    let mut sink = Vec::new();
    let r = decompress_stream(&bomb[..], &mut sink, &lim);
    assert!(matches!(r, Err(Error::OutputLimit { .. })));
    assert!(sink.len() as u64 <= 1_000_000);
    // batas pas diterima
    let ok = Limits { max_output: 50_000_000, ..Limits::default() };
    assert_eq!(decompress(&bomb, &ok).unwrap().len(), 50_000_000);
}

#[test]
fn output_limit_on_compression() {
    let data = random(200_000, 3);
    let cfg = Config::auto().max_output(50_000);
    assert!(matches!(compress(&data, &cfg), Err(Error::OutputLimit { .. })));
    let cfg = Config::auto().max_output(1_000_000);
    assert!(compress(&data, &cfg).is_ok());
}

#[test]
fn memory_limit_shrinks_blocks_or_fails() {
    // Cukup untuk blok kecil: blok diperkecil otomatis.
    let cfg = Config::auto().block_size(1 << 22).max_memory(2 << 20);
    let enc = Encoder::new(Vec::new(), cfg.clone()).unwrap();
    assert!(enc.block_size() < (1 << 22));
    assert!(encoder_memory(&Config { block_size: enc.block_size(), ..cfg.clone() }) <= 2 << 20);
    let data = mixed(1_000_000);
    let packed = compress(&data, &cfg).unwrap();
    assert_eq!(decompress(&packed, &Limits::default()).unwrap(), data);
    // Terlalu kecil walau blok minimum.
    let cfg = Config::auto().max_memory(10_000);
    assert!(matches!(Encoder::new(Vec::new(), cfg), Err(Error::MemoryLimit { .. })));
    // Decoder menolak stream yang butuh blok besar.
    let big = compress(&mixed(3_000_000), &Config::auto().block_size(1 << 22)).unwrap();
    let lim = Limits { max_memory: 1 << 20, max_output: u64::MAX };
    assert!(matches!(decompress(&big, &lim), Err(Error::MemoryLimit { .. })));
    // ...tetapi menerimanya bila memori cukup.
    let lim = Limits { max_memory: decoder_memory(1 << 22), max_output: u64::MAX };
    assert!(decompress(&big, &lim).is_ok());
}

#[test]
fn invalid_config_and_bad_input() {
    assert!(matches!(Encoder::new(Vec::new(), Config::auto().level(0)), Err(Error::InvalidConfig(_))));
    assert!(matches!(Encoder::new(Vec::new(), Config::auto().level(10)), Err(Error::InvalidConfig(_))));
    assert!(matches!(decompress(b"", &Limits::default()), Err(Error::BadMagic)));
    assert!(matches!(decompress(b"NOPE1234567890", &Limits::default()), Err(Error::BadMagic)));
}

#[test]
fn truncation_is_always_detected() {
    let data = mixed(120_000);
    let packed = compress(&data, &Config::auto().block_size(1 << 14)).unwrap();
    let mut r = Rng(5);
    let mut cuts: Vec<usize> = (0..packed.len().min(64)).collect();
    cuts.extend((0..300).map(|_| (r.next() as usize) % packed.len()));
    for cut in cuts {
        assert!(decompress(&packed[..cut], &Limits::default()).is_err(), "cut {cut}");
    }
}

#[test]
fn corruption_never_panics_and_never_yields_wrong_data() {
    let data = mixed(150_000);
    let packed = compress(&data, &Config::auto().block_size(1 << 14)).unwrap();
    let mut r = Rng(77);
    let lim = Limits { max_memory: 64 << 20, max_output: 10 << 20 };
    for _ in 0..1500 {
        let mut bad = packed.clone();
        for _ in 0..(1 + r.next() % 3) {
            let i = (r.next() as usize) % bad.len();
            bad[i] ^= 1 << (r.next() % 8);
        }
        if let Ok(d) = decompress(&bad, &lim) {
            assert_eq!(d, data); // lolos checksum hanya jika benar-benar identik
        }
    }
}

#[test]
fn garbage_payload_for_every_codec_never_panics() {
    // Header valid, checksum dimatikan: decoder codec harus kuat terhadap sampah.
    let mut r = Rng(1234);
    for codec in [Codec::Store, Codec::Rle, Codec::Lz, Codec::Huffman, Codec::Lzh] {
        for round in 0..400 {
            let raw_len = 1 + (r.next() % 5000) as usize;
            let comp_len = if codec == Codec::Store { raw_len } else { 1 + (r.next() as usize % raw_len) };
            let mut payload: Vec<u8> = (0..comp_len).map(|_| r.next() as u8).collect();
            if round % 3 == 0 && codec == Codec::Huffman && comp_len > 128 {
                for b in &mut payload[..128] {
                    *b = 0x44; // panjang kode kecil -> tabel valid
                }
            }
            let mut s = Vec::new();
            s.extend_from_slice(b"KPK1");
            s.extend_from_slice(&[0, 16, 0, 0]);
            s.push(codec.id());
            s.extend_from_slice(&(raw_len as u32).to_le_bytes());
            s.extend_from_slice(&(comp_len as u32).to_le_bytes());
            s.extend_from_slice(&payload);
            s.push(0xFF);
            s.extend_from_slice(&(raw_len as u64).to_le_bytes());
            let _ = decompress(&s, &Limits::default()); // Ok atau Err, asal tidak panic
        }
    }
}

#[test]
fn encoder_flush_makes_sync_point() {
    let mut enc = Encoder::new(Vec::new(), Config::auto()).unwrap();
    enc.write_all(&text(1000, 1)).unwrap();
    enc.flush().unwrap();
    enc.write_all(&text(1000, 2)).unwrap();
    let (packed, stats) = enc.finish().unwrap();
    assert_eq!(stats.blocks, 2);
    let mut expect = text(1000, 1);
    expect.extend(text(1000, 2));
    assert_eq!(decompress(&packed, &Limits::default()).unwrap(), expect);
}

#[test]
fn error_roundtrips_through_io_error() {
    let bomb = compress(&vec![0u8; 5_000_000], &Config::auto()).unwrap();
    let lim = Limits { max_output: 1000, ..Limits::default() };
    let mut dec = Decoder::new(&bomb[..], &lim).unwrap();
    let e = dec.read_to_end(&mut Vec::new()).unwrap_err();
    assert!(matches!(unwrap_io(e), Error::OutputLimit { .. }));
}

#[test]
fn checksum_can_be_disabled() {
    let data = text(100_000, 4);
    let with = compress(&data, &Config::auto()).unwrap();
    let without = compress(&data, &Config::auto().checksum(false)).unwrap();
    assert!(without.len() < with.len());
    assert_eq!(decompress(&without, &Limits::default()).unwrap(), data);
}
