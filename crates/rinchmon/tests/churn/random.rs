//! The churn's numbers: pseudo-random, and the same run every time.

/// A xorshift generator: the same sequence on every run, so a failure
/// repeats.
pub(crate) struct Random(u64);

impl Random {
    /// The generator at its fixed seed.
    pub(crate) fn new() -> Self {
        Self(0x9E37_79B9_7F4A_7C15)
    }

    /// A number below `bound`.
    pub(crate) fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound.max(1)
    }
}
