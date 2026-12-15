//! LZ77 byte-oriented, format mirip LZ4 (tapi tanpa batasan akhir-blok).
//!
//! Sequence: token (hi nibble = literal, lo nibble = match-4; 15 berarti ada byte
//! ekstensi 255..) | literal | offset u16 LE | ekstensi match.
//! Sequence terakhir hanya berisi literal (data habis setelah literal).

use crate::error::{Error, Result};

const MIN_MATCH: usize = 4;
const MAX_OFFSET: usize = 65_535;
const NIL: u32 = u32::MAX;

#[inline]
fn read_u32(d: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}

#[inline]
fn hash(v: u32, bits: u32) -> usize {
    (v.wrapping_mul(2_654_435_761) >> (32 - bits)) as usize
}

#[inline]
fn ext_len(v: usize) -> usize {
    if v >= 15 { 1 + (v - 15) / 255 } else { 0 }
}

fn push_ext(out: &mut Vec<u8>, v: usize) {
    if v >= 15 {
        let mut r = v - 15;
        while r >= 255 {
            out.push(255);
            r -= 255;
        }
        out.push(r as u8);
    }
}

/// Tulis satu sequence. `m` = (offset, panjang match) atau None untuk sequence akhir.
fn emit(out: &mut Vec<u8>, lits: &[u8], m: Option<(usize, usize)>, limit: usize) -> bool {
    let ll = lits.len();
    let mm = m.map_or(0, |(_, l)| l - MIN_MATCH);
    let size = 1 + ext_len(ll) + ll + m.map_or(0, |_| 2 + ext_len(mm));
    if out.len() + size >= limit {
        return false;
    }
    out.push(((ll.min(15) as u8) << 4) | mm.min(15) as u8);
    push_ext(out, ll);
    out.extend_from_slice(lits);
    if let Some((off, _)) = m {
        out.extend_from_slice(&(off as u16).to_le_bytes());
        push_ext(out, mm);
    }
    true
}

pub fn encode(input: &[u8], out: &mut Vec<u8>, limit: usize, level: u8, table: &mut Vec<u32>) -> bool {
    let n = input.len();
    let lv = level.clamp(1, 9) as u32;
    let bits = 12 + (lv - 1) / 2; // 12..=16
    let shift = 3 + (lv + 1) / 2; // 4..=8 (makin kecil = skip lebih agresif)
    table.clear();
    table.resize(1 << bits, NIL);

    let (mut anchor, mut i, mut miss) = (0usize, 0usize, 0u32);
    while i + MIN_MATCH <= n {
        let seq = read_u32(input, i);
        let h = hash(seq, bits);
        let cand = table[h];
        table[h] = i as u32;
        if cand != NIL {
            let c = cand as usize;
            if i - c <= MAX_OFFSET && read_u32(input, c) == seq {
                // perluas ke belakang (menyerap literal), lalu ke depan
                let (mut mi, mut mc) = (i, c);
                while mi > anchor && mc > 0 && input[mi - 1] == input[mc - 1] {
                    mi -= 1;
                    mc -= 1;
                }
                let mut len = (i - mi) + MIN_MATCH;
                while mi + len < n && input[mc + len] == input[mi + len] {
                    len += 1;
                }
                if !emit(out, &input[anchor..mi], Some((mi - mc, len)), limit) {
                    return false;
                }
                i = mi + len;
                anchor = i;
                miss = 0;
                if i >= 2 && i - 2 + MIN_MATCH <= n {
                    let p = i - 2;
                    table[hash(read_u32(input, p), bits)] = p as u32;
                }
                continue;
            }
        }
        miss += 1;
        i += 1 + (miss >> shift) as usize;
    }
    emit(out, &input[anchor..], None, limit)
}

fn read_ext(input: &[u8], i: &mut usize, mut v: usize) -> Result<usize> {
    loop {
        let b = *input.get(*i).ok_or(Error::Corrupt("lz: ekstensi terpotong"))?;
        *i += 1;
        v += b as usize;
        if b != 255 {
            return Ok(v);
        }
    }
}

pub fn decode(input: &[u8], out: &mut Vec<u8>, raw_len: usize) -> Result<()> {
    let start = out.len();
    let mut i = 0;
    loop {
        let tok = *input.get(i).ok_or(Error::Corrupt("lz: token hilang"))?;
        i += 1;
        let mut ll = (tok >> 4) as usize;
        if ll == 15 {
            ll = read_ext(input, &mut i, ll)?;
        }
        if ll > input.len() - i {
            return Err(Error::Corrupt("lz: literal melewati akhir data"));
        }
        if out.len() - start + ll > raw_len {
            return Err(Error::Corrupt("lz: output melebihi ukuran blok"));
        }
        out.extend_from_slice(&input[i..i + ll]);
        i += ll;
        if i == input.len() {
            break;
        }
        if i + 2 > input.len() {
            return Err(Error::Corrupt("lz: offset terpotong"));
        }
        let off = u16::from_le_bytes([input[i], input[i + 1]]) as usize;
        i += 2;
        let mut ml = (tok & 15) as usize;
        if ml == 15 {
            ml = read_ext(input, &mut i, ml)?;
        }
        ml += MIN_MATCH;
        let written = out.len() - start;
        if off == 0 || off > written {
            return Err(Error::Corrupt("lz: offset di luar jangkauan"));
        }
        if written + ml > raw_len {
            return Err(Error::Corrupt("lz: output melebihi ukuran blok"));
        }
        let from = out.len() - off;
        if off >= ml {
            out.extend_from_within(from..from + ml);
        } else {
            for k in 0..ml {
                let b = out[from + k];
                out.push(b);
            }
        }
    }
    if out.len() - start != raw_len {
        return Err(Error::Corrupt("lz: ukuran output tidak sesuai"));
    }
    Ok(())
}
