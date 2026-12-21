//! Oracles from outside the code, metamorphic properties, and every small
//! formula there is.
//!
//! The property suite (`tests/properties.rs`) checks tapeout against itself
//! on random formulas: synthesis against the parser's `eval`, the factory
//! test against a subset search. Most of this file checks tapeout against
//! answers that don't come from its own code:
//!
//! - **Truth tables written by hand** for the designs the README and the
//!   book show. The full adder's and the comparator's are written as
//!   arithmetic, `2·co + s = a + b + c` and `eq = (a == b)`, oracles anyone
//!   can check in their head.
//! - **Metamorphic properties**: two formulas that must give the same
//!   answer for reasons that have nothing to do with how tapeout works.
//!   Renaming the inputs can't change how many gates or tests a design
//!   needs; extra spaces can't change a single byte of output; De Morgan's
//!   law says `~(x&y)` and `~x|~y` are the same function.
//! - **Bounded-exhaustive runs**: not a sample of small formulas but all of
//!   them. Every formula with at most 2 operators over `a, b, c, 0, 1`
//!   (2,565 of them) runs in the default suite; every formula with at most 3
//!   operators over `a, b, c` (14,133) runs in CI's tier 2.
//!
//! The rest are cross-checks and coverage: the scalar fault simulator
//! against the bit-parallel one, the generator against the features the
//! random tests need, and designs with more outputs than it draws.

// The helpers here aren't `#[test]` functions, so clippy's "allow unwrap in
// tests" setting doesn't reach them; a failed unwrap is a failed test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use tapeout::atpg::simulate_with_fault;
use tapeout::error::Error;
use tapeout::generate::{DEFAULT_SEED, case_seed, fair_rejection, gen_design};
use tapeout::parse::{Expr, parse};
use tapeout::render::render;
use tapeout::rng::Rng;
use tapeout::synth::{GateKind, Netlist, project_row, simulate, synth};
use tapeout::{Report, refuse_trivial, run};

/// Runs a formula that must be accepted.
fn report(src: &str) -> Report {
    run(src).unwrap_or_else(|e| panic!("{src}: {e}"))
}

/// The extracted netlist's output bits for every row, in row order: the
/// truth table of the chip as drawn, read back from its metal.
fn table(r: &Report) -> Vec<u16> {
    (0..1u32 << r.extracted.inputs.len())
        .map(|row| simulate(&r.extracted, row))
        .collect()
}

// ANCHOR: truth_tables
/// Hand-written truth tables for the designs the README and the book show,
/// against the chip LVS rebuilt from the layout. Row `r` has input `i` at
/// bit `i` (inputs sorted by name); bit `k` of each entry is output `k`.
/// The full adder's and the comparator's tables aren't written out at all:
/// they're arithmetic.
#[test]
fn truth_tables_match_extracted() {
    // The hero, (a&b)|~c: 0 only when c=1 and a, b are not both 1.
    assert_eq!(table(&report("(a&b)|~c")), [1, 1, 1, 1, 0, 0, 0, 1]);
    // eq compares two 2-bit numbers: inputs a0 a1 b0 b1 at bits 0 to 3, so
    // a is the row's low two bits and b its high two.
    for (row, bit) in table(&report("eq = ~(a1^b1) & ~(a0^b0)"))
        .into_iter()
        .enumerate()
    {
        assert_eq!(bit == 1, row & 3 == row >> 2, "row {row:04b}");
    }
    // ~(a&b): only row 3 (a=1, b=1) gives 0.
    assert_eq!(table(&report("~(a&b)")), [1, 1, 1, 0]);
    // y = s ? a : b, inputs a, b, s at bits 0, 1, 2: with s=0 the output is
    // b, with s=1 it's a.
    assert_eq!(table(&report("y = s&a | ~s&b")), [0, 0, 1, 1, 0, 1, 0, 1]);
    // ^ binds between & and |: a | b ^ c is a | (b ^ c), and a ^ b & c is
    // a ^ (b & c). The wrong groupings would give [0,1,1,1,1,0,0,0] and
    // [0,0,0,0,0,1,1,0].
    assert_eq!(table(&report("a | b ^ c")), [0, 1, 1, 1, 1, 1, 0, 1]);
    assert_eq!(table(&report("a ^ b & c")), [0, 1, 0, 1, 0, 1, 1, 0]);
    // a^b^c is 1 when an odd number of inputs are 1.
    assert_eq!(table(&report("a^b^c")), [0, 1, 1, 0, 1, 0, 0, 1]);
    // Majority is 1 when at least two inputs are 1.
    assert_eq!(
        table(&report("y = a&b | a&c | b&c")),
        [0, 0, 0, 1, 0, 1, 1, 1]
    );
    // The full adder adds three bits: carry and sum, read as a 2-bit
    // number, equal a + b + c on every row.
    let adder = report("s = a^b^c; co = a&b | c&(a^b)");
    for (row, bits) in table(&adder).into_iter().enumerate() {
        let (s, co) = (u32::from(bits & 1), u32::from(bits >> 1 & 1));
        assert_eq!(2 * co + s, (row as u32).count_ones(), "row {row:03b}");
    }
}
// ANCHOR_END: truth_tables

