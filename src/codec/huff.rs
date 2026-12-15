//! Huffman order-0: 256 panjang kode (nibble) + bitstream simbol.
//! Jumlah simbol diketahui dari `raw_len` di header blok, jadi tak perlu EOB.

use crate::bitio::{BitReader, BitWriter};
use crate::error::{Error, Result};
use crate::huffman::{build_lengths, canonical_codes, DecodeTable, MAX_CODE_LEN};

const HEADER: usize = 128;

pub fn encode(input: &[u8], out: &mut Vec<u8>, limit: usize) -> bool {
    let mut freq = [0u32; 256];
    for &b in input {
        freq[b as usize] += 1;
    }
    let lens = build_lengths(&freq, MAX_CODE_LEN);
    let bits: u64 = freq.iter().zip(&lens).map(|(&f, &l)| f as u64 * l as u64).sum();
    if HEADER as u64 + (bits + 7) / 8 >= limit as u64 {
        return false;
    }
    for pair in lens.chunks(2) {
        out.push(pair[0] | (pair[1] << 4));
    }
    let codes = canonical_codes(&lens);
    let mut w = BitWriter::from_prefix(std::mem::take(out));
    for &b in input {
        w.write(codes[b as usize] as u32, lens[b as usize] as u32);
    }
    *out = w.finish();
    out.len() < limit
}

pub fn decode(input: &[u8], out: &mut Vec<u8>, raw_len: usize) -> Result<()> {
    if input.len() < HEADER {
        return Err(Error::Corrupt("huffman: header terpotong"));
    }
    let mut lens = [0u8; 256];
    for (i, &b) in input[..HEADER].iter().enumerate() {
        lens[2 * i] = b & 15;
        lens[2 * i + 1] = b >> 4;
    }
    let table = DecodeTable::new(&lens)?;
    let mut r = BitReader::new(&input[HEADER..]);
    for _ in 0..raw_len {
        out.push(table.decode(&mut r)? as u8);
    }
    Ok(())
}
