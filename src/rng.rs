//! A tiny, seedable random number generator: xorshift64* seeded through
//! splitmix64.
//!
//! # Why tapeout needs randomness at all
//!
//! Nothing a user sees is random. `tapeout '(a&b)|~c'` prints the same bytes
//! every time, on every machine. Randomness only appears where I test
//! tapeout itself: the property tests draw thousands of random formulas,
//! `tapeout verify` draws random chips to check, and the corruption sweep
//! adds random "far away" edits to a layout to see whether the checkers notice.
//!
//! All three have the same requirement: when something fails, I must be able
//! to get the exact same failure back from one number, the seed. So what I
//! need is not "good randomness" in the cryptographic sense. It is a
//! generator that is
//!
//! - **deterministic**: the same seed gives the same sequence on every
//!   platform, forever (so a failing seed in a bug report still fails a year
//!   later, on Windows, on a different Rust version);
//! - **statistically decent**: no obvious patterns that would make the random
//!   formulas cluster around a few shapes and skip whole regions of the input
//!   space;
//! - **dependency-free**: tapeout ships with zero crates, so `rand` is out.
//!
//! # The two algorithms
//!
//! [`splitmix64`] is the finaliser of Java 8's `SplittableRandom` (Steele, Lea
//! and Flood, "Fast splittable pseudorandom number generators", 2014), in the C
//! form Sebastiano Vigna publishes as `splitmix64.c`
//! (<https://prng.di.unimi.it/>). It takes any 64-bit value and scrambles it
//! thoroughly: flipping one input bit flips about half the output bits. I use
//! it for two jobs. First, to turn "case number i under base seed s" into an
//! independent-looking seed, `splitmix64(splitmix64(s) ^ i)`, so neighbouring
//! cases don't get neighbouring sequences (the sweep scrambles its layout index
//! into a seed too). Second, to initialise the main generator's state, which
//! fixes xorshift's one weak spot (below).
//!
//! [`Rng`] is xorshift64* (Marsaglia's xorshift with Vigna's multiplicative
//! scrambler on the output). Its state is one `u64`; each step is three
//! shift-xors and one multiply. Its one weakness is that the all-zero state is
//! a fixed point: zero shifted and xored is still zero, forever. That is why
//! [`Rng::new`] never uses the seed directly. It runs the seed through
//! `splitmix64` first, and in the single case where that lands on zero, it
//! substitutes a fixed non-zero constant. So `Rng::new(0)` works like any
//! other seed.
//!
//! I rejected two alternatives. A plain linear congruential generator is just
//! as short, but its low bits repeat with short periods, so every caller
//! would have to remember to read only the high ones; xorshift64* is as short
//! and has no such trap. A larger generator such as xoshiro256** (256 bits
//! of state) is stronger than anything here needs.

/// The step constant of splitmix64: 2^64 divided by the golden ratio, rounded
/// to an odd number. Adding it each step walks through all 2^64 states before
/// repeating (any odd increment does that); this particular one spreads
/// consecutive inputs far apart.
const GOLDEN_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// The multiplier Vigna chose for the xorshift64* output scrambler. The raw
/// xorshift state is linear in every bit. Multiplying by this odd constant
/// carries each bit up into every bit above it, so the high bits of the
/// output are well mixed while the low ones barely change: bit 0 of the
/// output is bit 0 of the state. That's why [`Rng::below`] reads the high
/// bits.
const XORSHIFT_STAR_MULTIPLIER: u64 = 0x2545_F491_4F6C_DD1D;

/// The state I fall back to when `splitmix64(seed)` happens to be zero. Any
/// non-zero value works; I reuse the golden-ratio constant so there is no
/// second magic number to explain.
const NONZERO_FALLBACK: u64 = GOLDEN_GAMMA;

