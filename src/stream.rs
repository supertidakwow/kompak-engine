//! Format container + `Encoder`/`Decoder` streaming.
//!
//! ```text
//! header  : "KPK1" | flags u8 (bit0 = checksum) | log2(block_size) u8 | 0 0
//! blok    : codec u8 | raw_len u32 | payload_len u32 | payload | [crc32(raw) u32]
//! akhir   : 0xFF | total_raw u64
//! ```
//! Setiap blok independen (tanpa window lintas-blok), sehingga memori dibatasi
//! oleh ukuran blok dan kerusakan tidak menjalar.

use crate::adaptive;
use crate::codec::{decode_block, Scratch};
use crate::config::{decoder_memory, Codec, Config, Limits, MAX_BLOCK_SIZE, MIN_BLOCK_SIZE};
use crate::crc32::crc32;
use crate::error::{unwrap_io, Error, Result};
use std::fmt;
use std::io::{self, Read, Write};

const MAGIC: &[u8; 4] = b"KPK1";
const HEADER_LEN: usize = 8;
const FLAG_CHECKSUM: u8 = 1;
const END_MARKER: u8 = 0xFF;

/// Statistik satu sesi kompresi/dekompresi.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    /// Total byte data asli yang sudah diproses.
    pub raw_bytes: u64,
    /// Total byte stream terkompresi (termasuk header/framing).
    pub compressed_bytes: u64,
    pub blocks: u64,
    /// Jumlah blok per codec, diindeks `Codec::id()`.
    pub codec_blocks: [u64; 5],
    /// Byte asli per codec.
    pub codec_raw: [u64; 5],
    /// Byte terkompresi (payload) per codec.
    pub codec_payload: [u64; 5],
}

impl Stats {
    /// compressed / raw (1.0 = tidak mengecil).
    pub fn ratio(&self) -> f64 {
        if self.raw_bytes == 0 { 1.0 } else { self.compressed_bytes as f64 / self.raw_bytes as f64 }
    }

    fn record(&mut self, codec: Codec, raw: usize, payload: usize) {
        let i = codec.id() as usize;
        self.blocks += 1;
        self.codec_blocks[i] += 1;
        self.codec_raw[i] += raw as u64;
        self.codec_payload[i] += payload as u64;
    }
}

impl fmt::Display for Stats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} -> {} byte ({:.1}%), {} blok [",
            self.raw_bytes,
            self.compressed_bytes,
            self.ratio() * 100.0,
            self.blocks
        )?;
        let mut first = true;
        for id in 0..5u8 {
            let n = self.codec_blocks[id as usize];
            if n > 0 {
                if !first {
                    write!(f, ", ")?;
                }
                first = false;
                write!(f, "{} x{}", Codec::from_id(id).unwrap().name(), n)?;
            }
        }
        write!(f, "]")
    }
}

// ---------------------------------------------------------------- Encoder

/// Kompresor streaming. Data ditulis lewat `io::Write`; panggil [`Encoder::finish`]
/// untuk menulis penutup stream (wajib, tidak otomatis saat drop).
#[must_use = "panggil finish() agar stream lengkap dan valid"]
pub struct Encoder<W: Write> {
    w: W,
    cfg: Config,
    block: Vec<u8>,
    best: Vec<u8>,
    trial: Vec<u8>,
    scratch: Scratch,
    stats: Stats,
    emitted: u64,
}

impl<W: Write> Encoder<W> {
    /// Membuat encoder dan langsung menulis header. Jika `limits.max_memory` terlalu
    /// kecil untuk `block_size`, ukuran blok diperkecil otomatis (min 4 KiB);
    /// bila tetap tidak muat -> `Error::MemoryLimit`.
    pub fn new(w: W, cfg: Config) -> Result<Self> {
        let cfg = cfg.normalized()?;
        let mut enc = Encoder {
            w,
            block: Vec::with_capacity(cfg.block_size),
            best: Vec::new(),
            trial: Vec::new(),
            scratch: Scratch::default(),
            stats: Stats::default(),
            emitted: 0,
            cfg,
        };
        let mut hdr = [0u8; HEADER_LEN];
        hdr[..4].copy_from_slice(MAGIC);
        hdr[4] = if enc.cfg.checksum { FLAG_CHECKSUM } else { 0 };
        hdr[5] = enc.cfg.block_size.trailing_zeros() as u8;
        enc.emit(&hdr)?;
        Ok(enc)
    }

