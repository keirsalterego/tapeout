//! `tapeout verify`: the self-checks, shipped inside the binary.
//!
//! # Why the checks ship with the program
//!
//! Most of the people who will judge tapeout won't have Rust installed, so
//! `cargo test` is out of reach for them. But the claim tapeout makes is
//! about its checkers: that DRC (the wiring-rule check) and LVS (the check
//! of the drawn wires against the formula) really catch broken layouts, and
//! that the factory test really is minimal. A claim like that should be
//! checkable by anyone holding the binary, in a few seconds, without
//! trusting a test log. So the strongest checks from the test suite are
//! built into the program itself: `tapeout verify` draws random chips, puts
//! each one through five checks, and puts 20 of them through a sixth, the
//! corruption sweep. The five are not all independent of one another: the
//! first is the same truth-table walk as LVS's functional half, run on the
//! netlist before it is drawn instead of after.
//!
//! # What one design goes through
//!
//! Designs come from the same generator the property tests use, seeded
//! [`case_seed`]`(seed, i)` for draw `i`, so a seed names exactly one run, and
//! neighbouring seeds name unrelated runs. Sizes grow from 1 operator to 8
//! across the run, small first; one draw in four is a two-output design
//! with 1 to 4 operators per output wherever it falls. A draw that tapeout
//! rightly rejects as bad input (a constant, a bare wire, too many gates)
//! is skipped and counted.
//!
//! Each accepted design must pass, in order, checks numbered from 0 as the
//! code and the comments below count them, by their index in [`CHECKS`]:
//!
//! 0. **Synthesis matches the formula**: the gates compute the formula on
//!    every row of the formula's own inputs.
//! 1. **Routed, DRC clean**: the layout has no wiring-rule violation.
//! 2. **LVS structural and functional**: the netlist rebuilt from the metal
//!    is the synthesised one, pin for pin, and computes the formula. Then
//!    the same chip signed off against the formula's complement, every
//!    output inverted, must be refused. Its drawing still matches its
//!    netlist pin for pin, so only the functional half can refuse it;
//!    without this, a build with no functional half passed `verify`.
//! 3. **ATPG sound and minimal**: the chosen rows catch every catchable stuck
//!    wire, and no set of one row fewer does (a plain search over subsets,
//!    independent of the cover table ATPG itself uses).
//! 4. **Fault injection agrees with ATPG**: forcing each stuck wire in the
//!    scalar simulator, row by row, gives exactly the detection sets the fast
//!    bit-parallel simulator computed.
//! 5. **Layout edits caught or harmless**: on 20 of the layouts, spread
//!    across the sizes, every corruption-sweep edit is caught by DRC itself
//!    or proven harmless by the independent oracle; an edit only LVS caught
//!    still fails, because DRC should have. The same 20 also get the
//!    relabel sweep: every pair of sink pins swaps nets before routing, and
//!    each swap must be caught, most of them by LVS. Without it no wrong
//!    layout would reach LVS here, since a metal edit that passes DRC can't
//!    change what LVS sees, and an LVS that passed everything would go
//!    unnoticed.
//!
//! The first failure stops the run and names the case, its formula and the
//! check, so `tapeout verify N --seed S` reproduces it exactly. Two runs with
//! the same arguments print the same bytes, except for the time.

use std::time::Instant;

use crate::atpg::{Atpg, Fault, FaultSite, atpg, simulate_with_fault};
use crate::error::Error;
use crate::generate::{DEFAULT_SEED, case_seed, case_size, fair_rejection, gen_design};
use crate::parse::{Design, Expr, eval, parse};
use crate::rng::Rng;
use crate::sweep::{SweepTally, relabel_sweep, sweep};
use crate::synth::{NetId, Netlist, simulate, synth};
use crate::{layout, signoff};

/// How many designs `tapeout verify` checks with no count given.
///
/// I measured release builds: the 20-layout corruption sweep is a fixed
/// cost of about 0.2 s whatever the count, and each design adds about
/// 0.08 ms. The README's Evidence gives the measured total for
/// 10,000, at the commit it names. A judge should see the verdict while still
/// watching, on a slower laptop too, and 10,000 is the largest round number
/// that stays within a couple of seconds on the slowest machine I tried.
pub const DEFAULT_N: u64 = 10_000;

/// The largest count `verify` accepts. Far past anything useful in one
/// sitting, but bounded, so a typo like `verify 3000000000` is refused
/// instead of running for days.
pub const MAX_N: u64 = 100_000;

