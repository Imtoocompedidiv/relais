//! SplitMix64 (Steele, Lea and Flood, 2014). Good enough for jitter and for
//! drawing lives, and small enough to be the same everywhere.

#[derive(Clone)]
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn word(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut word = self.0;
        word = (word ^ (word >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        word = (word ^ (word >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        word ^ (word >> 31)
    }

    /// A number under `bound`, which must not be zero.
    pub fn under(&mut self, bound: u64) -> u64 {
        ((self.word() as u128 * bound as u128) >> 64) as u64
    }

    /// True once in `count` times on average.
    pub fn once_in(&mut self, count: u64) -> bool {
        self.under(count) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::Random;

    // First outputs of the reference implementation for the seed 1234567.
    #[test]
    fn published_vector() {
        let mut random = Random::new(1_234_567);
        let expected = [6457827717110365317u64, 3203168211198807973, 9817491932198370423];
        assert_eq!([(); 3].map(|()| random.word()), expected);
    }
}
