//! Huffman kanonik dengan batas panjang kode (dipakai codec Huffman dan Lzh).

use crate::bitio::BitReader;
use crate::error::{Error, Result};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub const MAX_CODE_LEN: u32 = 15;

fn tree_lengths(f: &[u64]) -> Vec<u8> {
    let mut lens = vec![0u8; f.len()];
    let syms: Vec<usize> = (0..f.len()).filter(|&i| f[i] > 0).collect();
    match syms.len() {
        0 => return lens,
        1 => {
            lens[syms[0]] = 1;
            return lens;
        }
        _ => {}
    }
    const NONE: usize = usize::MAX;
    let mut nodes: Vec<(usize, usize)> = Vec::with_capacity(syms.len() * 2);
    let mut heap = BinaryHeap::new();
    for (i, &s) in syms.iter().enumerate() {
        nodes.push((NONE, NONE));
        heap.push(Reverse((f[s], i)));
    }
    while heap.len() > 1 {
        let Reverse((fa, a)) = heap.pop().unwrap();
        let Reverse((fb, b)) = heap.pop().unwrap();
        nodes.push((a, b));
        heap.push(Reverse((fa + fb, nodes.len() - 1)));
    }
    let mut stack = vec![(nodes.len() - 1, 0u32)];
    while let Some((idx, depth)) = stack.pop() {
        let (l, r) = nodes[idx];
        if l == NONE {
            lens[syms[idx]] = depth.min(255) as u8;
        } else {
            stack.push((l, depth + 1));
            stack.push((r, depth + 1));
        }
    }
    lens
}

/// Panjang kode per simbol, dijamin <= `max_len`.
pub fn build_lengths(freqs: &[u32], max_len: u32) -> Vec<u8> {
    let mut f: Vec<u64> = freqs.iter().map(|&x| x as u64).collect();
    loop {
        let lens = tree_lengths(&f);
        if lens.iter().all(|&l| (l as u32) <= max_len) {
            return lens;
        }
        for x in f.iter_mut() {
            if *x > 0 {
                *x = (*x + 1) / 2;
            }
        }
    }
}

/// Kode kanonik, bit sudah dibalik agar bisa ditulis LSB-first.
pub fn canonical_codes(lens: &[u8]) -> Vec<u16> {
    let mut bl_count = [0u32; 16];
    for &l in lens {
        if l > 0 {
            bl_count[l as usize] += 1;
        }
    }
    let mut next = [0u32; 17];
    let mut code = 0u32;
    for bits in 1..=15usize {
        code = (code + bl_count[bits - 1]) << 1;
        next[bits] = code;
    }
    let mut codes = vec![0u16; lens.len()];
    for (sym, &l) in lens.iter().enumerate() {
        if l > 0 {
            let c = next[l as usize];
            next[l as usize] += 1;
            codes[sym] = (c as u16).reverse_bits() >> (16 - l as u32);
        }
    }
    codes
}

/// Tabel dekode satu-lookup: entry = (simbol << 8) | panjang.
pub struct DecodeTable {
    bits: u32,
    entries: Vec<u32>,
}

impl DecodeTable {
    pub fn new(lens: &[u8]) -> Result<Self> {
        let mut kraft = 0u32;
        let mut max = 1u32;
        for &l in lens {
            if l > 0 {
                if l as u32 > MAX_CODE_LEN {
                    return Err(Error::Corrupt("panjang kode tidak valid"));
                }
                kraft += 1 << (MAX_CODE_LEN - l as u32);
                max = max.max(l as u32);
            }
        }
        if kraft > (1 << MAX_CODE_LEN) {
            return Err(Error::Corrupt("kode Huffman over-subscribed"));
        }
        let codes = canonical_codes(lens);
        let size = 1usize << max;
        let mut entries = vec![0u32; size];
        for (sym, &l) in lens.iter().enumerate() {
            if l == 0 {
                continue;
            }
            let step = 1usize << l;
            let mut idx = codes[sym] as usize;
            while idx < size {
                entries[idx] = ((sym as u32) << 8) | l as u32;
                idx += step;
            }
        }
        Ok(DecodeTable { bits: max, entries })
    }

    #[inline]
    pub fn decode(&self, r: &mut BitReader) -> Result<usize> {
        let e = self.entries[r.peek(self.bits) as usize];
        let len = e & 0xFF;
        if len == 0 {
            return Err(Error::Corrupt("kode Huffman tidak dikenal"));
        }
        r.consume(len)?;
        Ok((e >> 8) as usize)
    }
}