/// The seed `verify` uses when none is given, the same default as the
/// property tests.
pub const SEED: u64 = DEFAULT_SEED;

/// How many layouts get the corruption sweep. Each sweep tries about a
/// thousand edits, so the sweep is a fixed part of every run, whatever the
/// count.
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
    /// Draws rejected as bad input before any check ran, by reason: a
    /// constant output, an output that's just an input, and too large to
    /// build. The report prints the total and the three parts.
    pub skipped: [u64; 3],
    /// The first failure, if there was one.
    pub failure: Option<Failure>,
    /// Wall-clock seconds the run took.
    pub seconds: f64,
}

/// Why a `verify` run stopped short of a PASS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Draw `draw`, the formula `formula`, failed check `check` (an index
    /// into [`CHECKS`]).
    Check {
        /// The draw number, which with the seed rebuilds the formula.
        draw: u64,
        /// The formula that failed.
        formula: String,
        /// The check it failed.
        check: usize,
    },
    /// Only `accepted` designs got past the bad-input filter in `draws`
    /// draws. No check failed: the generator, or the parser or synthesis it
    /// feeds, is producing far too much bad input, and there is no formula
    /// to name. It has its own kind so the report can't dress it up as one.
    Starved {
        /// Designs accepted before the draws ran out.
        accepted: u64,
        /// Draws made: 64 per design asked for.
        draws: u64,
    },
}

/// Runs `count` random designs from `seed` through every check.
///
/// `count` must be in `1..=MAX_N`; the CLI checks that before calling. Draws
/// are bounded too: if the generator ever produced nothing but bad input,
/// the run would stop after `64 · count` draws and report the shortfall as
/// `Failure::Starved`, rather than loop forever.
#[must_use]
pub fn verify(count: u64, seed: u64) -> Verification {
    verify_with(count, seed, 0, |_| {})
}

/// [`verify`], calling `progress(done)` each time the number of accepted
/// designs reaches a multiple of `every`; with `every` 0, never.
///
/// The library prints nothing itself (clippy denies `print_stderr` here), so
/// whoever wants a progress line passes a closure that draws it: the CLI
/// does, and only when stderr is a terminal. Skipped draws don't count,
/// because `done` is meant to sit next to `count` in a line like `4000 of
/// 10000`.
pub fn verify_with(count: u64, seed: u64, every: u64, progress: impl FnMut(u64)) -> Verification {
    let formula_for = |draw, size| gen_design(&mut Rng::new(case_seed(seed, draw)), size);
    verify_from(count, seed, every, progress, formula_for)
}

/// The loop behind [`verify_with`], with the generator passed in:
/// `formula_for(draw, size)` is the formula for draw number `draw`. Its own
/// function so a test can feed it formulas the real generator never makes,
/// and watch the two ways a run ends early: a design that fails a check,
/// and a run that draws nothing but bad input.
fn verify_from(
    count: u64,
    seed: u64,
    every: u64,
    mut progress: impl FnMut(u64),
    formula_for: impl Fn(u64, u32) -> String,
) -> Verification {
    let start = Instant::now();
    let mut v = Verification {
        count,
        seed,
        passed: [0; 5],
        edits: SweepTally::default(),
        swept: 0,
        skipped: [0; 3],
        failure: None,
        seconds: 0.0,
    };
    let mut accepted = 0;
    let mut draw = 0;
    while accepted < count && v.failure.is_none() {
        if draw >= count.saturating_mul(64) {
            v.failure = Some(Failure::Starved {
                accepted,
                draws: draw,
            });
            break;
        }
        let formula = formula_for(draw, case_size(accepted, count));
        match check_design(&formula, &mut v, swept_here(accepted, count)) {
            Some(Ok(())) => {
                accepted += 1;
                if accepted.checked_rem(every) == Some(0) {
                    progress(accepted);
                }
            }
            Some(Err(check)) => {
                v.failure = Some(Failure::Check {
                    draw,
                    formula,
                    check,
                });
            }
            None => {}
        }
        draw += 1;
    }
    v.seconds = start.elapsed().as_secs_f64();
    v
}