/// 300 accepted designs from the shared generator, for the metamorphic
/// properties and the fault-simulator check below. The seeds are the
/// property suite's, but the sizes cycle 1 to 8 by case number instead of
/// following its `case_size`, so this corpus overlaps that one without
/// repeating it.
fn designs() -> Vec<(String, Report)> {
    let v = (0..600)
        .map(|i| {
            gen_design(
                &mut Rng::new(case_seed(DEFAULT_SEED, i)),
                1 + (i % 8) as u32,
            )
        })
        .filter_map(|f| match run(&f) {
            Ok(r) => Some((f, r)),
            // Skipping is only fair for a formula with nothing or too much
            // to build; anything else is a bug these properties must report,
            // not quietly step over.
            Err(e) if fair_rejection(&e) => None,
            Err(e) => panic!("'{f}': {e}"),
        })
        .take(300)
        .collect::<Vec<_>>();
    assert_eq!(
        v.len(),
        300,
        "600 draws gave fewer than 300 accepted designs"
    );
    v
}

/// Rewrites every input name in a formula through `map`, by rebuilding it
/// from its parsed tree (renaming text by search-and-replace could hit part
/// of a longer name).
fn renamed(d: &tapeout::parse::Design, map: &dyn Fn(&str) -> String) -> String {
    fn walk(e: &Expr, map: &dyn Fn(&str) -> String) -> Expr {
        let b = |x: &Expr| Box::new(walk(x, map));
        match e {
            Expr::Var(v) => Expr::Var(map(v)),
            Expr::Const(c) => Expr::Const(*c),
            Expr::Not(x) => Expr::Not(b(x)),
            Expr::And(x, y) => Expr::And(b(x), b(y)),
            Expr::Or(x, y) => Expr::Or(b(x), b(y)),
            Expr::Xor(x, y) => Expr::Xor(b(x), b(y)),
        }
    }
    let parts: Vec<String> = d
        .outputs
        .iter()
        .map(|(name, e)| format!("{name} = {}", walk(e, map)))
        .collect();
    parts.join("; ")
}

/// Consistently renaming the inputs keeps the gate count, the size of the
/// factory test and the verdict. I reverse the alphabetical order (a→h,
/// b→g, c→f, d→e), which reverses the order of the pin rows, so the layout
/// changes while the circuit doesn't (only a one-input design, or the
/// middle input of three, keeps its row).
#[test]
fn prop_rename_vars() {
    let map = |v: &str| match v {
        "a" => "h".to_owned(),
        "b" => "g".to_owned(),
        "c" => "f".to_owned(),
        "d" => "e".to_owned(),
        other => other.to_owned(),
    };
    for (f, r) in designs() {
        let g = renamed(&r.design, &map);
        let r2 = run(&g).unwrap_or_else(|e| panic!("'{f}' renamed to '{g}': {e}"));
        assert_eq!(
            r2.netlist.gates.len(),
            r.netlist.gates.len(),
            "'{f}' vs '{g}'"
        );
        assert_eq!(r2.atpg.tests.len(), r.atpg.tests.len(), "'{f}' vs '{g}'");
    }
}

/// Whitespace between tokens never changes a byte of the output. Each
/// formula gets a space after every operator and bracket and a tab in
/// front; spaces can't split a name, since none is added inside one.
#[test]
fn prop_whitespace_invariant() {
    for (f, r) in designs() {
        let spaced: String = std::iter::once('\t')
            .chain(f.chars().flat_map(|c| {
                let pad = "&|^~!()=;".contains(c).then_some(' ');
                std::iter::once(c).chain(pad)
            }))
            .collect();
        let again = run(&spaced).unwrap_or_else(|e| panic!("'{spaced}': {e}"));
        assert_eq!(
            render(&again, true),
            render(&r, true),
            "'{f}' vs '{spaced}'"
        );
    }
}

