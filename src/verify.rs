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
//!    across the sizes, every corruption-sweep edit is caught by DRC or LVS,
//!    or proven harmless by the independent oracle. The same 20 also get the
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
        let mut t = sweep(&design, &netlist, &l, v.swept);
        t.add(&relabel_sweep(&design, &netlist));
        v.edits.add(&t);
        v.swept += 1;
        if let Err(check) = sweep_clean(&t) {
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
/// as ATPG does; at 8 gates the quadratic search costs nothing.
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
/// connected, or `Err(5)`. Its own function, like the other checks, so a
/// test can hand it a tally with a miss (the real sweep, being sound, never
/// produces one) and see the failure come back under its own number.
fn sweep_clean(t: &SweepTally) -> Result<(), usize> {
    (t.missed == 0).then_some(()).ok_or(5)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refusal is only skipped when it's true on the formula's own truth
    /// table: synthesis's real refusals hold, and the same errors told
    /// about designs they don't fit are caught, so a synthesis bug that
    /// folded real logic away would fail check 0 instead of hiding in the
    /// skipped count.
    #[test]
    fn refusal_holds_only_when_true() {
        let constant = |value| Error::Constant {
            output: None,
            value,
            simplified: true,
        };
        let wire = |output: Option<&str>, input: &str| Error::JustWire {
            output: output.map(str::to_owned),
            input: input.to_owned(),
            simplified: true,
            quoted: true,
        };
        let holds = |src: &str, e: &Error| refusal_holds(&parse(src).unwrap(), e);
        // The real refusals, straight from synthesis.
        for src in [
            "a & 0",
            "a | 1",
            "~~a",
            "a & 1",
            "p = a ^ b; q = b & 1",
            "p = a ^ b; q = a & 0",
        ] {
            let e = synth(&parse(src).unwrap()).unwrap_err();
            assert!(holds(src, &e), "{src}: {e:?}");
        }
        // The same kinds of error, told about designs they don't fit.
        assert!(!holds("a & b", &constant(false)));
        assert!(!holds("a & 0", &constant(true)));
        assert!(!holds("a & b", &wire(None, "a")));
        assert!(!holds("a & 1", &wire(None, "z")));
        assert!(!holds("p = a ^ b; q = b", &wire(Some("p"), "b")));
        assert!(!holds("p = a ^ b; q = b", &wire(Some("r"), "b")));
    }

    /// The loop's two early endings, fed formulas the real generator never
    /// makes. A design that fails a check stops the run on that draw, names
    /// the formula and the check, and keeps the passes counted before it: here
    /// draw 0 passes everything and draw 1 doesn't parse, which fails check 0.
    /// A generator that only ever draws a bare wire, a refusal the generator
    /// can fairly get, is skipped every time until the draws run out.
    #[test]
    fn a_failing_design_and_a_starved_run_end_the_loop() {
        let bad_second = |draw, _| if draw == 0 { "a & b" } else { "a &" }.to_owned();
        let v = verify_from(3, 1, 0, |_| {}, bad_second);
        let formula = "a &".to_owned();
        assert_eq!(
            v.failure,
            Some(Failure::Check {
                draw: 1,
                formula,
                check: 0
            })
        );
        assert_eq!(v.passed, [1; 5]);
        let v = verify_from(2, 1, 0, |_| {}, |_, _| "a".to_owned());
        assert_eq!(
            v.failure,
            Some(Failure::Starved {
                accepted: 0,
                draws: 128
            })
        );
        assert_eq!((v.passed, v.skipped), ([0; 5], [0, 128, 0]));
    }

    /// A small run passes every check, and its report has its fixed
    /// shape: header, six check lines, the skipped line, then the verdict.
    #[test]
    fn small_run_passes_with_the_fixed_layout() {
        let v = verify(12, 1);
        assert_eq!(v.failure, None);
        assert_eq!(v.passed, [12; 5]);
        assert_eq!(v.swept, 12);
        assert_eq!(v.edits.missed, 0);
        let text = report(&v);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 10, "{text}");
        assert_eq!(lines[0], "verify  12 random designs from seed 0x1");
        assert_eq!(lines[1], "  synthesis matches the formula      12/12");
        // Every swept edit is caught or harmless, so the edits line reads
        // total/total. Some are harmless, so the sum that makes the first
        // number is checked too, not just the caught part.
        let t = v.edits.total;
        assert!(v.edits.harmless > 0, "{:?}", v.edits);
        // The swept layouts also go through the relabel sweep, the only edits
        // that reach LVS: a metal edit that passes DRC can't change what LVS
        // sees. Without them an LVS that passed everything would still leave
        // this run green, so some catches must be LVS's.
        assert!(v.edits.lvs_only > 0, "{:?}", v.edits);
        assert_eq!(
            lines[6],
            format!("  layout edits caught or harmless    {t}/{t} on 12 layouts")
        );
        assert_eq!(lines[7], "  skipped as bad input               1");
        assert_eq!(lines[8], "    (1 constant, 0 just a wire, 0 too large)");
        assert!(lines[9].starts_with("verify: PASS  12 designs · "));
    }

    /// The report fits 80 columns at the largest count `verify` takes. The
    /// skipped breakdown used to share a line with the total, which ran to
    /// 92 columns at 100,000 designs; these are that run's numbers, padded.
    #[test]
    fn the_report_fits_80_columns_at_the_largest_count() {
        // The widest seed too: 18 characters as `0xFFFFFFFFFFFFFFFF`.
        let mut v = verify(1, u64::MAX);
        v.count = MAX_N;
        v.passed = [MAX_N; 5];
        v.skipped = [99_999, 99_999, 99_999];
        v.edits.total = 999_999;
        v.seconds = 99.9;
        for line in report(&v).lines() {
            assert!(
                line.chars().count() <= 80,
                "{} columns: {line}",
                line.chars().count()
            );
        }
    }

    /// A run of one says "design" and "layout", not "1 designs".
    #[test]
    fn one_design_reads_as_singular() {
        let text = report(&verify(1, 1));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "verify  1 random design from seed 0x1", "{text}");
        assert!(lines[6].ends_with(" on 1 layout"), "{text}");
        assert!(lines[9].starts_with("verify: PASS  1 design · "), "{text}");
    }

    /// The skip decision alone. Real synthesis only ever refuses fairly and
    /// truthfully, so `verify` runs never reach the other cases, and
    /// mutation testing showed the condition unpinned. A fair, true refusal
    /// is skipped under its reason; a fair one that's false isn't, and nor
    /// is an unfair one, which `refusal_holds` passes because it has
    /// nothing to check.
    #[test]
    fn skip_reason_needs_a_fair_and_true_refusal() {
        let skip = |src: &str| {
            let d = parse(src).unwrap();
            skip_reason(&d, &synth(&d).unwrap_err())
        };
        assert_eq!(skip("a & 0"), Some(0));
        assert_eq!(skip("a & 1"), Some(1));
        assert_eq!(skip("a&b | c&d | a&c | b&d | a&d | b&c"), Some(2));
        let d = parse("a & b").unwrap();
        let false_constant = Error::Constant {
            output: None,
            value: false,
            simplified: true,
        };
        assert_eq!(skip_reason(&d, &false_constant), None);
        let unfair = Error::Lvs("structural: ...".to_owned());
        assert!(refusal_holds(&d, &unfair));
        assert_eq!(skip_reason(&d, &unfair), None);
    }

    /// Only nothing-to-build and too-much-to-build count as skipped, each
    /// under its own reason. Any other refusal (here a parse error, a name
    /// clash and a fifth input) fails check 0: the generator never writes
    /// such a formula, so getting one refused means the front end is wrong,
    /// and a parser regression can't hide in the skipped count.
    #[test]
    fn only_fair_rejections_are_skipped() {
        let mut v = verify(1, 1);
        let before = v.skipped;
        for fair in ["a & 0", "a"] {
            assert_eq!(check_design(fair, &mut v, false), None, "{fair}");
        }
        assert_eq!(v.skipped, [before[0] + 1, before[1] + 1, before[2]]);
        for unfair in ["a &", "b = b & c", "e & a & b & c & d"] {
            assert_eq!(
                check_design(unfair, &mut v, false),
                Some(Err(0)),
                "{unfair}"
            );
        }
    }

    /// The sweep goes to 20 layouts spread over the whole run, never the
    /// first 20 (which would all be drawn at size 1).
    #[test]
    fn swept_layouts_are_spread_across_sizes() {
        let picked: Vec<u64> = (0..300).filter(|&a| swept_here(a, 300)).collect();
        assert_eq!(picked.len(), 20);
        assert_eq!(picked[..3], [0, 15, 30]);
        assert_eq!(picked[19], 285);
        assert!((0..5).all(|a| swept_here(a, 5)));
    }

    /// Each check really rejects what it should. A formula that doesn't
    /// parse, or a netlist that dropped a live input, fails check 0; an ATPG
    /// result with one test too many, one too few, or a catchable fault
    /// listed as redundant fails check 3; detection sets with one bit wrong,
    /// or a fault listed twice in place of another, fail check 4; a sweep
    /// with one missed edit fails check 5. Checks 3 to 5 report their own
    /// numbers, which `run_checks` passes on. Checks 1 and 2 are DRC and LVS
    /// themselves, whose failures their own modules' negative tests and the
    /// sweeps produce; making them fail here would need a seam in
    /// `run_checks` that only a test would use. The same goes for check 2's
    /// second attack, the chip signed off against its complement: it fails
    /// only when LVS's functional half is broken, which is exactly the
    /// `blind-rows` build `verify_catches_a_blind_lvs_rows_half` runs in CI.
    #[test]
    fn each_check_can_fail() {
        let d = parse("~a & (b ^ c)").unwrap();
        let mut dropped = synth(&parse("b ^ c").unwrap()).unwrap();
        dropped.outputs[0].0 = "out".to_owned();
        assert!(!matches_formula(&d, &dropped));
        let hero = parse("(a&b)|~c").unwrap();
        let n = synth(&hero).unwrap();
        // The right gates in the wrong order: the NAND that reads `n3` now
        // comes before the NAND that drives it (code panel H35, C35-1).
        let mut misordered = n.clone();
        misordered.gates.swap(0, 1);
        assert!(matches_formula(&hero, &n) && !matches_formula(&hero, &misordered));
        let mut a = atpg(&n);
        assert!(sound_and_minimal(&a, 3) && injection_agrees(&n, &a));
        let mut padded = a.clone();
        padded.tests.push(1);
        assert!(!sound_and_minimal(&padded, 3));
        let mut weak = a.clone();
        weak.tests.pop();
        assert!(
            !sound_and_minimal(&weak, 3),
            "a test set that misses a fault"
        );
        // Each failure comes back under its own check's number.
        assert_eq!(atpg_checks(&n, &a), Ok(()));
        assert_eq!(atpg_checks(&n, &weak), Err(3));
        let mut lying = a.clone();
        lying.redundant.push(0);
        assert!(
            !sound_and_minimal(&lying, 3),
            "a catchable fault called redundant"
        );
        let mut v = verify(0, SEED);
        assert_eq!(run_checks("a &", &mut v, false), Some(Err(0)));
        // A fault without its detection set, or a fault list that left one
        // out, fails check 4 too, instead of passing by not being looked at.
        let mut short = a.clone();
        short.detect.pop();
        assert!(!injection_agrees(&n, &short));
        let mut missing = a.clone();
        missing.faults.pop();
        missing.detect.pop();
        assert!(!injection_agrees(&n, &missing));
        // A fault list with one fault twice, in place of another, and its
        // detection set copied too, has the right length and agrees with
        // injection row for row; only comparing the contents catches it.
        let mut doubled = a.clone();
        doubled.faults[1] = doubled.faults[0];
        doubled.detect[1] = doubled.detect[0];
        assert!(!injection_agrees(&n, &doubled));
        a.detect[0] ^= 1;
        assert!(!injection_agrees(&n, &a));
        assert_eq!(atpg_checks(&n, &a), Err(4));
        let mut tally = SweepTally {
            harmless: 1,
            total: 1,
            ..SweepTally::default()
        };
        assert_eq!(sweep_clean(&tally), Ok(()));
        (tally.harmless, tally.missed) = (0, 1);
        assert_eq!(sweep_clean(&tally), Err(5));
    }

    /// A failure report names the case, the formula and the check, and ends
    /// with `verify: FAIL`, so `verify N --seed S` reproduces it.
    #[test]
    fn failure_report_names_the_case() {
        let mut v = verify(3, 7);
        v.failure = Some(Failure::Check {
            draw: 17,
            formula: "a&b|c".to_owned(),
            check: 2,
        });
        assert_eq!(
            report(&v),
            "verify  3 random designs from seed 0x7\nfailed: case 17 'a&b|c': LVS structural and functional\nverify: FAIL\n"
        );
        // Running out of draws is no check's failure and has no formula, so
        // the report says what happened instead of naming either.
        v.failure = Some(Failure::Starved {
            accepted: 1,
            draws: 192,
        });
        assert_eq!(
            report(&v),
            "verify  3 random designs from seed 0x7\nfailed: only 1 of 3 designs were accepted in 192 draws\nverify: FAIL\n"
        );
    }
}