// ANCHOR: splitmix64
/// Scrambles one 64-bit value into another, as splitmix64 does.
///
/// It is a pure function, so `splitmix64(x)` is the same everywhere: that is
/// what makes "case 17 under seed 0x5EED" a stable name for one exact formula.
/// I use it to derive per-case seeds (`splitmix64(splitmix64(base) ^ i)`,
/// in [`case_seed`](crate::generate::case_seed)) and to seed
/// [`Rng`].
///
/// Every operation wraps on overflow, deliberately: the algorithm is defined
/// in arithmetic modulo 2^64, and Rust would panic on overflow in a debug
/// build if I used plain `+` and `*`.
///
/// # Examples
///
/// ```
/// use tapeout::rng::splitmix64;
/// // The published reference value: splitmix64 of 0.
/// assert_eq!(splitmix64(0), 0xE220_A839_7B1D_CDAF);
/// ```
#[must_use]
pub fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(GOLDEN_GAMMA);
    // Two rounds of xor-shift-multiply. The shifts (30, 27, 31) and the two
    // multipliers are David Stafford's "Mix13" constants, which
    // SplittableRandom adopted; he chose them by search so that every input
    // bit affects every output bit.
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
// ANCHOR_END: splitmix64

/// A seedable xorshift64* generator.
///
/// One `u64` of state, no allocation, `Copy`-free on purpose: if I could copy
/// an `Rng` by accident, two parts of a test would quietly draw the same
/// "random" numbers. Clone it explicitly if that is ever what I mean.
///
/// Invariant: `state` is never zero (zero is xorshift's fixed point; see the
/// module docs). [`Rng::new`] establishes it and [`Rng::next_u64`] preserves
/// it, because a xorshift step is a bijection on non-zero states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng {
    /// The current xorshift state. Never zero.
    state: u64,
}

impl Rng {
    /// Creates a generator from any seed, including 0.
    ///
    /// The seed goes through [`splitmix64`] first. Two reasons: small seeds
    /// like 1, 2, 3 would otherwise start xorshift in nearly identical states
    /// with mostly-zero bits, and the zero seed would be stuck at zero.
    ///
    /// # Examples
    ///
    /// ```
    /// use tapeout::rng::Rng;
    /// let mut a = Rng::new(0x5EED);
    /// let mut b = Rng::new(0x5EED);
    /// assert_eq!(a.next_u64(), b.next_u64());
    /// ```
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let state = splitmix64(seed);
        // splitmix64 is a bijection, so exactly one seed maps to zero: the one
        // that cancels its first step's constant, 0x61C8_8646_80B5_83EB.
        // xorshift never leaves zero, so that seed starts here instead.
        let state = if state == 0 { NONZERO_FALLBACK } else { state };
        Self { state }
    }

    // ANCHOR: xorshift_step
    /// Returns the next 64 random bits.
    ///
    /// The three shift-xor steps (12, 25, 27) are Marsaglia's xorshift with
    /// Vigna's recommended triple for xorshift64*. Each one is invertible, so
    /// the state never collapses to zero and the generator visits all
    /// 2^64 − 1 non-zero states before it repeats. The final multiply only
    /// scrambles the output; it does not touch the stored state.
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(XORSHIFT_STAR_MULTIPLIER)
    }
    // ANCHOR_END: xorshift_step

    // ANCHOR: below
    /// Returns a value in `0..n`, for picking "one of n things".
    ///
    /// I use Lemire's multiply-shift instead of `next_u64() % n`: treat the
    /// 64 random bits as a fraction in [0, 1), multiply by n, and keep the
    /// integer part (the high 64 bits of a 128-bit product). It reads the
    /// high bits of the generator, which are its best ones, and it never
    /// divides. Its bias is at most n / 2^64 per value, about 10^-18 for the
    /// small n tapeout uses, far below anything a test could detect, so I skip
    /// Lemire's rejection step.
    ///
    /// `below(0)` returns 0: the product with 0 is 0. No caller asks for it,
    /// and defining it beats panicking in a test harness.
    pub fn below(&mut self, n: u64) -> u64 {
        let wide = u128::from(self.next_u64()) * u128::from(n);
        // The high half of a 64 × 64-bit product always fits in 64 bits, so
        // the conversion cannot fail; `unwrap_or` only satisfies the type.
        u64::try_from(wide >> 64).unwrap_or(0)
    }
    // ANCHOR_END: below
}

#[cfg(test)]
mod tests {
    use super::*;

