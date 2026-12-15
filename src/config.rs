use crate::error::{Error, Result};

pub const MIN_BLOCK_SIZE: usize = 1 << 12;
pub const MAX_BLOCK_SIZE: usize = 1 << 24;
pub const DEFAULT_BLOCK_SIZE: usize = 1 << 18;
pub const DEFAULT_MAX_MEMORY: usize = 256 << 20;

/// Codec yang tersedia. `Store` bukan codec sungguhan, melainkan fallback
/// tingkat-frame untuk blok yang tidak bisa dikecilkan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    /// Data disimpan apa adanya.
    Store = 0,
    /// Run-length encoding (PackBits): sangat cepat untuk data berulang.
    Rle = 1,
    /// LZ77 byte-oriented gaya LZ4: cepat, rasio sedang.
    Lz = 2,
    /// Huffman order-0 kanonik: entropi saja, tanpa pencarian match.
    Huffman = 3,
    /// LZ77 (hash chain + lazy) + dua tabel Huffman gaya DEFLATE: rasio terbaik.
    Lzh = 4,
}

impl Codec {
    /// Empat codec kompresi (tanpa `Store`).
    pub const ALL: [Codec; 4] = [Codec::Rle, Codec::Lz, Codec::Huffman, Codec::Lzh];

    pub fn id(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_id(id: u8) -> Option<Codec> {
        Some(match id {
            0 => Codec::Store,
            1 => Codec::Rle,
            2 => Codec::Lz,
            3 => Codec::Huffman,
            4 => Codec::Lzh,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Codec::Store => "store",
            Codec::Rle => "rle",
            Codec::Lz => "lz",
            Codec::Huffman => "huffman",
            Codec::Lzh => "lzh",
        }
    }

    pub fn from_name(s: &str) -> Option<Codec> {
        match s.to_ascii_lowercase().as_str() {
            "store" => Some(Codec::Store),
            "rle" => Some(Codec::Rle),
            "lz" => Some(Codec::Lz),
            "huffman" | "huff" => Some(Codec::Huffman),
            "lzh" => Some(Codec::Lzh),
            _ => None,
        }
    }
}

/// Batas sumber daya. Berlaku untuk kompresi maupun dekompresi.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Batas atas memori kerja (buffer blok + scratch codec), dalam byte.
    pub max_memory: usize,
    /// Batas total byte yang dihasilkan: stream terkompresi saat kompresi,
    /// data asli saat dekompresi (perlindungan decompression bomb).
    pub max_output: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_memory: DEFAULT_MAX_MEMORY, max_output: u64::MAX }
    }
}

impl Limits {
    pub fn unlimited() -> Self {
        Limits { max_memory: usize::MAX, max_output: u64::MAX }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Pilih codec terbaik per blok secara adaptif.
    Auto,
    /// Selalu pakai satu codec (dengan fallback `Store` bila tidak mengecil).
    Fixed(Codec),
}

#[derive(Clone, Debug)]
pub struct Config {
    pub mode: Mode,
    /// 1 (tercepat) .. 9 (rasio terbaik).
    pub level: u8,
    /// Ukuran blok; dibulatkan ke pangkat dua dalam 4 KiB..16 MiB.
    pub block_size: usize,
    /// Sertakan CRC-32 per blok.
    pub checksum: bool,
    pub limits: Limits,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            mode: Mode::Auto,
            level: 6,
            block_size: DEFAULT_BLOCK_SIZE,
            checksum: true,
            limits: Limits::default(),
        }
    }
}

impl Config {
    pub fn auto() -> Self {
        Self::default()
    }
    pub fn fixed(codec: Codec) -> Self {
        Config { mode: Mode::Fixed(codec), ..Self::default() }
    }
    pub fn level(mut self, level: u8) -> Self {
        self.level = level;
        self
    }
    pub fn block_size(mut self, bytes: usize) -> Self {
        self.block_size = bytes;
        self
    }
    pub fn checksum(mut self, on: bool) -> Self {
        self.checksum = on;
        self
    }
    pub fn max_memory(mut self, bytes: usize) -> Self {
        self.limits.max_memory = bytes;
        self
    }
    pub fn max_output(mut self, bytes: u64) -> Self {
        self.limits.max_output = bytes;
        self
    }

    /// Validasi dan normalisasi (level dicek, block_size dibulatkan ke pangkat dua,
    /// lalu diperkecil otomatis bila memori melebihi `limits.max_memory`).
    pub(crate) fn normalized(&self) -> Result<Config> {
        if !(1..=9).contains(&self.level) {
            return Err(Error::InvalidConfig("level harus 1..=9"));
        }
        let mut c = self.clone();
        let mut b = c.block_size.clamp(MIN_BLOCK_SIZE, MAX_BLOCK_SIZE);
        b = 1usize << (usize::BITS - 1 - b.leading_zeros()); // pangkat dua <= b
        loop {
            c.block_size = b;
            let need = encoder_memory(&c);
            if need <= c.limits.max_memory {
                return Ok(c);
            }
            if b <= MIN_BLOCK_SIZE {
                return Err(Error::MemoryLimit { needed: need, limit: c.limits.max_memory });
            }
            b /= 2;
        }
    }
}

const SLACK: usize = 16 * 1024;
const DECODE_TABLES: usize = 2 * (1 << 15) * 4;

fn encode_scratch(codec: Codec, b: usize) -> usize {
    match codec {
        Codec::Store | Codec::Rle => 0,
        Codec::Lz => (1 << 16) * 4,
        Codec::Huffman => 8 * 1024,
        Codec::Lzh => 4 * b + 2 * (1 << 15) * 4 + 16 * 1024,
    }
}

/// Perkiraan batas atas memori kerja `Encoder` untuk konfigurasi ini.
pub fn encoder_memory(cfg: &Config) -> usize {
    let b = cfg.block_size;
    let scratch = match cfg.mode {
        Mode::Fixed(c) => encode_scratch(c, b),
        Mode::Auto => {
            let mut m = encode_scratch(Codec::Lz, b).max(encode_scratch(Codec::Huffman, b));
            if cfg.level >= 3 {
                m = m.max(encode_scratch(Codec::Lzh, b));
            }
            m
        }
    };
    b.saturating_mul(3).saturating_add(scratch).saturating_add(SLACK)
}

/// Perkiraan batas atas memori kerja `Decoder` untuk ukuran blok tertentu.
pub fn decoder_memory(block_size: usize) -> usize {
    block_size.saturating_mul(2).saturating_add(DECODE_TABLES).saturating_add(SLACK)
}