/// De Morgan's law, an oracle from outside the code: `~(x&y)` and `~x|~y`
/// are the same function for any x and y, so tapeout must accept or reject
/// both alike and, when it accepts, draw two chips with the same truth
/// table.
#[test]
fn prop_demorgan_equivalent() {
    let mut rng = Rng::new(DEFAULT_SEED);
    let mut compared = 0;
    for _ in 0..1000 {
        let (xs, ys) = (1 + rng.below(3) as u32, 1 + rng.below(3) as u32);
        let (x, y) = (gen_design(&mut rng, xs), gen_design(&mut rng, ys));
        if x.contains('=') || y.contains('=') {
            continue; // named or two-output draws can't be nested
        }
        let (lhs, rhs) = (format!("~(({x})&({y}))"), format!("~({x})|~({y})"));
        match (run(&lhs), run(&rhs)) {
            (Ok(a), Ok(b)) => {
                assert_eq!(a.extracted.inputs, b.extracted.inputs, "{lhs} vs {rhs}");
                assert_eq!(table(&a), table(&b), "{lhs} vs {rhs}");
                compared += 1;
            }
            (Err(a), Err(b)) => assert_eq!(a.exit_code(), b.exit_code(), "{lhs} vs {rhs}"),
            (a, b) => panic!("{lhs} gave {:?}, {rhs} gave {:?}", a.err(), b.err()),
        }
    }
    assert!(compared > 200, "only {compared} pairs compared");
}

/// The scalar fault simulator, on every fault of 300 designs: forcing each
/// stuck wire in the scalar simulator, row by row, changes the output on
/// exactly the rows the bit-parallel fault simulator said it would.
#[test]
fn injection_matches_fault_sim_on_designs() {
    for (f, r) in designs() {
        let n = &r.extracted;
        for (fault, &detect) in r.atpg.faults.iter().zip(&r.atpg.detect) {
            let rows = (0..1u32 << n.inputs.len())
                .filter(|&row| simulate_with_fault(n, fault, row) != simulate(n, row))
                .fold(0u32, |m, row| m | 1 << row);
            assert_eq!(rows, detect, "'{f}': {}", fault.name(n));
        }
    }
}

/// The generator reaches every feature the checks need to see: all four
/// gate kinds, a net with fan-out, a redundant stuck wire, a design of the
/// full 15 gates, `!` as well as `~`, named outputs, and two outputs. A
/// generator that quietly stopped making one of these would leave a hole in
/// every random test.
#[test]
fn generator_reaches_every_feature() {
    let mut kinds = [false; 4];
    let (mut fanout, mut redundant, mut full, mut bang, mut named, mut two) =
        (false, false, false, false, false, false);
    let mut tilde = false;
    for i in 0..2000 {
        let f = gen_design(
            &mut Rng::new(case_seed(DEFAULT_SEED, i)),
            1 + (i % 15) as u32,
        );
        bang |= f.contains('!');
        tilde |= f.contains('~');
        named |= f.contains(" = ");
        let Ok(r) = run(&f) else { continue };
        let n: &Netlist = &r.netlist;
        for g in &n.gates {
            kinds[match g.kind {
                GateKind::Inv => 0,
                GateKind::Nand2 => 1,
                GateKind::Nor2 => 2,
                GateKind::Xor2 => 3,
            }] = true;
        }
        let readers = |net| {
            n.gates
                .iter()
                .flat_map(|g| &g.inputs)
                .filter(|&&m| m == net)
                .count()
        };
        fanout |= n.inputs.iter().any(|&(_, net)| readers(net) > 1);
        redundant |= !r.atpg.redundant.is_empty();
        full |= n.gates.len() == tapeout::synth::MAX_GATES;
        two |= n.outputs.len() == 2;
    }
    assert_eq!(kinds, [true; 4], "gate kinds INV ND2 NR2 XR2");
    assert!(fanout && redundant && full && bang && tilde && named && two);
}

/// A leaf's truth table over the inputs `a`, `b`, `c` as an 8-bit mask: bit
/// `row` is the leaf's value on that row, where `a` is bit 0 of the row, `b`
/// bit 1 and `c` bit 2. So `a` is 1 on the odd rows, `0xAA`.
fn leaf_mask(leaf: &str) -> u8 {
    match leaf {
        "a" => 0xAA,
        "b" => 0xCC,
        "c" => 0xF0,
        "1" => 0xFF,
        _ => 0x00,
    }
}

