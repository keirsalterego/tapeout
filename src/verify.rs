//! `tapeout verify`: the self-checks, shipped inside the binary.
//!
//! # Why the checks ship with the program
//!
//! Most of the people who will judge tapeout won't have Rust installed, so
//! `cargo test` is out of reach for them. But the claim tapeout makes is
//! about its checkers: that DRC and LVS really catch broken layouts, and that
//! the factory test really is minimal. A claim like that should be checkable
//! by anyone holding the binary, in a few seconds, without trusting a test
//! log. So the strongest checks from the test suite are built into the
//! program itself: `tapeout verify` draws random chips and checks each one
//! six independent ways.
//!
//! # What one design goes through
//!
//! Designs come from the same generator the property tests use, seeded
//! `splitmix64(seed ^ i)` for draw `i`, so a seed names exactly one run.
//! Sizes grow from 1 operator to 8 across the run, small first. A draw that
//! tapeout rightly rejects as bad input (a constant, a bare wire, too many
//! gates) is skipped and counted. Each accepted design must pass, in order:
//!
//! 1. **Synthesis matches the formula**: the gates compute the formula on
//!    every row of the formula's own inputs.
//! 2. **Routed, DRC clean**: the layout has no wiring-rule violation.
//! 3. **LVS structural and functional**: the netlist rebuilt from the metal
//!    is the synthesised one, pin for pin, and computes the formula.
//! 4. **ATPG sound and minimal**: the chosen rows catch every catchable stuck
//!    wire, and no set of one row fewer does (a plain search over subsets,
//!    independent of the cover table ATPG itself uses).
//! 5. **Fault injection agrees with ATPG**: forcing each stuck wire in the
//!    scalar simulator, row by row, gives exactly the detection sets the fast
//!    bit-parallel simulator computed.
//! 6. **Layout edits caught or harmless**: on 20 of the layouts, spread
//!    across the sizes, every corruption-sweep edit is caught by DRC or LVS,
//!    or proven harmless by the independent oracle.
//!
//! The first failure stops the run and names the case, its formula and the
//! check, so `tapeout verify N --seed S` reproduces it exactly. Two runs with
//! the same arguments print the same bytes, except for the time.

use std::time::Instant;

use crate::atpg::{Atpg, atpg, simulate_with_fault};
use crate::error::Error;
use crate::generate::{DEFAULT_SEED, gen_design};
use crate::parse::{Design, eval, parse};
use crate::rng::{Rng, splitmix64};
use crate::sweep::{SweepTally, sweep};
use crate::synth::{Netlist, project_row, simulate, synth};
use crate::{layout, signoff};

/// How many designs `tapeout verify` checks with no count given.
///
/// I measured release builds on my laptop: the 20-layout corruption sweep
/// costs about 1.5 s whatever the count, and each design adds about 0.2 ms,
/// so 1,000 designs finish in about 2 s, and 10,000 in 3.5 s on a quiet
/// machine (11 s while other builds ran). A judge should see the verdict
/// while still watching, on any laptop, so the default is 1,000; `verify
/// 10000` is there for anyone who wants more.
pub const DEFAULT_N: u64 = 1_000;

/// The largest count `verify` accepts. Far past anything useful in one
/// sitting, but bounded, so a typo like `verify 3000000000` is refused
/// instead of running for days.
pub const MAX_N: u64 = 100_000;

/// The seed `verify` uses when none is given, the same default as the
/// property tests.
pub const SEED: u64 = DEFAULT_SEED;

/// How many layouts get the corruption sweep. Each sweep tries about a
/// thousand edits, so this is where most of the run's time goes.
const SWEPT_LAYOUTS: u64 = 20;

/// The six checks, in the order each design goes through them, with the
/// names the report prints.
pub const CHECKS: [&str; 6] = [
    "synthesis matches the formula",
    "routed, DRC clean",
    "LVS structural and functional",
    "ATPG sound and minimal",
    "fault injection agrees with ATPG",
    "layout edits caught or harmless",
];

/// The outcome of one `verify` run: enough to print the report and to say
/// exactly which design failed, if one did.
#[derive(Debug, Clone, PartialEq)]
pub struct Verification {
    /// How many designs were asked for.
    pub count: u64,
    /// The seed the designs were drawn from.
    pub seed: u64,
    /// How many designs passed each of the first five checks.
    pub passed: [u64; 5],
    /// The corruption sweep's totals over the swept layouts.
    pub edits: SweepTally,
    /// How many layouts were swept.
    pub swept: u64,
    /// Draws rejected as bad input before any check ran.
    pub skipped: u64,
    /// The first failure: the draw number, its formula, and the check it
    /// failed (an index into [`CHECKS`]).
    pub failure: Option<(u64, String, usize)>,
    /// Wall-clock seconds the run took.
    pub seconds: f64,
}