/// Whether accepted design number `accepted` gets the corruption sweep:
/// designs `⌊i · count / 20⌋` for `i` in `0..20`, so the swept layouts are
/// spread across every size instead of being the first 20, which would all
/// be drawn at size 1 (mostly one-operator designs). With 20 or fewer
/// designs, all are swept: the step `count / 20` is then at most 1, so the
/// twenty values cover every design number.
fn swept_here(accepted: u64, count: u64) -> bool {
    (0..SWEPT_LAYOUTS).any(|i| i * count / SWEPT_LAYOUTS == accepted)
}

/// One design through every check, counting passes into `v`.
///
/// Returns `None` for a design the generator can fairly get refused for
/// ([`fair_rejection`]: nothing to build, or too much) when the refusal is
/// true ([`refusal_holds`]), `Some(Ok(()))` when every check passed, and
/// `Some(Err(check))` with the index of the first check that failed. Any
/// other refusal of a generated formula, or a refusal that isn't true,
/// fails check 0, since the front end turned away a formula it should have
/// built.
fn check_design(src: &str, v: &mut Verification, sweep_it: bool) -> Option<Result<(), usize>> {
    let outcome = run_checks(src, v, sweep_it)?;
    // Check k failing means checks 0 to k − 1 passed, and a design that
    // passed them all passed each counted one. I count here, once, instead
    // of bumping each counter as its check passes: that version needed a
    // second bump on the LVS-failure path (DRC had passed) which no design
    // ever takes, so no test could tell a wrong count there.
    let passed = outcome.err().unwrap_or(v.passed.len());
    v.passed.iter_mut().take(passed).for_each(|p| *p += 1);
    Some(outcome)
}

/// The checks of [`check_design`] in order, stopping at the first that
/// fails, with the same return value. It fills in the skipped count and
/// the sweep's tally; the passes are counted by the caller.
fn run_checks(src: &str, v: &mut Verification, sweep_it: bool) -> Option<Result<(), usize>> {
    let Ok(design) = parse(src) else {
        return Some(Err(0));
    };
    let netlist = match synth(&design) {
        Ok(netlist) => netlist,
        Err(e) => {
            // Not `?`: an unfair or untrue refusal fails check 0, while
            // `None` would quietly count it as skipped.
            let Some(reason) = skip_reason(&design, &e) else {
                return Some(Err(0));
            };
            v.skipped[reason] += 1;
            return None;
        }
    };
    if !matches_formula(&design, &netlist) {
        return Some(Err(0));
    }
    let l = layout(&netlist);
    let extracted = match signoff(&design, &netlist, &l) {
        Ok(x) => x,
        // Signoff runs DRC before LVS, so an LVS failure means DRC passed.
        Err(Error::Lvs(_)) => return Some(Err(2)),
        Err(_) => return Some(Err(1)),
    };
    // Check 2 again, on LVS's functional half alone. I sign off this very
    // chip against the formula's complement, every output inverted: the
    // drawing still matches the netlist pin for pin, so only the rows can
    // say the chip computes something else. It needs nothing built, so it
    // runs on every design; synthesising the complement instead skipped one
    // design in thirteen, whose complement is a bare wire or a ninth gate.
    let mut wrong = design.clone();
    for (_, e) in &mut wrong.outputs {
        *e = Expr::Not(Box::new(e.clone()));
    }
    if signoff(&wrong, &netlist, &l).is_ok() {
        return Some(Err(2));
    }
    if let Err(check) = atpg_checks(&extracted, &atpg(&extracted)) {
        return Some(Err(check));
    }
    if sweep_it {
        // I keep the two tallies apart until the check: an LVS catch means
        // something different in each (see `sweep_clean`).
        let metal = sweep(&design, &netlist, &l, v.swept);
        let swaps = relabel_sweep(&design, &netlist);
        v.edits.add(&metal);
        v.edits.add(&swaps);
        v.swept += 1;
        if let Err(check) = sweep_clean(&metal, &swaps) {
            return Some(Err(check));
        }
    }
    Some(Ok(()))
}

/// Which skipped count a refused design goes under: 0 for nothing to build,
/// 1 for just a wire, 2 for too large. `None` unless the refusal is one the
/// generator can fairly get ([`fair_rejection`]) and true on the formula's
/// truth table ([`refusal_holds`]); [`run_checks`] fails check 0 on
/// anything else. Its own function so a test can hand it a refusal that
/// isn't true, which real synthesis never makes.
fn skip_reason(d: &Design, e: &Error) -> Option<usize> {
    let reason = match e {
        Error::Constant { .. } => 0,
        Error::JustWire { .. } => 1,
        _ => 2,
    };
    (fair_rejection(e) && refusal_holds(d, e)).then_some(reason)
}

