//! Bit I/O, urutan bit LSB-first (seperti DEFLATE).

use crate::error::{Error, Result};

pub struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl BitWriter {
    /// Lanjutkan menulis ke belakang `prefix` (bit stream mulai di batas byte).
    pub fn from_prefix(prefix: Vec<u8>) -> Self {
        BitWriter { out: prefix, acc: 0, n: 0 }
    }

    #[inline]
    pub fn write(&mut self, value: u32, bits: u32) {
        debug_assert!(bits <= 24);
        let mask = if bits == 0 { 0 } else { (1u32 << bits) - 1 };
        self.acc |= ((value & mask) as u64) << self.n;
        self.n += bits;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u64,
    n: u32,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        BitReader { data, pos: 0, acc: 0, n: 0 }
    }

    #[inline]
    fn refill(&mut self) {
        while self.n <= 56 && self.pos < self.data.len() {
            self.acc |= (self.data[self.pos] as u64) << self.n;
            self.pos += 1;
            self.n += 8;
        }
    }

    #[inline]
    pub fn peek(&mut self, bits: u32) -> u32 {
        self.refill();
        (self.acc & ((1u64 << bits) - 1)) as u32
    }

    #[inline]
    pub fn consume(&mut self, bits: u32) -> Result<()> {
        if self.n < bits {
            return Err(Error::Corrupt("bitstream habis"));
        }
        self.acc >>= bits;
        self.n -= bits;
        Ok(())
    }

    #[inline]
    pub fn read(&mut self, bits: u32) -> Result<u32> {
        if bits == 0 {
            return Ok(0);
        }
        let v = self.peek(bits);
        self.consume(bits)?;
        Ok(v)
    }
}