/// Runs `count` random designs from `seed` through every check.
///
/// `count` must be in `1..=MAX_N`; the CLI checks that before calling. Draws
/// are bounded too: if the generator ever produced nothing but bad input,
/// the run would stop after `64 · count` draws and report the shortfall as a
/// failure of the first check, rather than loop forever.
#[must_use]
pub fn verify(count: u64, seed: u64) -> Verification {
    let start = Instant::now();
    let mut v = Verification {
        count,
        seed,
        passed: [0; 5],
        edits: SweepTally::default(),
        swept: 0,
        skipped: 0,
        failure: None,
        seconds: 0.0,
    };
    let mut accepted = 0;
    let mut draw = 0;
    while accepted < count && v.failure.is_none() {
        if draw >= count.saturating_mul(64) {
            v.failure = Some((draw, "the generator kept producing bad input".to_owned(), 0));
            break;
        }
        let size = 1 + u32::try_from(accepted * 8 / count).unwrap_or(7);
        let formula = gen_design(&mut Rng::new(splitmix64(seed ^ draw)), size);
        match check_design(&formula, &mut v, swept_here(accepted, count)) {
            Some(Ok(())) => accepted += 1,
            Some(Err(check)) => v.failure = Some((draw, formula, check)),
            None => v.skipped += 1,
        }
        draw += 1;
    }
    v.seconds = start.elapsed().as_secs_f64();
    v
}

/// Whether accepted design number `accepted` gets the corruption sweep:
/// designs `⌊i · count / 20⌋` for `i` in `0..20`, so the swept layouts are
/// spread across every size instead of being the first 20, which would all
/// be one-operator designs. With 20 or fewer designs, all are swept.
fn swept_here(accepted: u64, count: u64) -> bool {
    count <= SWEPT_LAYOUTS || (0..SWEPT_LAYOUTS).any(|i| i * count / SWEPT_LAYOUTS == accepted)
}

/// One design through every check, counting passes into `v`.
///
/// Returns `None` for bad input (skipped), `Some(Ok(()))` when every check
/// passed, and `Some(Err(check))` with the index of the first check that
/// failed.
fn check_design(src: &str, v: &mut Verification, sweep_it: bool) -> Option<Result<(), usize>> {
    let design = parse(src).ok()?;
    let netlist = synth(&design).ok()?;
    if !matches_formula(&design, &netlist) {
        return Some(Err(0));
    }
    v.passed[0] += 1;
    let l = layout(&netlist);
    let extracted = match signoff(&design, &netlist, &l) {
        Ok(x) => x,
        Err(Error::Lvs(_)) => {
            v.passed[1] += 1;
            return Some(Err(2));
        }
        Err(_) => return Some(Err(1)),
    };
    v.passed[1] += 1;
    v.passed[2] += 1;
    let a = atpg(&extracted);
    if !sound_and_minimal(&a, extracted.inputs.len()) {
        return Some(Err(3));
    }
    v.passed[3] += 1;
    if !injection_agrees(&extracted, &a) {
        return Some(Err(4));
    }
    v.passed[4] += 1;
    if sweep_it {
        let t = sweep(&design, &netlist, &l, v.swept);
        v.edits.add(&t);
        v.swept += 1;
        if t.missed > 0 {
            return Some(Err(5));
        }
    }
    Some(Ok(()))
}

/// Check 1: the gates compute the formula on every row of the formula's own
/// inputs (see [`project_row`] for why not the netlist's rows), every output.
fn matches_formula(d: &Design, n: &Netlist) -> bool {
    let names = d.inputs();
    (0..1u32 << names.len()).all(|row| {
        let bits = simulate(n, project_row(n, &names, row));
        d.outputs
            .iter()
            .enumerate()
            .all(|(k, (_, e))| (bits >> k & 1 == 1) == eval(e, &names, row))
    })
}

// ANCHOR: sound_and_minimal
/// Check 4: the factory test catches every catchable stuck wire, no wire
/// listed as redundant is caught by any row, and no set of one row fewer
/// catches them all.
///
/// The minimality search here is deliberately plain: every subset of the
/// rows, by brute force. ATPG finds its minimum with a cover table over all
/// subsets at once; checking it with a different, simpler method is the
/// point. With at most 4 inputs there are at most 2^16 subsets.
fn sound_and_minimal(a: &Atpg, inputs: usize) -> bool {
    let catchable: Vec<u32> = (0..a.faults.len())
        .filter(|i| !a.redundant.contains(i))
        .filter_map(|i| a.detect.get(i).copied())
        .collect();
    let catches_all = |mask: u32| catchable.iter().all(|&d| d & mask != 0);
    let chosen = a.tests.iter().fold(0u32, |m, &t| m | 1 << t);
    let redundant_clean = a.redundant.iter().all(|&i| a.detect.get(i) == Some(&0));
    let smaller = a.tests.len().saturating_sub(1);
    let rows = 1u32 << inputs;
    let none_smaller = (0u32..(1u32 << rows).max(1))
        .filter(|m| m.count_ones() as usize == smaller)
        .all(|m| !catches_all(m));
    redundant_clean && catches_all(chosen) && (a.tests.is_empty() || none_smaller)
}
// ANCHOR_END: sound_and_minimal

