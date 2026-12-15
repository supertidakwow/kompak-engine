//! LZ77 (hash chain + lazy matching) + dua tabel Huffman kanonik (gaya DEFLATE).
//! Format blok: 286 + 30 panjang kode (4 bit) | token terkode. Tanpa EOB; berhenti
//! setelah `raw_len` byte dihasilkan. Token disimpan sebagai u32:
//!   literal: 0..=255 | match: bit31 | (len << 16) | (dist - 1)

use crate::bitio::{BitReader, BitWriter};
use crate::error::{Error, Result};
use crate::huffman::{build_lengths, canonical_codes, DecodeTable, MAX_CODE_LEN};

const WINDOW: usize = 32768;
const MASK: usize = WINDOW - 1;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const HASH_BITS: u32 = 15;
const NIL: u32 = u32::MAX;
const MATCH_FLAG: u32 = 1 << 31;
const NUM_LITLEN: usize = 286;
const NUM_DIST: usize = 30;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
    131, 163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
    13, 13,
];

#[derive(Default)]
pub struct LzhScratch {
    head: Vec<u32>,
    prev: Vec<u32>,
    tokens: Vec<u32>,
}

#[inline]
fn len_symbol(len: usize) -> usize {
    LEN_BASE.partition_point(|&b| (b as usize) <= len) - 1
}

#[inline]
fn dist_symbol(dist: usize) -> usize {
    let d = (dist - 1) as u32;
    if d < 4 {
        d as usize
    } else {
        let l = 31 - d.leading_zeros();
        (2 * l + ((d >> (l - 1)) & 1)) as usize
    }
}

struct Matcher<'a> {
    data: &'a [u8],
    head: &'a mut Vec<u32>,
    prev: &'a mut Vec<u32>,
    max_chain: u32,
    nice_len: usize,
}

