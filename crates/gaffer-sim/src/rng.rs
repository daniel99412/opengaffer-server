//! Deterministic random stream shared by the whole simulation.

use rand::Rng;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;

/// Wrapper around [`ChaCha8Rng`] with the handful of primitives the engine
/// needs.
pub(crate) struct Roller {
    rng: ChaCha8Rng,
}

impl Roller {
    /// Seeds the stream from the caller-supplied match seed.
    pub(crate) fn new(seed: u64) -> Self {
        Self {
            rng: ChaCha8Rng::seed_from_u64(seed),
        }
    }

    /// Uniform value in `[0.0, 1.0)`.
    pub(crate) fn unit(&mut self) -> f64 {
        self.rng.random_range(0.0..1.0)
    }

    /// Returns `true` with the given probability.
    pub(crate) fn chance(&mut self, probability: f64) -> bool {
        self.unit() < probability
    }

    /// Uniform match minute in `1..=90`.
    pub(crate) fn minute(&mut self) -> u8 {
        self.rng.random_range(1..=90)
    }

    /// Uniform minute inside the inclusive `low..=high` range.
    pub(crate) fn minute_between(&mut self, low: u8, high: u8) -> u8 {
        if low >= high {
            return low;
        }
        self.rng.random_range(low..=high)
    }

    /// Uniform integer in `0..bound`.
    pub(crate) fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.rng.random_range(0..bound)
        }
    }

    /// Knuth's Poisson sampler, capped at a generous 64 draws.
    pub(crate) fn poisson(&mut self, lambda: f64) -> u32 {
        let limit = (-lambda.max(0.0)).exp();
        let mut product = 1.0;
        let mut count = 0;
        while count < 64 {
            product *= self.unit();
            if product <= limit {
                return count;
            }
            count += 1;
        }
        count
    }
}
