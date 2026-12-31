/// A tiny deterministic PRNG for non-security use (plugin IDs, test noise).
#[derive(Clone, Copy, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_is_not_constant() {
        let mut r = Rng::new(7);
        let a = r.next_u64();
        let b = r.next_u64();
        assert_ne!(a, b);
    }
}
