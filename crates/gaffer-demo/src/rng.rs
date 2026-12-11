//! Small, dependency-free deterministic random stream.
//!
//! The demo must not depend on any extra crate for its fake data, so it uses
//! SplitMix64 directly. Every stream is derived from an explicit seed; there is
//! no clock, OS entropy or global state anywhere.

/// SplitMix64 generator.
pub(crate) struct Rng {
    state: u64,
}

impl Rng {
    /// Creates a stream from a seed.
    pub(crate) fn from_seed(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Returns the next 64-bit value.
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform integer in `0..bound` (`0` when `bound` is zero).
    pub(crate) fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.next_u64() % bound
        }
    }

    /// Inclusive integer range.
    pub(crate) fn range(&mut self, low: i64, high: i64) -> i64 {
        debug_assert!(low <= high);
        low + self.below((high - low + 1) as u64) as i64
    }

    /// In-place Fisher-Yates shuffle.
    pub(crate) fn shuffle<T>(&mut self, items: &mut [T]) {
        for index in (1..items.len()).rev() {
            let swap = self.below((index + 1) as u64) as usize;
            items.swap(index, swap);
        }
    }
}

/// Mixes a master seed with a salt into a fresh deterministic stream seed.
pub(crate) fn mix_seed(seed: u64, salt: u64) -> u64 {
    let mut rng = Rng::from_seed(seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    rng.next_u64()
}

/// Stable FNV-1a hash of a string, used to derive per-player values.
pub(crate) fn hash_str(value: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
