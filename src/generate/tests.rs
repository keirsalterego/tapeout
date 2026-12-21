//! Unit tests for `generate.rs`. I keep them out of that file so it reads as
//! the random design generator alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;

/// Counts the operators in a generated formula: every `~ ! & | ^`.
/// The generator writes those five characters only as operators (its
/// names are `a` to `d`, `y`, `p` and `q`), so this is an exact count of
/// the size it was asked for.
fn operator_count(f: &str) -> u32 {
    let n = f.chars().filter(|c| "~!&|^".contains(*c)).count();
    u32::try_from(n).unwrap()
}

/// The generator's one hard promise: exactly `size` operators, for every
/// size the checks use and many seeds.
#[test]
fn gen_expr_has_exact_operator_count() {
    for seed in 0..200 {
        let mut rng = Rng::new(seed);
        for size in 0..=15 {
            let f = gen_expr(&mut rng, size);
            assert_eq!(operator_count(&f), size, "seed {seed} size {size}: {f}");
        }
    }
}

/// Same seed, same formula. Every "rerun this seed" message depends on
/// it, so I pin the formula itself: comparing two runs with each other
/// would also pass a generator that quietly changed what a seed means.
#[test]
fn gen_expr_is_deterministic() {
    assert_eq!(
        gen_expr(&mut Rng::new(99), 6),
        "((b & 1)^(b | (c&(c^d)^a)))"
    );
}

/// Over 2,000 draws the generator uses both NOT spellings, all three
/// binary operators, both constants, all four variables, named outputs,
/// spaced operators and a binary operator outside every parenthesis.
/// Unspaced operators are only loosely pinned, since `&` also matches
/// ` & `. A generator that silently stopped producing a pinned feature
/// would leave a hole in every property test.
#[test]
fn gen_expr_reaches_every_feature() {
    let mut rng = Rng::new(DEFAULT_SEED);
    let all: Vec<String> = (0..2000).map(|i| gen_expr(&mut rng, 1 + i % 15)).collect();
    let joined = all.join("\n");
    for needle in [
        "~", "!", "&", "|", "^", "0", "1", "a", "b", "c", "d", "y = ", " & ",
    ] {
        assert!(joined.contains(needle), "never generated {needle:?}");
    }
    // A binary operator at depth 0 means the root went unparenthesised.
    let bare_root = |f: &String| {
        let mut depth = 0;
        f.chars().any(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0 && "&|^".contains(c)
        })
    };
    assert!(all.iter().any(bare_root), "parentheses never dropped");
    assert!(
        all.iter().all(|f| f.len() <= 256),
        "a formula exceeded the length limit"
    );
}

/// Sizes climb from 1 to 15, small first, and never leave that range.
#[test]
fn case_sizes_run_small_to_large() {
    assert_eq!(case_size(0, 500), 1);
    assert_eq!(case_size(33, 500), 1);
    assert_eq!(case_size(34, 500), 2);
    assert_eq!(case_size(499, 500), 15);
    assert_eq!(case_size(10_000, 500), 15);
    assert_eq!(case_size(0, 0), 1);
    assert_eq!(case_size(u64::MAX, u64::MAX), 15);
}

/// Seeds parse in both spellings, and garbage or overflow is refused
/// rather than wrapped.
#[test]
fn seeds_parse_decimal_and_hex() {
    assert_eq!(parse_seed("0x5EED"), Some(0x5EED));
    assert_eq!(parse_seed("0X5eed"), Some(0x5EED));
    assert_eq!(parse_seed("7"), Some(7));
    assert_eq!(parse_seed("18446744073709551615"), Some(u64::MAX));
    assert_eq!(parse_seed("18446744073709551616"), None);
    assert_eq!(parse_seed("0x"), None);
    assert_eq!(parse_seed(""), None);
    assert_eq!(parse_seed("-1"), None);
    assert_eq!(parse_seed("zz"), None);
}

/// Cases 17 and 18 get different seeds: `case_seed` doesn't ignore the
/// index.
#[test]
fn case_seeds_differ() {
    assert_ne!(case_seed(DEFAULT_SEED, 17), case_seed(DEFAULT_SEED, 18));
}

/// The first eight designs from the default seed, asked for sizes 1 to 8
/// (the two-output ones pick their own sizes). A seed names a run
/// forever: the README's numbers, every failure's rerun command and the
/// book's outputs all assume the same seed draws the same formulas on
/// every machine and every later version. So any change to the
/// generator, the seed mixing or the RNG under them has to show up here,
/// and be a decision, not an accident.
#[test]
fn default_seed_draws_these_designs() {
    let drawn: Vec<String> = (0..8u64)
        .map(|i| gen_design(&mut Rng::new(case_seed(DEFAULT_SEED, i)), 1 + i as u32))
        .collect();
    assert_eq!(
        drawn,
        [
            "c&b",
            "p = ~(c); q = (d ^ c)",
            "p = a & (a | a); q = (~(~(a)) ^ !(1 ^ a | c))",
            "y = ~(~(~((b^a))))",
            "p = (a^d)^a; q = ~(((c&b & 0)^b^c))",
            "a & (b & c) ^ ((c|a)&(c ^ a))",
            "c ^ (b & b)|b ^ 1 & (a ^ c | a)",
            "p = ~((b ^ b & d)); q = (a | c) ^ (b^c)&((d ^ d)&1)",
        ]
    );
}

/// Neighbouring bases draw unrelated seeds, not the same ones in a
/// different order: none of base 1's first 1000 case seeds is one of
/// base 0's.
#[test]
fn neighbouring_bases_share_no_cases() {
    let zero: std::collections::HashSet<u64> = (0..1000).map(|i| case_seed(0, i)).collect();
    assert!((0..1000).all(|i| !zero.contains(&case_seed(1, i))));
}

/// About a quarter of generated designs have two named outputs, and
/// every one of those parses with exactly two outputs.
#[test]
fn gen_design_mixes_in_two_output_designs() {
    let mut rng = Rng::new(DEFAULT_SEED);
    let designs: Vec<String> = (0..400).map(|i| gen_design(&mut rng, 1 + i % 15)).collect();
    let two: Vec<&String> = designs.iter().filter(|d| d.starts_with("p = ")).collect();
    assert!((60..=140).contains(&two.len()), "{} of 400", two.len());
    for d in two {
        let parsed = crate::parse::parse(d).unwrap();
        assert_eq!(parsed.outputs.len(), 2, "{d}");
    }
}
