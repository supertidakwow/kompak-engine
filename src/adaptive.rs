//! Pemilihan codec adaptif per blok.
//!
//! Strategi sederhana namun berbasis data:
//! 1. Analisis cepat pada sampel blok: entropi order-0 dan fraksi run (byte == byte sebelumnya).
//! 2. Coba codec murah dulu (Lz), lalu perluas kandidat sesuai sinyal:
//!    - fraksi run tinggi  -> Rle
//!    - Lz menemukan redundansi, atau entropi rendah -> Lzh (level >= 3), atau Huffman (level 2)
//! 3. Tiap percobaan dibatasi ukuran kandidat terbaik saat ini, jadi codec yang
//!    jelas kalah berhenti lebih awal. Bila semuanya >= ukuran asli: Store.

use crate::codec::{encode_block, Scratch};
use crate::config::{Codec, Config, Mode};

pub(crate) struct Analysis {
    pub entropy: f64,
    pub run_frac: f64,
}

pub(crate) fn analyze(input: &[u8]) -> Analysis {
    const S: usize = 8192;
    let mut hist = [0u32; 256];
    let (mut total, mut runs) = (0usize, 0usize);
    let mut visit = |s: &[u8]| {
        for &b in s {
            hist[b as usize] += 1;
        }
        runs += s.windows(2).filter(|w| w[0] == w[1]).count();
        total += s.len();
    };
    if input.len() <= 4 * S {
        visit(input);
    } else {
        for k in 0..4 {
            let start = (input.len() - S) * k / 3;
            visit(&input[start..start + S]);
        }
    }
    let t = total.max(1) as f64;
    let entropy = hist
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = c as f64 / t;
            -p * p.log2()
        })
        .sum();
    Analysis { entropy, run_frac: runs as f64 / t }
}

struct Picker<'a> {
    input: &'a [u8],
    level: u8,
    best: &'a mut Vec<u8>,
    trial: &'a mut Vec<u8>,
    sc: &'a mut Scratch,
    best_size: usize,
    best_codec: Codec,
}

impl<'a> Picker<'a> {
    fn try_codec(&mut self, codec: Codec) {
        if encode_block(codec, self.input, self.trial, self.best_size, self.level, self.sc)
            && self.trial.len() < self.best_size
        {
            std::mem::swap(self.best, self.trial);
            self.best_size = self.best.len();
            self.best_codec = codec;
        }
    }
}

/// Pilih dan jalankan codec untuk satu blok. Hasil kompresi ada di `best`
/// kecuali bila yang dikembalikan `Codec::Store` (pakai `input` apa adanya).
pub(crate) fn compress_block(
    cfg: &Config,
    input: &[u8],
    best: &mut Vec<u8>,
    trial: &mut Vec<u8>,
    sc: &mut Scratch,
) -> Codec {
    let mut p = Picker {
        input,
        level: cfg.level,
        best,
        trial,
        sc,
        best_size: input.len(),
        best_codec: Codec::Store,
    };
    match cfg.mode {
        Mode::Fixed(Codec::Store) => {}
        Mode::Fixed(c) => p.try_codec(c),
        Mode::Auto => {
            let a = analyze(input);
            if cfg.level <= 2 && a.run_frac >= 0.9 {
                p.try_codec(Codec::Rle);
            } else {
                p.try_codec(Codec::Lz);
                if a.run_frac >= 0.3 {
                    p.try_codec(Codec::Rle);
                }
                let lz_ratio = p.best_size as f64 / input.len() as f64;
                if cfg.level >= 3 && (lz_ratio < 0.97 || a.entropy <= 7.5) {
                    p.try_codec(Codec::Lzh);
                } else if cfg.level >= 2 && a.entropy <= 7.5 {
                    p.try_codec(Codec::Huffman);
                }
            }
        }
    }
    p.best_codec
}