    /// Ukuran blok efektif setelah normalisasi/penyesuaian memori.
    pub fn block_size(&self) -> usize {
        self.cfg.block_size
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    fn emit(&mut self, bytes: &[u8]) -> Result<()> {
        if self.emitted + bytes.len() as u64 > self.cfg.limits.max_output {
            return Err(Error::OutputLimit { limit: self.cfg.limits.max_output });
        }
        self.w.write_all(bytes)?;
        self.emitted += bytes.len() as u64;
        self.stats.compressed_bytes = self.emitted;
        Ok(())
    }

    /// Variasi `write_all` yang mengembalikan `Error` asli (bukan `io::Error`).
    pub fn write_data(&mut self, mut buf: &[u8]) -> Result<()> {
        let bs = self.cfg.block_size;
        while !buf.is_empty() {
            let n = (bs - self.block.len()).min(buf.len());
            self.block.extend_from_slice(&buf[..n]);
            buf = &buf[n..];
            if self.block.len() == bs {
                self.flush_block()?;
            }
        }
        Ok(())
    }

    fn flush_block(&mut self) -> Result<()> {
        if self.block.is_empty() {
            return Ok(());
        }
        let raw_len = self.block.len();
        let codec = adaptive::compress_block(
            &self.cfg,
            &self.block,
            &mut self.best,
            &mut self.trial,
            &mut self.scratch,
        );
        let payload_len = if codec == Codec::Store { raw_len } else { self.best.len() };
        let mut hdr = [0u8; 9];
        hdr[0] = codec.id();
        hdr[1..5].copy_from_slice(&(raw_len as u32).to_le_bytes());
        hdr[5..9].copy_from_slice(&(payload_len as u32).to_le_bytes());
        let total = 9 + payload_len + if self.cfg.checksum { 4 } else { 0 };
        if self.emitted + total as u64 > self.cfg.limits.max_output {
            return Err(Error::OutputLimit { limit: self.cfg.limits.max_output });
        }
        let crc = crc32(&self.block).to_le_bytes();
        self.emit(&hdr)?;
        if codec == Codec::Store {
            self.w.write_all(&self.block)?;
        } else {
            self.w.write_all(&self.best)?;
        }
        self.emitted += payload_len as u64;
        if self.cfg.checksum {
            self.emit(&crc)?;
        }
        self.stats.compressed_bytes = self.emitted;
        self.stats.raw_bytes += raw_len as u64;
        self.stats.record(codec, raw_len, payload_len);
        self.block.clear();
        Ok(())
    }

    /// Tulis sisa data + penutup stream, kembalikan writer dan statistik.
    pub fn finish(mut self) -> Result<(W, Stats)> {
        self.flush_block()?;
        let mut end = [0u8; 9];
        end[0] = END_MARKER;
        end[1..].copy_from_slice(&self.stats.raw_bytes.to_le_bytes());
        self.emit(&end)?;
        self.w.flush()?;
        Ok((self.w, self.stats))
    }
}

impl<W: Write> Write for Encoder<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_data(buf).map_err(io::Error::from)?;
        Ok(buf.len())
    }

    /// Menutup blok berjalan (blok bisa lebih kecil dari `block_size`) lalu
    /// mem-flush writer. Jangan terlalu sering dipanggil: rasio turun.
    fn flush(&mut self) -> io::Result<()> {
        self.flush_block().map_err(io::Error::from)?;
        self.w.flush()
    }
}

// ---------------------------------------------------------------- Decoder

fn read_exact_or_trunc<R: Read>(r: &mut R, buf: &mut [u8]) -> Result<()> {
    r.read_exact(buf).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof { Error::Truncated } else { Error::Io(e) }
    })
}

/// Dekompresor streaming; mengimplementasikan `io::Read`.
pub struct Decoder<R: Read> {
    r: R,
    limits: Limits,
    block_size: usize,
    checksum: bool,
    comp: Vec<u8>,
    out: Vec<u8>,
    pos: usize,
    done: bool,
    stats: Stats,
}

impl<R: Read> Decoder<R> {
    /// Membaca dan memvalidasi header. Menolak stream yang butuh memori di atas
    /// `limits.max_memory`.
    pub fn new(mut r: R, limits: &Limits) -> Result<Self> {
        let mut h = [0u8; HEADER_LEN];
        match r.read_exact(&mut h) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Err(Error::BadMagic),
            Err(e) => return Err(e.into()),
        }
        if &h[..4] != MAGIC {
            return Err(Error::BadMagic);
        }
        if h[4] & !FLAG_CHECKSUM != 0 || h[6] != 0 || h[7] != 0 {
            return Err(Error::Unsupported("flag header tidak dikenal"));
        }
        let log2 = h[5] as u32;
        if !(MIN_BLOCK_SIZE.trailing_zeros()..=MAX_BLOCK_SIZE.trailing_zeros()).contains(&log2) {
            return Err(Error::Corrupt("ukuran blok di header tidak valid"));
        }
        let block_size = 1usize << log2;
        let need = decoder_memory(block_size);
        if need > limits.max_memory {
            return Err(Error::MemoryLimit { needed: need, limit: limits.max_memory });
        }
        Ok(Decoder {
            r,
            limits: limits.clone(),
            block_size,
            checksum: h[4] & FLAG_CHECKSUM != 0,
            comp: Vec::new(),
            out: Vec::new(),
            pos: 0,
            done: false,
            stats: Stats { compressed_bytes: HEADER_LEN as u64, ..Stats::default() },
        })
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    pub fn into_inner(self) -> R {
        self.r
    }