    /// splitmix64 must match the published reference sequence. Seeding a
    /// splitmix64 stream with 0 and stepping it gives these values (the
    /// test vectors from Vigna's C reference implementation, `splitmix64.c`).
    /// If this ever fails, every recorded failing seed in the project would
    /// silently stop reproducing, so I pin the algorithm itself.
    #[test]
    fn splitmix64_matches_reference_vectors() {
        // The reference streams by adding GOLDEN_GAMMA to its state before
        // each output; my function adds it inside, so stepping the state by
        // GOLDEN_GAMMA between calls reproduces the stream.
        let expected = [
            0xE220_A839_7B1D_CDAF_u64,
            0x6E78_9E6A_A1B9_65F4,
            0x06C4_5D18_8009_454F,
        ];
        let mut state = 0_u64;
        for want in expected {
            assert_eq!(splitmix64(state), want);
            state = state.wrapping_add(GOLDEN_GAMMA);
        }
    }

    /// xorshift64* from `splitmix64(0x5EED)`: the first four outputs, which I
    /// computed separately with a few lines of Python (the shifts 12, 25,
    /// 27 and Vigna's multiplier, masked to 64 bits) and pasted here. A
    /// slip in a shift's direction or an `^=` would still give a sequence
    /// that looks random; only known answers catch it.
    #[test]
    fn xorshift_star_matches_reference_values() {
        let mut r = Rng::new(0x5EED);
        let first: Vec<u64> = (0..4).map(|_| r.next_u64()).collect();
        assert_eq!(
            first,
            [
                15_587_609_228_569_518_434,
                17_585_877_832_929_882_379,
                4_912_346_190_767_320_485,
                14_947_969_985_818_994_725,
            ]
        );
    }

    /// Seed 0 must not get stuck. A raw xorshift started at 0 would return 0
    /// forever; seeding through splitmix64 prevents it, since splitmix64
    /// maps 0 to a nonzero state (the fallback's test is the next one).
    #[test]
    fn seed_zero_is_not_stuck() {
        let mut r = Rng::new(0);
        let first = r.next_u64();
        let second = r.next_u64();
        assert_ne!(first, 0);
        assert_ne!(first, second);
    }

    /// The one seed splitmix64 maps to zero starts at the fallback, so it
    /// isn't stuck either. Seed 0 above never gets near the fallback; this
    /// is the seed that does.
    #[test]
    fn the_seed_that_maps_to_zero_uses_the_fallback() {
        let seed = 0x61C8_8646_80B5_83EB;
        assert_eq!(splitmix64(seed), 0);
        let mut r = Rng::new(seed);
        assert_eq!(r.state, NONZERO_FALLBACK);
        assert_ne!(r.next_u64(), 0);
    }

    /// Different seeds give different streams. Not a proof of quality, but it
    /// catches the classic bug of ignoring the seed.
    #[test]
    fn different_seeds_differ() {
        assert_ne!(Rng::new(1).next_u64(), Rng::new(2).next_u64());
    }

    /// `below(n)` stays in range and, over many draws, hits every value of a
    /// small range. That's what the formula generator needs: every variable
    /// and every operator must actually come up.
    #[test]
    fn below_stays_in_range_and_covers_it() {
        let mut r = Rng::new(0x5EED);
        let mut seen = [false; 6];
        for _ in 0..10_000 {
            let v = r.below(6);
            assert!(v < 6);
            seen[usize::try_from(v).unwrap()] = true;
        }
        assert!(seen.iter().all(|&s| s), "{seen:?}");
        assert_eq!(r.below(1), 0);
        assert_eq!(r.below(0), 0);
    }

    /// A crude uniformity check: 60,000 draws over 6 buckets should put
    /// roughly 10,000 in each. A broken `below` (for example one that reads
    /// only the low bits of a weak generator) skews badly long before this
    /// tolerance. The bound is loose, so the test can't flake.
    #[test]
    fn below_is_roughly_uniform() {
        let mut r = Rng::new(7);
        let mut counts = [0_u32; 6];
        for _ in 0..60_000 {
            counts[usize::try_from(r.below(6)).unwrap()] += 1;
        }
        for c in counts {
            assert!((9_000..=11_000).contains(&c), "{counts:?}");
        }
    }
}
