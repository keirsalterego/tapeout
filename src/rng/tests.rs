//! Unit tests for `rng.rs`. I keep them out of that file so it reads as
//! the random number generator alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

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
