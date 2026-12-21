//! Unit tests for `verify.rs`. I keep them out of that file so it reads as
//! the self-check behind `tapeout verify` alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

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
    let none = SweepTally::default();
    assert_eq!(sweep_clean(&tally, &none), Ok(()));
    (tally.harmless, tally.missed) = (0, 1);
    assert_eq!(sweep_clean(&tally, &none), Err(5));
    assert_eq!(sweep_clean(&none, &tally), Err(5));
}

/// A metal edit that only LVS caught fails check 5 even though nothing got
/// through. With a working DRC that bucket is empty by construction
/// (`drc_clean_edits_never_fail_lvs`), so an edit in it is a DRC hole that
/// LVS happened to cover. It's what makes a blinded DRC fail on every seed,
/// not only on seeds where an edit also slips past LVS. Catching a label
/// swap is LVS's job, though, so the relabel sweep's LVS catches still pass.
#[test]
fn a_metal_edit_only_lvs_caught_fails_the_sweep() {
    let lvs_caught = SweepTally {
        lvs_only: 1,
        total: 1,
        ..SweepTally::default()
    };
    let drc_caught = SweepTally {
        per_rule: [1, 0, 0, 0, 0, 0],
        total: 1,
        ..SweepTally::default()
    };
    assert_eq!(sweep_clean(&lvs_caught, &drc_caught), Err(5));
    assert_eq!(sweep_clean(&drc_caught, &lvs_caught), Ok(()));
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