    /// Muat blok berikutnya ke `self.out`. `false` bila stream sudah selesai.
    fn load_block(&mut self) -> Result<bool> {
        if self.done {
            return Ok(false);
        }
        let mut id = [0u8; 1];
        read_exact_or_trunc(&mut self.r, &mut id)?;
        if id[0] == END_MARKER {
            let mut t = [0u8; 8];
            read_exact_or_trunc(&mut self.r, &mut t)?;
            if u64::from_le_bytes(t) != self.stats.raw_bytes {
                return Err(Error::Corrupt("total ukuran tidak cocok dengan penutup stream"));
            }
            self.stats.compressed_bytes += 9;
            self.done = true;
            return Ok(false);
        }
        let codec = Codec::from_id(id[0]).ok_or(Error::Corrupt("id codec tidak dikenal"))?;
        let mut h = [0u8; 8];
        read_exact_or_trunc(&mut self.r, &mut h)?;
        let raw_len = u32::from_le_bytes(h[..4].try_into().unwrap()) as usize;
        let comp_len = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
        if raw_len == 0 || raw_len > self.block_size {
            return Err(Error::Corrupt("ukuran blok di luar batas"));
        }
        if comp_len == 0 || comp_len > raw_len || (codec == Codec::Store && comp_len != raw_len) {
            return Err(Error::Corrupt("ukuran payload tidak valid"));
        }
        if self.stats.raw_bytes + raw_len as u64 > self.limits.max_output {
            return Err(Error::OutputLimit { limit: self.limits.max_output });
        }
        self.comp.clear();
        self.comp.reserve_exact(comp_len);
        self.comp.resize(comp_len, 0);
        read_exact_or_trunc(&mut self.r, &mut self.comp)?;
        let mut expected = 0u32;
        if self.checksum {
            let mut c = [0u8; 4];
            read_exact_or_trunc(&mut self.r, &mut c)?;
            expected = u32::from_le_bytes(c);
        }
        self.out.clear();
        self.out.reserve_exact(raw_len);
        decode_block(codec, &self.comp, &mut self.out, raw_len)?;
        if self.out.len() != raw_len {
            return Err(Error::Corrupt("ukuran blok hasil dekode tidak sesuai"));
        }
        if self.checksum && crc32(&self.out) != expected {
            return Err(Error::ChecksumMismatch);
        }
        self.stats.raw_bytes += raw_len as u64;
        self.stats.compressed_bytes += 9 + comp_len as u64 + if self.checksum { 4 } else { 0 };
        self.stats.record(codec, raw_len, comp_len);
        self.pos = 0;
        Ok(true)
    }

    /// Ambil blok terdekode berikutnya (zero-copy), `None` di akhir stream.
    /// Jangan dicampur dengan `Read` pada decoder yang sama.
    pub fn next_block(&mut self) -> Result<Option<&[u8]>> {
        if self.load_block()? {
            self.pos = self.out.len();
            Ok(Some(&self.out))
        } else {
            Ok(None)
        }
    }
}

impl<R: Read> Read for Decoder<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.pos < self.out.len() {
                let n = (self.out.len() - self.pos).min(buf.len());
                buf[..n].copy_from_slice(&self.out[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            if !self.load_block().map_err(io::Error::from)? {
                return Ok(0);
            }
        }
    }
}

// ---------------------------------------------------------------- helper API

/// Kompres seluruh `data` sekaligus.
pub fn compress(data: &[u8], cfg: &Config) -> Result<Vec<u8>> {
    let mut cfg = cfg.clone();
    // Jangan alokasikan blok jauh lebih besar dari datanya.
    cfg.block_size = cfg.block_size.min(data.len().next_power_of_two()).max(MIN_BLOCK_SIZE);
    let mut enc = Encoder::new(Vec::with_capacity(data.len() / 2 + 64), cfg)?;
    enc.write_data(data)?;
    Ok(enc.finish()?.0)
}

/// Dekompres seluruh `data` sekaligus.
pub fn decompress(data: &[u8], limits: &Limits) -> Result<Vec<u8>> {
    let mut dec = Decoder::new(data, limits)?;
    let mut out = Vec::new();
    while let Some(b) = dec.next_block()? {
        out.extend_from_slice(b);
    }
    Ok(out)
}

/// Kompres dari `r` ke `w` secara streaming (memori O(block_size)).
pub fn compress_stream<R: Read, W: Write>(mut r: R, w: W, cfg: &Config) -> Result<Stats> {
    let mut enc = Encoder::new(w, cfg.clone())?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(unwrap_io(e)),
        };
        enc.write_data(&buf[..n])?;
    }
    Ok(enc.finish()?.1)
}

/// Dekompres dari `r` ke `w` secara streaming.
pub fn decompress_stream<R: Read, W: Write>(r: R, mut w: W, limits: &Limits) -> Result<Stats> {
    let mut dec = Decoder::new(r, limits)?;
    while let Some(b) = dec.next_block()? {
        w.write_all(b)?;
    }
    w.flush()?;
    Ok(dec.stats().clone())
}
