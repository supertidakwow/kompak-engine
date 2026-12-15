//! RLE gaya PackBits.
//!  c < 128  : (c+1) byte literal mengikuti
//!  c >= 128 : byte berikutnya diulang (c-128+3) kali (3..=130)

use crate::error::{Error, Result};

fn flush_literals(out: &mut Vec<u8>, mut lits: &[u8]) {
    while !lits.is_empty() {
        let n = lits.len().min(128);
        out.push((n - 1) as u8);
        out.extend_from_slice(&lits[..n]);
        lits = &lits[n..];
    }
}

/// `false` bila hasil tidak bisa lebih kecil dari `limit`.
pub fn encode(input: &[u8], out: &mut Vec<u8>, limit: usize) -> bool {
    let n = input.len();
    let (mut i, mut lit_start) = (0, 0);
    while i < n {
        let b = input[i];
        let mut j = i + 1;
        while j < n && input[j] == b && j - i < 130 {
            j += 1;
        }
        let run = j - i;
        if run >= 3 {
            flush_literals(out, &input[lit_start..i]);
            out.push(128 + (run - 3) as u8);
            out.push(b);
            i = j;
            lit_start = i;
        } else {
            i = j;
        }
        // Literal tertunda pasti memakan >= pend byte (+1 header per 128): batas bawah
        // ukuran akhir. Bila sudah melewati `limit`, berhenti (juga menjaga memori).
        let pend = i - lit_start;
        if out.len() + pend + pend / 128 + 3 >= limit {
            return false;
        }
    }
    flush_literals(out, &input[lit_start..n]);
    out.len() < limit
}

pub fn decode(input: &[u8], out: &mut Vec<u8>, raw_len: usize) -> Result<()> {
    let start = out.len();
    let mut i = 0;
    while i < input.len() {
        let c = input[i] as usize;
        i += 1;
        let written = out.len() - start;
        if c < 128 {
            let n = c + 1;
            if i + n > input.len() {
                return Err(Error::Corrupt("rle: literal melewati akhir data"));
            }
            if written + n > raw_len {
                return Err(Error::Corrupt("rle: output melebihi ukuran blok"));
            }
            out.extend_from_slice(&input[i..i + n]);
            i += n;
        } else {
            let n = c - 128 + 3;
            let b = *input.get(i).ok_or(Error::Corrupt("rle: run terpotong"))?;
            i += 1;
            if written + n > raw_len {
                return Err(Error::Corrupt("rle: output melebihi ukuran blok"));
            }
            out.resize(out.len() + n, b);
        }
    }
    if out.len() - start != raw_len {
        return Err(Error::Corrupt("rle: ukuran output tidak sesuai"));
    }
    Ok(())
}