/// Every expression with exactly `ops` operators over `leaves`, fully
/// parenthesised, so each string has exactly one parse: a leaf; `~x`;
/// `(x & y)`, `(x | y)` and `(x ^ y)` for every way of splitting the
/// remaining operators between x and y.
///
/// Each comes with its truth table, worked out while the text is built,
/// with Rust's own `!`, `&`, `|` and `^` on the masks. That makes the
/// enumerator a second opinion on what a formula means: it never parses
/// anything, so a precedence or evaluation bug in tapeout can't agree with
/// it by accident.
fn all_exprs(ops: usize, leaves: &[&str]) -> Vec<(String, u8)> {
    if ops == 0 {
        return leaves
            .iter()
            .map(|s| ((*s).to_owned(), leaf_mask(s)))
            .collect();
    }
    let mut out: Vec<(String, u8)> = all_exprs(ops - 1, leaves)
        .into_iter()
        .map(|(x, m)| (format!("~{x}"), !m))
        .collect();
    for left in 0..ops {
        for (x, mx) in all_exprs(left, leaves) {
            for (y, my) in all_exprs(ops - 1 - left, leaves) {
                out.push((format!("({x} & {y})"), mx & my));
                out.push((format!("({x} | {y})"), mx | my));
                out.push((format!("({x} ^ {y})"), mx ^ my));
            }
        }
    }
    out
}

/// Runs every formula and returns (accepted, rejected). Fails on anything
/// but a pass or a clean user error, on a rejection outside `allowed`, and
/// on any answer that disagrees with the formula's mask: a chip that
/// computes something else on some row, a constant of the wrong value, or a
/// wire to the wrong input.
fn run_all(formulas: &[(String, u8)], allowed: fn(&Error) -> bool) -> (usize, usize) {
    let names = ["a", "b", "c"].map(str::to_owned);
    let (mut ok, mut rejected) = (0, 0);
    for (f, mask) in formulas {
        match run(f) {
            Ok(r) => {
                // The extracted netlist, the chip as drawn, on all 8 rows
                // over a, b, c; `project_row` drops the inputs it doesn't use.
                for row in 0..8u32 {
                    let got = simulate(&r.extracted, project_row(&r.extracted, &names, row)) & 1;
                    assert_eq!(got, u16::from(mask >> row & 1), "'{f}' row {row:03b}");
                }
                ok += 1;
            }
            Err(e) if e.exit_code() == 1 && allowed(&e) => {
                match &e {
                    Error::Constant { value, .. } => {
                        assert_eq!(*mask, if *value { 0xFF } else { 0x00 }, "'{f}': {e}");
                    }
                    Error::JustWire { input, .. } => {
                        assert_eq!(*mask, leaf_mask(input), "'{f}': {e}");
                    }
                    _ => {}
                }
                rejected += 1;
            }
            Err(e) => panic!("'{f}': {e}"),
        }
    }
    (ok, rejected)
}

// ANCHOR: bounded_exhaustive
/// Every expression with at most 2 operators over `a, b, c, 0, 1`. There are
/// 2,565 (5 leaves, 80 with one operator, 2,480 with two), and each one
/// either passes every check or is a clean user error: a constant or a bare
/// wire, which this alphabet makes often (`a & 0`, `~~b`). Either way the
/// answer must match the truth table the enumerator worked out on its own:
/// the drawn chip on every row, or the constant's value, or the wire's input.
#[test]
#[allow(clippy::print_stderr)] // shown only with --nocapture
fn all_exprs_up_to_2_ops() {
    let leaves = ["a", "b", "c", "0", "1"];
    let all: Vec<(String, u8)> = (0..=2).flat_map(|k| all_exprs(k, &leaves)).collect();
    assert_eq!(all.len(), 2565);
    let (ok, rejected) = run_all(&all, |e| {
        matches!(e, Error::Constant { .. } | Error::JustWire { .. })
    });
    // The split, pinned: a change in what folds or what is refused shows here.
    assert_eq!((ok, rejected), (1437, 1128));
    eprintln!(
        "{} formulas, up to 2 operators: {ok} pass, {rejected} clean user errors",
        all.len()
    );
}

