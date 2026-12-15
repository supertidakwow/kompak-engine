//! Dispatch ke empat codec. Semua codec bekerja per blok independen.

pub(crate) mod huff;
pub(crate) mod lz;
pub(crate) mod lzh;
pub(crate) mod rle;

use crate::config::Codec;
use crate::error::Result;

/// Buffer kerja yang dipakai ulang antar blok.
#[derive(Default)]
pub(crate) struct Scratch {
    pub lz_table: Vec<u32>,
    pub lzh: lzh::LzhScratch,
}

/// Kompres `input` ke `out` (harus kosong). Mengembalikan `false` jika hasilnya
/// tidak bisa lebih kecil dari `limit`; isi `out` lalu tidak berarti.
pub(crate) fn encode_block(
    codec: Codec,
    input: &[u8],
    out: &mut Vec<u8>,
    limit: usize,
    level: u8,
    sc: &mut Scratch,
) -> bool {
    out.clear();
    out.reserve_exact(limit);
    match codec {
        Codec::Store => false,
        Codec::Rle => rle::encode(input, out, limit),
        Codec::Lz => lz::encode(input, out, limit, level, &mut sc.lz_table),
        Codec::Huffman => huff::encode(input, out, limit),
        Codec::Lzh => lzh::encode(input, out, limit, level, &mut sc.lzh),
    }
}

/// Dekompres tepat `raw_len` byte, ditambahkan ke `out`.
pub(crate) fn decode_block(codec: Codec, input: &[u8], out: &mut Vec<u8>, raw_len: usize) -> Result<()> {
    match codec {
        Codec::Store => {
            out.extend_from_slice(input);
            Ok(())
        }
        Codec::Rle => rle::decode(input, out, raw_len),
        Codec::Lz => lz::decode(input, out, raw_len),
        Codec::Huffman => huff::decode(input, out, raw_len),
        Codec::Lzh => lzh::decode(input, out, raw_len),
    }
}