/// Check 0: the gates compute the formula on every row of the formula's own
/// inputs (see [`crate::synth::project_row`] for why not the netlist's
/// rows), every output. It's LVS's functional walk, run on synthesis's
/// netlist instead of the one rebuilt from the metal: the same question,
/// asked one stage earlier. It also checks that every gate comes after the
/// gates that drive it, the order `simulate`, ATPG and placement rely on:
/// LVS's walk sorts the gates first, so it no longer enforces that order as
/// a side effect, and a synthesis that broke it would otherwise pass here.
fn matches_formula(d: &Design, n: &Netlist) -> bool {
    crate::lvs::functional(d, n).is_ok() && crate::lvs::in_order(n).as_ref() == Ok(n)
}

/// Whether synthesis's refusal tells the truth, checked on the formula's
/// own truth table with `eval`, not with synthesis's folding: an output it
/// called constant must be that constant on every row, and one it called a
/// wire must equal that input on every row. Without this, a synthesis bug
/// that wrongly folded designs away would only raise the skipped count
/// under a PASS. "Too large" can't be checked without building the design,
/// so it's taken on trust; the draw budget still catches a flood of them.
fn refusal_holds(d: &Design, e: &Error) -> bool {
    let names = d.inputs();
    let rows = 0..1u32 << names.len();
    // `output` names the output, and is `None` for a single output left
    // with the default name.
    let formula = |output: &Option<String>| match output {
        Some(name) => d.outputs.iter().find(|(n, _)| n == name).map(|(_, f)| f),
        None => d.outputs.first().map(|(_, f)| f),
    };
    match e {
        Error::Constant { output, value, .. } => {
            formula(output).is_some_and(|f| rows.clone().all(|r| eval(f, &names, r) == *value))
        }
        Error::JustWire { output, input, .. } => {
            let bit = names.iter().position(|n| n == input);
            formula(output).zip(bit).is_some_and(|(f, i)| {
                rows.clone()
                    .all(|r| eval(f, &names, r) == (r >> i & 1 == 1))
            })
        }
        _ => true,
    }
}

// ANCHOR: sound_and_minimal
/// Check 3: the factory test catches every catchable stuck wire, no wire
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
    // ATPG's rows are distinct, so the sum sets one bit per test. A test
    // listed twice fails check 3 whatever this mask says: the set without
    // the copy is one smaller and still catches everything.
    let chosen: u32 = a.tests.iter().map(|&t| 1 << t).sum();
    let redundant_clean = a.redundant.iter().all(|&i| a.detect.get(i) == Some(&0));
    let smaller = a.tests.len().saturating_sub(1);
    let rows = 1u32 << inputs;
    let none_smaller = (0u32..1u32 << rows)
        .filter(|m| m.count_ones() as usize == smaller)
        .all(|m| !catches_all(m));
    redundant_clean && catches_all(chosen) && (a.tests.is_empty() || none_smaller)
}
// ANCHOR_END: sound_and_minimal

/// Checks 3 and 4 on one design's factory test, in order, with the number of
/// the first that fails, so a test can see each failure reported as itself.
fn atpg_checks(n: &Netlist, a: &Atpg) -> Result<(), usize> {
    sound_and_minimal(a, n.inputs.len())
        .then_some(())
        .ok_or(3_usize)?;
    injection_agrees(n, a).then_some(()).ok_or(4)
}

/// Check 4: ATPG lists exactly the faults [`expected_faults`] builds, with
/// one detection set each, and for every fault and row the scalar simulator
/// with that one fault forced differs from the good circuit exactly on the
/// rows ATPG's bit-parallel simulator said it would.
///
/// The list is compared by its contents, not only its length: a list with
/// one fault twice in place of another would have the right length, and
/// check 3 would then judge the tests against the wrong faults. Equal
/// lengths and every expected fault present mean no duplicates either. The
/// length checks also matter because `zip` stops at the shorter list.
fn injection_agrees(n: &Netlist, a: &Atpg) -> bool {
    let rows = 1u32 << n.inputs.len();
    let want = expected_faults(n);
    a.faults.len() == want.len()
        && want.iter().all(|f| a.faults.contains(f))
        && a.detect.len() == a.faults.len()
        && a.faults.iter().zip(&a.detect).all(|(f, &want)| {
            let got = (0..rows)
                .filter(|&r| simulate_with_fault(n, f, r) != simulate(n, r))
                .map(|r| 1 << r)
                .sum::<u32>();
            got == want
        })
}