/// The command line's refusal by truth table, against the enumerator's
/// truth tables, which never went near the parser: of the 2,565 formulas
/// with at most 2 operators, `refuse_trivial` refuses exactly the ones
/// whose table is all 0s, all 1s or one input's, with the right value or
/// input, and wherever synthesis refuses one too, the two errors are the
/// same error.
#[test]
fn refuse_trivial_is_exactly_the_trivial_tables() {
    let leaves = ["a", "b", "c", "0", "1"];
    let all: Vec<(String, u8)> = (0..=2).flat_map(|k| all_exprs(k, &leaves)).collect();
    let mut refused = 0;
    for (f, mask) in &all {
        let d = parse(f).unwrap_or_else(|e| panic!("'{f}': {e}"));
        let got = refuse_trivial(&d);
        match &got {
            Ok(()) => assert!(![0x00, 0xFF, 0xAA, 0xCC, 0xF0].contains(mask), "'{f}'"),
            Err(Error::Constant { value, .. }) => {
                assert_eq!(*mask, if *value { 0xFF } else { 0x00 }, "'{f}'");
            }
            Err(Error::JustWire { input, .. }) => assert_eq!(*mask, leaf_mask(input), "'{f}'"),
            Err(e) => panic!("'{f}': {e}"),
        }
        if let Err(e @ (Error::Constant { .. } | Error::JustWire { .. })) = synth(&d) {
            assert_eq!(got, Err(e), "'{f}'");
        }
        refused += usize::from(got.is_err());
    }
    // Pinned: 1,128 of these fold, and synthesis refuses them too
    // (`all_exprs_up_to_2_ops`); the other 396 are constants and wires only
    // the truth table sees, `(a | ~a)` and `(a & a)` among them.
    assert_eq!(refused, 1524);
}

/// Tier 2: every expression with at most 3 operators over `a, b, c` (no
/// constants), 14,133 of them. Exactly 6 are rejected, the formulas that
/// are only a wire (`a`, `b`, `c`, `~~a`, `~~b`, `~~c`); the other 14,127
/// are drawn, routed and pass every check.
#[test]
#[ignore = "14,133 full pipeline runs; CI tier 2 runs it"]
#[allow(clippy::print_stderr)] // shown only with --nocapture
fn all_exprs_up_to_3_ops_over_abc() {
    let all: Vec<(String, u8)> = (0..=3)
        .flat_map(|k| all_exprs(k, &["a", "b", "c"]))
        .collect();
    assert_eq!(all.len(), 14_133);
    let (ok, rejected) = run_all(&all, |e| matches!(e, Error::JustWire { .. }));
    assert_eq!((ok, rejected), (14_127, 6));
    eprintln!(
        "{} formulas, up to 3 operators: {ok} pass, {rejected} refused",
        all.len()
    );
}
// ANCHOR_END: bounded_exhaustive

/// The enumerator itself, on counts small enough to check by hand: 3 leaves;
/// 3 + 3·9 = 30 with one operator.
#[test]
fn all_exprs_counts() {
    assert_eq!(all_exprs(0, &["a", "b", "c"]).len(), 3);
    assert_eq!(all_exprs(1, &["a", "b", "c"]).len(), 30);
    assert!(parse(&all_exprs(2, &["a", "b"])[0].0).is_ok());
    // The masks follow the operators, not the parser: `~a` is the even
    // rows, and `(a ^ b)` the rows where exactly one of them is 1.
    let one = all_exprs(1, &["a", "b"]);
    assert!(one.contains(&("~a".to_owned(), 0x55)));
    assert!(one.contains(&("(a ^ b)".to_owned(), 0x66)));
}

/// Designs with three, four, eight and fifteen outputs, beyond the
/// generator's two: every output passes LVS on every row, and the LVS line
/// counts them. Fifteen one-gate outputs use the whole gate budget.
#[test]
fn many_outputs_pass() {
    for (src, k) in [
        ("p = a&b; q = b|c; r = a^c", 3),
        ("p = a&b; q = b|c; r = a^c; t = ~(a|c)", 4),
        (
            "o1 = ~a; o2 = ~b; o3 = ~c; o4 = ~d; o5 = ~(a&b); o6 = ~(c|d); o7 = a^d; o8 = ~(b&c)",
            8,
        ),
        (
            "o1=~a; o2=~b; o3=~c; o4=~d; o5=~(a&b); o6=~(c|d); o7=a^d; o8=~(b&c); \
             o9=~(a|b); o10=~(c&d); o11=a^b; o12=c^d; o13=~(a&c); o14=~(b|d); o15=a^c",
            15,
        ),
    ] {
        let r = report(src);
        assert_eq!(r.extracted.outputs.len(), k, "{src}");
        let text = render(&r, false);
        assert!(
            text.contains(&format!("computes all {k} formulas")),
            "{src}:\n{text}"
        );
    }
}