/// Check 5: for every fault and row, the scalar simulator with that one
/// fault forced differs from the good circuit exactly on the rows ATPG's
/// bit-parallel simulator said it would.
fn injection_agrees(n: &Netlist, a: &Atpg) -> bool {
    let rows = 1u32 << n.inputs.len();
    a.faults.iter().zip(&a.detect).all(|(f, &want)| {
        let got = (0..rows)
            .filter(|&r| simulate_with_fault(n, f, r) != simulate(n, r))
            .fold(0u32, |m, r| m | 1 << r);
        got == want
    })
}

/// The report `tapeout verify` prints (spec §5.7): a header, one line per
/// check, the skipped count, and the verdict line, always last. On a failure
/// the check lines give way to the `failed:` line. Every line ends in `\n`.
#[must_use]
pub fn report(v: &Verification) -> String {
    let seed = format!("{:#X}", v.seed);
    let mut out = format!("verify  {} random designs from seed {seed}\n", v.count);
    if let Some((draw, formula, check)) = &v.failure {
        let name = CHECKS.get(*check).copied().unwrap_or("unknown check");
        out.push_str(&format!("failed: case {draw} '{formula}': {name}\n"));
        out.push_str("verify: FAIL\n");
        return out;
    }
    for (name, passed) in CHECKS.iter().zip(v.passed) {
        out.push_str(&format!("  {name:<35}{passed}/{}\n", v.count));
    }
    let checked = v.edits.caught() + v.edits.harmless;
    out.push_str(&format!(
        "  {:<35}{checked}/{} on {} layouts\n",
        CHECKS[5], v.edits.total, v.swept
    ));
    out.push_str(&format!("  {:<35}{}\n", "skipped as bad input", v.skipped));
    out.push_str(&format!(
        "verify: PASS  {} designs · {} edits checked · seed {seed} · {:.1} s\n",
        v.count, v.edits.total, v.seconds
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small run passes every check, and its report has the spec's
    /// shape: header, six check lines, the skipped line, then the verdict.
    #[test]
    fn small_run_passes_with_the_spec_layout() {
        let v = verify(12, 1);
        assert_eq!(v.failure, None);
        assert_eq!(v.passed, [12; 5]);
        assert_eq!(v.swept, 12);
        assert_eq!(v.edits.missed, 0);
        let text = report(&v);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 9, "{text}");
        assert_eq!(lines[0], "verify  12 random designs from seed 0x1");
        assert_eq!(lines[1], "  synthesis matches the formula      12/12");
        assert!(lines[6].starts_with("  layout edits caught or harmless    "));
        assert!(lines[6].ends_with(" on 12 layouts"));
        assert!(lines[8].starts_with("verify: PASS  12 designs · "));
    }

    /// The sweep goes to 20 layouts spread over the whole run, never the
    /// first 20 (which would all be one-operator designs).
    #[test]
    fn swept_layouts_are_spread_across_sizes() {
        let picked: Vec<u64> = (0..300).filter(|&a| swept_here(a, 300)).collect();
        assert_eq!(picked.len(), 20);
        assert_eq!(picked[..3], [0, 15, 30]);
        assert_eq!(picked[19], 285);
        assert!((0..5).all(|a| swept_here(a, 5)));
    }

    /// Each check really rejects what it should. A netlist that dropped a
    /// live input fails check 1; an ATPG result with one test too many
    /// fails check 4; detection sets with one bit wrong fail check 5.
    #[test]
    fn each_check_can_fail() {
        let d = parse("~a & (b ^ c)").unwrap();
        let mut dropped = synth(&parse("b ^ c").unwrap()).unwrap();
        dropped.outputs[0].0 = "out".to_owned();
        assert!(!matches_formula(&d, &dropped));
        let n = synth(&parse("(a&b)|~c").unwrap()).unwrap();
        let mut a = atpg(&n);
        assert!(sound_and_minimal(&a, 3) && injection_agrees(&n, &a));
        let mut padded = a.clone();
        padded.tests.push(1);
        assert!(!sound_and_minimal(&padded, 3));
        a.detect[0] ^= 1;
        assert!(!injection_agrees(&n, &a));
    }

    /// A failure report names the case, the formula and the check, and ends
    /// with `verify: FAIL`, so `verify N --seed S` reproduces it.
    #[test]
    fn failure_report_names_the_case() {
        let mut v = verify(3, 7);
        v.failure = Some((17, "a&b|c".to_owned(), 2));
        assert_eq!(
            report(&v),
            "verify  3 random designs from seed 0x7\nfailed: case 17 'a&b|c': LVS structural and functional\nverify: FAIL\n"
        );
    }
}