/// The faults ATPG has to list, built here by a different method from its
/// own: every net's stem, and every gate input pin whose net goes to two or
/// more places (gate pins or die outputs), each stuck at 0 and at 1. I
/// search for each pin's other sinks instead of counting them in one pass,
/// as ATPG does; at 15 gates the quadratic search costs nothing.
fn expected_faults(n: &Netlist) -> Vec<Fault> {
    let pins = || n.gates.iter().flat_map(|g| &g.inputs);
    let outputs = || n.outputs.iter().map(|(_, net)| net);
    let fans_out = |net: &NetId| pins().chain(outputs()).filter(|m| *m == net).count() >= 2;
    let stems = (0..n.net_count).map(|i| FaultSite::Stem(NetId(i)));
    let branches = n.gates.iter().enumerate().flat_map(|(gate, g)| {
        let at = g.inputs.iter().enumerate().filter(|(_, net)| fans_out(net));
        at.map(move |(pin, _)| FaultSite::Branch { gate, pin })
    });
    let both = |site| [false, true].map(|stuck_at| Fault { site, stuck_at });
    stems.chain(branches).flat_map(both).collect()
}

/// The report `tapeout verify` prints: a header, one line per
/// check, the skipped count, and the verdict line, always last. On a failure
/// the check lines give way to the `failed:` line. Every line ends in `\n`.
#[must_use]
pub fn report(v: &Verification) -> String {
    let seed = format!("{:#X}", v.seed);
    // `verify 1` is legal, and "1 random designs" reads as a typo.
    let designs = if v.count == 1 { "design" } else { "designs" };
    let mut out = format!("verify  {} random {designs} from seed {seed}\n", v.count);
    if let Some(failure) = &v.failure {
        out.push_str(&match failure {
            Failure::Check {
                draw,
                formula,
                check,
            } => {
                let name = CHECKS.get(*check).copied().unwrap_or("unknown check");
                format!("failed: case {draw} '{formula}': {name}\n")
            }
            Failure::Starved { accepted, draws } => format!(
                "failed: only {accepted} of {} designs were accepted in {draws} draws\n",
                v.count
            ),
        });
        out.push_str("verify: FAIL\n");
        return out;
    }
    for (name, passed) in CHECKS.iter().zip(v.passed) {
        out.push_str(&format!("  {name:<35}{passed}/{}\n", v.count));
    }
    let checked = v.edits.caught() + v.edits.harmless;
    out.push_str(&format!(
        "  {:<35}{checked}/{} on {} layout{}\n",
        CHECKS[5],
        v.edits.total,
        v.swept,
        if v.swept == 1 { "" } else { "s" }
    ));
    let [constant, wire, large] = v.skipped;
    out.push_str(&format!(
        "  {:<35}{}\n    ({constant} constant, {wire} just a wire, {large} too large)\n",
        "skipped as bad input",
        constant + wire + large
    ));
    out.push_str(&format!(
        "verify: PASS  {} {designs} · {} edits · seed {seed} · {:.1} s\n",
        v.count, v.edits.total, v.seconds
    ));
    out
}

/// Check 5: no edit got past every check while changing which pins are
/// connected, and DRC caught every metal edit that mattered on its own, or
/// `Err(5)`.
///
/// `metal` is the corruption sweep's tally and `swaps` the relabel sweep's.
/// The second rule is why they arrive apart. A metal edit that passes DRC
/// can't change what LVS sees (`drc_clean_edits_never_fail_lvs`), so with a
/// working DRC the metal sweep's LVS-only bucket is empty by construction.
/// An edit in it means DRC let wrong wiring through and LVS covered for it,
/// which still counts as a hole in DRC. Without this rule a DRC that saw
/// nothing passed on any seed where LVS happened to catch every edit. A
/// label swap is different: catching it is LVS's job, so the relabel
/// sweep's LVS catches are fine.
///
/// It's its own function, like the other checks, so a test can hand it
/// tallies the real, sound sweeps never produce and see the failure come
/// back under its own number.
fn sweep_clean(metal: &SweepTally, swaps: &SweepTally) -> Result<(), usize> {
    let sound = metal.missed == 0 && swaps.missed == 0 && metal.lvs_only == 0;
    sound.then_some(()).ok_or(5)
}

#[cfg(test)]
mod tests;
