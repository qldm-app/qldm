//! Byte and bit readers.

use crate::{Error, Result};

const SHORT: Error = Error::Damaged("unexpected end of data");

#[derive(Clone, Copy)]
pub struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n).ok_or(SHORT)?;
        self.0 = b;
        Ok(a)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut a = [0; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_be_bytes)
    }

    pub fn u64(&mut self) -> Result<u64> {
        self.array().map(u64::from_be_bytes)
    }

    pub fn long(&mut self, wide: bool) -> Result<u64> {
        if wide { self.u64() } else { self.u32().map(u64::from) }
    }
}

pub struct Bits {
    bytes: Vec<u8>,
    at: usize,
}

impl Bits {
    pub fn new(bytes: &[u8]) -> Bits {
        Bits {
            bytes: bytes.to_vec(),
            at: 0,
        }
    }

    /// Removes the emulation prevention bytes of H.264 and H.265.
    pub fn unescaped(bytes: &[u8]) -> Bits {
        let mut out = Vec::with_capacity(bytes.len());
        let mut zeros = 0;
        for &b in bytes {
            if zeros >= 2 && b == 3 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            out.push(b);
        }
        Bits { bytes: out, at: 0 }
    }

    pub fn get(&mut self, n: u32) -> Result<u32> {
        let mut v = 0;
        for _ in 0..n {
            let byte = self.bytes.get(self.at / 8).ok_or(SHORT)?;
            v = v << 1 | u32::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Ok(v)
    }

    pub fn flag(&mut self) -> Result<bool> {
        Ok(self.get(1)? == 1)
    }

    pub fn skip(&mut self, n: usize) {
        self.at += n;
    }

    pub fn number(&mut self) -> Result<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros > 31 {
                return Err(SHORT);
            }
        }
        Ok((1u32 << zeros) - 1 + self.get(zeros)?)
    }

    pub fn signed(&mut self) -> Result<i32> {
        let n = self.number()?;
        Ok(if n % 2 == 1 {
            n.div_ceil(2) as i32
        } else {
            -((n / 2) as i32)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_bits() {
        let mut b = Bits::new(&[0b1010_0110, 0b0100_0010, 0b1000_0000]);
        assert_eq!((0..5).map(|_| b.number().unwrap()).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
        let mut b = Bits::new(&[0b1010_0110, 0b0100_0010, 0b1000_0000]);
        assert_eq!(
            (0..5).map(|_| b.signed().unwrap()).collect::<Vec<_>>(),
            [0, 1, -1, 2, -2]
        );
        assert!(Bits::new(&[0; 9]).number().is_err());
        assert_eq!(Bits::unescaped(&[0, 0, 3, 1, 0, 0, 3]).bytes, [0, 0, 1, 0, 0]);
    }
}