impl<'a> Matcher<'a> {
    #[inline]
    fn hash(&self, i: usize) -> usize {
        let v = self.data[i] as u32 | (self.data[i + 1] as u32) << 8 | (self.data[i + 2] as u32) << 16;
        (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    }

    #[inline]
    fn insert(&mut self, i: usize) {
        let h = self.hash(i);
        self.prev[i & MASK] = self.head[h];
        self.head[h] = i as u32;
    }

    /// Match terpanjang di posisi `i` (i belum di-insert).
    fn find(&self, i: usize) -> (usize, usize) {
        let data = self.data;
        let max_len = MAX_MATCH.min(data.len() - i);
        let (mut best_len, mut best_dist) = (0usize, 0usize);
        let mut cand = self.head[self.hash(i)];
        let mut chain = self.max_chain;
        while cand != NIL && chain > 0 {
            let c = cand as usize;
            let dist = i - c;
            if dist > WINDOW {
                break;
            }
            if best_len < max_len && data[c + best_len] == data[i + best_len] {
                let mut l = 0;
                while l < max_len && data[c + l] == data[i + l] {
                    l += 1;
                }
                if l > best_len {
                    best_len = l;
                    best_dist = dist;
                    if l >= max_len || l >= self.nice_len {
                        break;
                    }
                }
            }
            let next = self.prev[c & MASK];
            if next != NIL && next as usize >= c {
                break; // entri basi di ring buffer
            }
            cand = next;
            chain -= 1;
        }
        if best_len >= MIN_MATCH { (best_len, best_dist) } else { (0, 0) }
    }
}

fn tokenize(data: &[u8], level: u8, sc: &mut LzhScratch) {
    let n = data.len();
    let lv = level.clamp(1, 9) as usize;
    let lazy = lv >= 4;
    sc.head.clear();
    sc.head.resize(1 << HASH_BITS, NIL);
    sc.prev.clear();
    sc.prev.resize(WINDOW, NIL);
    sc.tokens.clear();
    sc.tokens.reserve_exact(n);
    let tokens = &mut sc.tokens;
    let mut m = Matcher {
        data,
        head: &mut sc.head,
        prev: &mut sc.prev,
        max_chain: [4, 8, 16, 32, 64, 128, 256, 512, 1024][lv - 1],
        nice_len: [8, 16, 32, 32, 64, 128, 128, 258, 258][lv - 1],
    };
    let mut i = 0;
    while i < n {
        if i + MIN_MATCH > n {
            tokens.push(data[i] as u32);
            i += 1;
            continue;
        }
        let (len, dist) = m.find(i);
        m.insert(i);
        if len == 0 {
            tokens.push(data[i] as u32);
            i += 1;
            continue;
        }
        if lazy && len < m.nice_len && i + 1 + MIN_MATCH <= n {
            let (len2, _) = m.find(i + 1);
            if len2 > len {
                tokens.push(data[i] as u32);
                i += 1;
                continue;
            }
        }
        tokens.push(MATCH_FLAG | ((len as u32) << 16) | (dist as u32 - 1));
        for j in i + 1..i + len {
            if j + MIN_MATCH <= n {
                m.insert(j);
            }
        }
        i += len;
    }
}

pub fn encode(input: &[u8], out: &mut Vec<u8>, limit: usize, level: u8, sc: &mut LzhScratch) -> bool {
    tokenize(input, level, sc);
    let mut lit_freq = vec![0u32; NUM_LITLEN];
    let mut dist_freq = vec![0u32; NUM_DIST];
    let mut extra_bits = 0u64;
    for &t in &sc.tokens {
        if t & MATCH_FLAG == 0 {
            lit_freq[t as usize] += 1;
        } else {
            let len = ((t >> 16) & 0x1FF) as usize;
            let dist = (t & 0xFFFF) as usize + 1;
            let (ls, ds) = (len_symbol(len), dist_symbol(dist));
            lit_freq[257 + ls] += 1;
            dist_freq[ds] += 1;
            extra_bits += (LEN_EXTRA[ls] + DIST_EXTRA[ds]) as u64;
        }
    }
    let lit_lens = build_lengths(&lit_freq, MAX_CODE_LEN);
    let dist_lens = build_lengths(&dist_freq, MAX_CODE_LEN);
    let mut bits = 4 * (NUM_LITLEN + NUM_DIST) as u64 + extra_bits;
    bits += lit_freq.iter().zip(&lit_lens).map(|(&f, &l)| f as u64 * l as u64).sum::<u64>();
    bits += dist_freq.iter().zip(&dist_lens).map(|(&f, &l)| f as u64 * l as u64).sum::<u64>();
    if (bits + 7) / 8 >= limit as u64 {
        return false;
    }

    let lit_codes = canonical_codes(&lit_lens);
    let dist_codes = canonical_codes(&dist_lens);
    let mut w = BitWriter::from_prefix(std::mem::take(out));
    for &l in lit_lens.iter().chain(dist_lens.iter()) {
        w.write(l as u32, 4);
    }
    for &t in &sc.tokens {
        if t & MATCH_FLAG == 0 {
            w.write(lit_codes[t as usize] as u32, lit_lens[t as usize] as u32);
        } else {
            let len = ((t >> 16) & 0x1FF) as usize;
            let dist = (t & 0xFFFF) as usize + 1;
            let ls = len_symbol(len);
            let sym = 257 + ls;
            w.write(lit_codes[sym] as u32, lit_lens[sym] as u32);
            w.write((len - LEN_BASE[ls] as usize) as u32, LEN_EXTRA[ls] as u32);
            let ds = dist_symbol(dist);
            w.write(dist_codes[ds] as u32, dist_lens[ds] as u32);
            w.write((dist - DIST_BASE[ds] as usize) as u32, DIST_EXTRA[ds] as u32);
        }
    }
    *out = w.finish();
    out.len() < limit
}

pub fn decode(input: &[u8], out: &mut Vec<u8>, raw_len: usize) -> Result<()> {
    let start = out.len();
    let mut r = BitReader::new(input);
    let mut lit_lens = [0u8; NUM_LITLEN];
    let mut dist_lens = [0u8; NUM_DIST];
    for l in lit_lens.iter_mut().chain(dist_lens.iter_mut()) {
        *l = r.read(4)? as u8;
    }
    let lit_table = DecodeTable::new(&lit_lens)?;
    let dist_table = DecodeTable::new(&dist_lens)?;

    while out.len() - start < raw_len {
        let sym = lit_table.decode(&mut r)?;
        if sym < 256 {
            out.push(sym as u8);
        } else {
            let li = sym.wrapping_sub(257);
            if li >= LEN_BASE.len() {
                return Err(Error::Corrupt("lzh: simbol panjang tidak valid"));
            }
            let len = LEN_BASE[li] as usize + r.read(LEN_EXTRA[li] as u32)? as usize;
            let ds = dist_table.decode(&mut r)?;
            if ds >= DIST_BASE.len() {
                return Err(Error::Corrupt("lzh: simbol jarak tidak valid"));
            }
            let dist = DIST_BASE[ds] as usize + r.read(DIST_EXTRA[ds] as u32)? as usize;
            let written = out.len() - start;
            if dist > written {
                return Err(Error::Corrupt("lzh: jarak melewati awal blok"));
            }
            if written + len > raw_len {
                return Err(Error::Corrupt("lzh: output melebihi ukuran blok"));
            }
            let from = out.len() - dist;
            if dist >= len {
                out.extend_from_within(from..from + len);
            } else {
                for k in 0..len {
                    let b = out[from + k];
                    out.push(b);
                }
            }
        }
    }
    Ok(())
}
