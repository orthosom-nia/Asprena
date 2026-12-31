//! A quick hash for names, caches and summaries of shapes. The one of the standard library
//! is made to withstand chosen keys, which nobody sends here.

use std::hash::{BuildHasherDefault, Hasher};

pub(crate) type Map<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Quick>>;

pub(crate) struct Quick(u64);

impl Default for Quick {
    fn default() -> Self {
        Self(0x243f_6a88_85a3_08d3)
    }
}

impl Quick {
    fn add(&mut self, v: u64) {
        // Both halves of the product: every bit of `v` reaches every bit of the sum.
        let p = u128::from(self.0 ^ v) * 0x9e37_79b9_7f4a_7c15_u128;
        self.0 = (p as u64 ^ (p >> 64) as u64).rotate_left(23);
    }
}

impl Hasher for Quick {
    // Every write carries a width tag in the top byte, so write_u8(1),
    // write_u32(1) and write_u64(1) are different inputs, not the same
    // number arriving three ways. (Hashes are never persisted.)
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut v = [0; 8];
            v[..part.len()].copy_from_slice(part);
            self.add(u64::from_le_bytes(v));
        }
        self.add((bytes.len() as u64) | (0x06 << 56));
    }
    fn write_u8(&mut self, v: u8) {
        self.add(u64::from(v) | (0x01 << 56));
    }
    fn write_u16(&mut self, v: u16) {
        self.add(u64::from(v) | (0x02 << 56));
    }
    fn write_u32(&mut self, v: u32) {
        self.add(u64::from(v) | (0x03 << 56));
    }
    fn write_u64(&mut self, v: u64) {
        self.add(v);
        self.add(0x04 << 56);
    }
    fn write_usize(&mut self, v: usize) {
        self.add(v as u64);
        self.add(0x05 << 56);
    }
    fn write_i8(&mut self, v: i8) {
        self.add(u64::from(v as u8) | (0x11 << 56));
    }
    fn write_i16(&mut self, v: i16) {
        self.add(u64::from(v as u16) | (0x12 << 56));
    }
    fn write_i32(&mut self, v: i32) {
        self.add(u64::from(v as u32) | (0x13 << 56));
    }
    fn write_i64(&mut self, v: i64) {
        self.add(v as u64);
        self.add(0x14 << 56);
    }
    fn write_isize(&mut self, v: isize) {
        self.add(v as u64);
        self.add(0x15 << 56);
    }
    fn finish(&self) -> u64 {
        let p = u128::from(self.0) * 0xa076_1d64_78bd_642f_u128;
        p as u64 ^ (p >> 64) as u64
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::hash::Hash;

    use super::*;

    fn of(v: impl Hash) -> u64 {
        let mut h = Quick::default();
        v.hash(&mut h);
        h.finish()
    }

    #[test]
    fn similar_things_get_different_numbers() {
        let mut seen = HashSet::new();
        let mut n = 0;
        let mut add = |h: u64| {
            seen.insert(h);
            n += 1;
        };
        for x in 0..200_u32 {
            for y in 0..200_u32 {
                // As places of shapes: mostly zeros at the end.
                add(of(((x as f32).to_bits(), (y as f32 * 0.5).to_bits(), 0_u32)));
                add(of((x, y, "a")));
            }
        }
        for s in ["", "a", "ab", "ba", "12345678", "123456789", "12345678\0", "日本", "日本語"] {
            add(of(s));
            add(of((s, 0_u8)));
        }
        for zeros in 1..50 {
            add(of(vec![0_u64; zeros]));
        }
        // The width of an integer write is part of the input.
        let widths = [of(1_u8), of(1_u16), of(1_u32), of(1_u64), of(1_usize), of(1_i32), of(1_i64)];
        assert_eq!(widths.iter().collect::<HashSet<_>>().len(), widths.len());
        assert_eq!(seen.len(), n);
        // The low bits choose the place in a map.
        let low: HashSet<u64> = (0..1024_u64).map(|i| of(i << 40) % 4096).collect();
        assert!(low.len() > 850, "{}", low.len());
    }
}
