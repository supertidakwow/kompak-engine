//! # kompak
//!
//! Library kompresi lossless native Rust, tanpa dependency.
//!
//! * **Empat codec**: [`Codec::Rle`], [`Codec::Lz`], [`Codec::Huffman`], [`Codec::Lzh`]
//!   (plus `Store` sebagai fallback frame bila blok tidak bisa mengecil).
//! * **API terpadu**: satu [`Config`]/[`Limits`] untuk semua codec; fungsi sekali-jalan
//!   ([`compress`], [`decompress`]), streaming ([`Encoder`], [`Decoder`],
//!   [`compress_stream`], [`decompress_stream`]).
//! * **Adaptif**: [`Mode::Auto`] memilih codec terbaik per blok dari analisis entropi
//!   dan fraksi run, dengan fallback `Store`.
//! * **Batas sumber daya**: [`Limits::max_memory`] membatasi memori kerja (blok
//!   diperkecil otomatis), [`Limits::max_output`] membatasi ukuran output
//!   (perlindungan decompression bomb).
//!
//! ```
//! use kompak::{compress, decompress, Config, Limits};
//!
//! let data = b"halo halo halo halo halo halo dunia".repeat(1000);
//! let packed = compress(&data, &Config::default())?;
//! assert!(packed.len() < data.len() / 10);
//! assert_eq!(decompress(&packed, &Limits::default())?, data);
//! # Ok::<(), kompak::Error>(())
//! ```
//!
//! Streaming:
//!
//! ```
//! use kompak::{Config, Decoder, Encoder, Limits};
//! use std::io::{Read, Write};
//!
//! let mut enc = Encoder::new(Vec::new(), Config::default())?;
//! enc.write_all(b"data yang datang sedikit demi sedikit ")?;
//! enc.write_all(b"data yang datang sedikit demi sedikit ")?;
//! let (packed, stats) = enc.finish()?;
//! assert_eq!(stats.raw_bytes, 76);
//!
//! let mut out = Vec::new();
//! Decoder::new(&packed[..], &Limits::default())?.read_to_end(&mut out)?;
//! assert_eq!(out.len(), 76);
//! # Ok::<(), kompak::Error>(())
//! ```

mod adaptive;
mod bitio;
mod codec;
mod config;
mod crc32;
mod error;
mod huffman;
mod stream;

pub use config::{
    decoder_memory, encoder_memory, Codec, Config, Limits, Mode, DEFAULT_BLOCK_SIZE,
    DEFAULT_MAX_MEMORY, MAX_BLOCK_SIZE, MIN_BLOCK_SIZE,
};
pub use crc32::crc32;
pub use error::{unwrap_io, Error, Result};
pub use stream::{
    compress, compress_stream, decompress, decompress_stream, Decoder, Encoder, Stats,
};
