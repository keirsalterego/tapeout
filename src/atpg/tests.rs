//! Unit tests for `atpg.rs`. I keep them out of that file so it reads as
//! the factory-test generator alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;
use crate::generate::{DEFAULT_SEED, EXAMPLES};
use crate::parse::parse;
use crate::place::fixtures::{self, netlist};
use crate::rng::Rng;
use crate::synth::{simulate, synth};

/// The two-output designs: the half adder, and the full adder in its
/// 6-gate and 8-gate forms.
const ADDERS: [&str; 3] = [
    "s = a^b; co = a&b",
    "s = a^b^c; co = a&b | c&(a^b)",
    "s = a^b^c; co = a&b | a&c | b&c",
];

// The formulas these tests need that have no placement fixture,
// each with the netlist I derived by hand from synthesis's rules (the
// dual-polarity costs, the INV fallback, a direct gate winning
// a tie, post-order emission with the left operand first), in the
// fixtures' notation:
//
// - `~(a&b)`: the NOT of an AND is the AND's negative polarity, one NAND.
// - `a&b&c` is `(a&b)&c`. `a&b` costs 1 negative (a NAND) and 2 positive
//   (that NAND inverted, beating a NOR of two inverters at 3). The root
//   wants positive: a NOR of complements is 1 + 1 + 1 (INV c) = 3, a NAND
//   inverted is 1 + 2 + 0 + 1 = 4. Post-order: `ND2(a, b) → n3`,
//   `INV(c) → n4`, `NR2(n3, n4) → n5`.
// - `a&b&c&d` is `((a&b)&c)&d`. `(a&b)&c` costs 3 in both polarities;
//   its negative form is `NAND(INV(NAND(a, b)), c)`. The root positive
//   costs 5 as a NOR of complements (1 + 3 + 1) and 5 as an inverted NAND
//   (1 + 3 + 0 + 1); the direct gate wins the tie. Post-order:
//   `ND2(a, b) → n4`, `INV(n4) → n5`, `ND2(n5, c) → n6`, `INV(d) → n7`,
//   `NR2(n6, n7) → n8`.
// - `a|b|c|d` is the dual, NOR and NAND swapped: `NR2(a, b) → n4`,
//   `INV(n4) → n5`, `NR2(n5, c) → n6`, `INV(d) → n7`, `ND2(n6, n7) → n8`.
// - `a & ~b`: positive AND as a NOR of complements is INV(a) plus `~~b =
//   b` (free), 2; a NAND inverted is 3. `INV(a) → n2`, `NR2(n2, b) → n3`.
// - `a & (a | b)`: `a|b` costs 1 negative (a NOR). The root positive is a
//   NOR of complements, 1 + 1 + 1 = 3, against 4 for an inverted NAND.
//   `INV(a) → n2`, `NR2(a, b) → n3`, `NR2(n2, n3) → n4`.
// - `a&b | a&c`: each AND is one NAND in negative polarity, so the root
//   OR is a NAND of the two, 3. `ND2(a, b) → n3`, `ND2(a, c) → n4`,
//   `ND2(n3, n4) → n5`.
// - `a | ~a`: positive OR as a NAND of complements: `~a` is INV(a) and
//   `~~a` is `a`, 2, against 3 for an inverted NOR. `INV(a) → n1`,
//   `ND2(n1, a) → n2`.
// - `eq = ~(a1^b1) & ~(a0^b0)`, inputs sorted `a0 a1 b0 b1`. Each
//   `~(x^y)` costs 1 negative (the XOR itself). The root positive is a NOR
//   of complements, 1 + 1 + 1 = 3. `XR2(a1, b1) → n4`, `XR2(a0, b0) → n5`,
//   `NR2(n4, n5) → n6`: 2 XR2 and 1 NR2.
/// The hand-derived netlists, as `(formula, inputs, gates, outputs)`.
const HAND: [(&str, &str, &str, &str); 9] = [
    ("~(a&b)", "a b", "ND2 0 1", "out 2"),
    ("a&b&c", "a b c", "ND2 0 1, INV 2, NR2 3 4", "out 5"),
    (
        "a&b&c&d",
        "a b c d",
        "ND2 0 1, INV 4, ND2 5 2, INV 3, NR2 6 7",
        "out 8",
    ),
    (
        "a|b|c|d",
        "a b c d",
        "NR2 0 1, INV 4, NR2 5 2, INV 3, ND2 6 7",
        "out 8",
    ),
    ("a & ~b", "a b", "INV 0, NR2 2 1", "out 3"),
    ("a & (a | b)", "a b", "INV 0, NR2 0 1, NR2 2 3", "out 4"),
    ("a&b | a&c", "a b c", "ND2 0 1, ND2 0 2, ND2 3 4", "out 5"),
    ("a | ~a", "a", "INV 0, ND2 1 0", "out 2"),
    (
        "eq = ~(a1^b1) & ~(a0^b0)",
        "a0 a1 b0 b1",
        "XR2 1 3, XR2 0 2, NR2 4 5",
        "eq 6",
    ),
];

/// The netlist synthesis builds for a formula, adders included.
fn synthesized(src: &str) -> Netlist {
    synth(&parse(src).unwrap()).unwrap()
}

/// Every netlist the whole-table tests run on: the six examples, the
/// adders and the [`HAND`] formulas as synthesis builds them, then 300
/// random netlists with 1 or 2 outputs (synthesis can build up to 8;
/// the random ones stop at 2).
fn every() -> Vec<Netlist> {
    let mut rng = Rng::new(DEFAULT_SEED);
    let hand = HAND.iter().map(|h| h.0);
    let formulas = EXAMPLES.into_iter().chain(ADDERS).chain(hand);
    let random = (0..300).map(|_| fixtures::random(&mut rng));
    formulas.map(synthesized).chain(random).collect()
}

/// The names of some faults of `n`, in order.
fn names<'a>(n: &Netlist, faults: impl IntoIterator<Item = &'a Fault>) -> Vec<String> {
    faults.into_iter().map(|f| f.name(n)).collect()
}

/// The rows on which `fault` changes some output, found the slow way:
/// [`simulate_with_fault`] against synthesis's own `simulate` for the
/// good circuit, one row at a time.
fn rows_changed(n: &Netlist, fault: &Fault) -> u32 {
    (0..1 << n.inputs.len())
        .filter(|&row| simulate_with_fault(n, fault, row) != simulate(n, row))
        .fold(0, |rows, row| rows | 1 << row)
}

/// Synthesis builds exactly the netlists I derived by hand in [`HAND`].
/// The tests below read their circuits from synthesis, and the hand
/// work explains, gate by gate, what they are checking.
#[test]
fn hand_derivations_match_synth() {
    for (formula, inputs, gates, outputs) in HAND {
        assert_eq!(synthesized(formula), netlist(inputs, gates, outputs));
    }
}

/// `a&b | a&c` reads `a` in two gates, so `a` gets a branch fault on
/// each sink, pin A of cells 0 and 1. `b` and `c` have one sink each and
/// get none (their stem fault is the same fault).
#[test]
fn fanout_branches_listed() {
    let t = atpg(&synthesized("a&b | a&c"));
    let branches: Vec<_> = t
        .faults
        .iter()
        .filter_map(|f| match f.site {
            FaultSite::Branch { gate, pin } => Some((gate, pin, f.stuck_at)),
            FaultSite::Stem(_) => None,
        })
        .collect();
    assert_eq!(
        branches,
        [(0, 0, false), (0, 0, true), (1, 0, false), (1, 0, true)]
    );
}

/// A die output is a sink too. Synthesis never reads an output's net in
/// another gate, so this netlist is built by hand: `y` is the NAND's
/// output and also the inverter's input, so net 2 has two sinks and the
/// inverter's pin A gets branch faults of its own. Counting only gate
/// pins would see one sink and list none.
#[test]
fn an_output_that_feeds_a_gate_is_a_branch_point() {
    let n = netlist("a b", "ND2 0 1, INV 2", "y 2, z 3");
    let branches: Vec<_> = (fault_list(&n).iter())
        .filter_map(|f| match f.site {
            FaultSite::Branch { gate, pin } => Some((gate, pin, f.stuck_at)),
            FaultSite::Stem(_) => None,
        })
        .collect();
    assert_eq!(branches, [(1, 0, false), (1, 0, true)]);
}

/// Fault names read like `a/0`, `out/1` or `c0.A/1`, and the whole
/// list, in order, pins the fault-list order the render and `--break
/// stuck` rely on: stems in net order, then branches, `/0` before `/1`.
#[test]
fn fault_names_format() {
    let n = synthesized("a&b | a&c");
    assert_eq!(
        names(&n, &atpg(&n).faults),
        [
            "a/0", "a/1", "b/0", "b/1", "c/0", "c/1", "n3/0", "n3/1", "n4/0", "n4/1", "out/0",
            "out/1", "c0.A/0", "c0.A/1", "c1.A/0", "c1.A/1",
        ]
    );
}

/// A branch fault reaches one reader, a stem fault all of them. In
/// `a&b | a&c`, pin A of cell 0 stuck at 0 forces that NAND high, which
/// only shows where `a&b` alone made the output 1: a=1 b=1 c=0, row 3.
/// Cell 1's pin is the mirror image, a=1 b=0 c=1, row 5. `a` itself stuck
/// at 0 kills both products, so every row where the output was 1
/// changes: 3, 5 and 7.
#[test]
fn simulate_with_fault_stem_and_branch() {
    let n = synthesized("a&b | a&c");
    let stuck_at_0 = |site| Fault {
        site,
        stuck_at: false,
    };
    let pin_a = |gate| FaultSite::Branch { gate, pin: 0 };
    assert_eq!(rows_changed(&n, &stuck_at_0(pin_a(0))), 1 << 3);
    assert_eq!(rows_changed(&n, &stuck_at_0(pin_a(1))), 1 << 5);
    let stem = stuck_at_0(FaultSite::Stem(NetId(0)));
    assert_eq!(rows_changed(&n, &stem), 1 << 3 | 1 << 5 | 1 << 7);
}

/// `a & (a | b)` is just `a`, built as `NOR(INV(a), NOR(a, b))`. I
/// worked out by hand which faults can never show: both faults on `b`
/// (it can't matter); `n3/0`, the inner NOR stuck at 0, which leaves
/// `NOR(~a, 0) = a`; and `c1.A/1`, that NOR's `a` pin stuck at 1, which
/// forces the same 0. The other 10 of the 14 faults are caught.
#[test]
fn redundancy_reported() {
    let n = synthesized("a & (a | b)");
    let t = atpg(&n);
    let redundant = t.redundant.iter().map(|&i| &t.faults[i]);
    assert_eq!(names(&n, redundant), ["b/0", "b/1", "n3/0", "c1.A/1"]);
    assert_eq!(coverage(&t), (10, 14));
}

/// `a | ~a` is 1 on every row, so 6 of its 10 faults can never show:
/// exactly the redundant line the book's factory-test chapter shows, in
/// its order. The 4 left are the ones that pull the output to 0
/// somewhere.
#[test]
fn tautology_note() {
    let n = synthesized("a | ~a");
    let t = atpg(&n);
    assert_eq!(coverage(&t), (4, 10));
    let redundant = t.redundant.iter().map(|&i| &t.faults[i]);
    assert_eq!(
        names(&n, redundant),
        ["a/0", "a/1", "n1/0", "out/1", "c0.A/1", "c1.B/0"]
    );
}

/// The ATPG verdict line prints the detected count from `coverage` and
/// the redundant line lists `redundant`, so on every netlist the two
/// must split the fault list exactly: detected faults have a non-empty
/// detect set, redundant ones an empty one, and none is in both.
#[test]
fn factory_line_counts_match_coverage() {
    for n in every() {
        let t = atpg(&n);
        let caught = t.detect.iter().filter(|&&d| d != 0).count();
        let listed = t.faults.len() - t.redundant.len();
        assert_eq!(coverage(&t), (listed, t.faults.len()));
        assert_eq!(caught + t.redundant.len(), t.faults.len());
        assert!(t.redundant.iter().all(|&i| t.detect[i] == 0));
    }
}

/// An oracle: the scalar simulator, one row at a time
/// through `GateKind::eval` and compared with synthesis's `simulate`,
/// must find exactly the detect set the bit-parallel simulator found, for
/// every fault (stems and branches) of every netlist in [`every`].
#[test]
fn prop_fault_sim_matches_literal_injection() {
    let mut branches = 0;
    for (case, n) in every().iter().enumerate() {
        let t = atpg(n);
        for (f, &d) in t.faults.iter().zip(&t.detect) {
            assert_eq!(rows_changed(n, f), d, "case {case}: {}\n{n:?}", f.name(n));
            branches += usize::from(matches!(f.site, FaultSite::Branch { .. }));
        }
    }
    assert!(branches > 100, "only {branches} branch faults checked");
}

/// An oracle from outside this project: a 2-input NAND has 6 stuck-at
/// faults, all catchable, and needs exactly the tests 01, 10 and 11.
/// Each is forced: 01 is the only row that catches `a/1`, 10 the only
/// one for `b/1`, 11 the only one for `a/0`; 00 catches nothing new.
/// With `a` as bit 0, 10 (a=1 b=0) is row 1, 01 is row 2, 11 is row 3.
#[test]
fn nand2_textbook() {
    let t = atpg(&synthesized("~(a&b)"));
    assert!(
        t.faults
            .iter()
            .all(|f| matches!(f.site, FaultSite::Stem(_)))
    );
    assert_eq!(coverage(&t), (6, 6));
    assert_eq!(t.tests, [1, 2, 3]);
}

/// The same textbook oracle again: an n-input AND needs exactly n + 1
/// tests, all ones and each row with a single zero, and an OR the dual,
/// all zeros and each single one. Synthesis builds these from several
/// gates, but with no fan-out, and by the checkpoint theorem the tests
/// for the input faults of a fan-out-free circuit catch every fault in
/// it, so the count stays n + 1 and the rows are forced. Rows are written
/// in binary with `a` as the lowest bit.
#[test]
fn atpg_textbook_and_or() {
    let and3 = atpg(&synthesized("a&b&c"));
    assert_eq!(and3.tests, [0b011, 0b101, 0b110, 0b111]);
    let and4 = atpg(&synthesized("a&b&c&d"));
    assert_eq!(and4.tests, [0b0111, 0b1011, 0b1101, 0b1110, 0b1111]);
    let or4 = atpg(&synthesized("a|b|c|d"));
    assert_eq!(or4.tests, [0b0000, 0b0001, 0b0010, 0b0100, 0b1000]);
}

/// The hero's factory test, as the book's factory-test chapter and every
/// hero run print it: `tests (a b c): 000 101 011 111`, rows 0, 5, 6 and
/// 7, catching all 10 faults. Rows 5, 6 and 7 are forced (`b/1`, `a/1`,
/// `a/0`); `c/1` needs one of rows 0, 1 or 2, and the smallest-mask rule
/// picks 0.
#[test]
fn hero_atpg_vectors() {
    let t = atpg(&synthesized("(a&b)|~c"));
    assert_eq!(coverage(&t), (10, 10));
    assert_eq!(t.tests, [0, 5, 6, 7]);
}

/// `a & ~b` is 1 only at a=1 b=0, so that row is the only one that
/// catches `out/0` and must be a test. With `a` as bit 0 it is row 1;
/// a swapped bit order would make it row 2. The whole set, rows 0, 1
/// and 3, is forced: row 0 is the only one for `a/1`, row 3 the only one
/// for `b/0`. This pins the bit order; the tests line that prints row 1
/// as `10`, `a` first, is pinned in the render tests.
#[test]
fn atpg_rows_use_input_a_as_bit_0() {
    let n = synthesized("a & ~b");
    assert_eq!(n.inputs[0].0, "a");
    assert_eq!(atpg(&n).tests, [0, 1, 3]);
}

/// An oracle for minimality: brute force, without the table the search
/// uses: the k test rows catch every catchable fault, and no set of k − 1
/// rows does. Adding a row never uncovers a fault, so if no k − 1 rows
/// are enough, no smaller set is either.
#[test]
fn minimum_cross_check() {
    for (case, n) in every().iter().enumerate() {
        let t = atpg(n);
        let covers = |rows: u32| t.detect.iter().all(|&d| d == 0 || d & rows != 0);
        assert!(covers(t.tests.iter().fold(0, |m, row| m | 1 << row)));
        let k = t.tests.len() as u32;
        for rows in 0u32..1 << (1 << n.inputs.len()) {
            if rows.count_ones() + 1 == k {
                assert!(!covers(rows), "case {case}: {rows:#b} also covers\n{n:?}");
            }
        }
    }
}

/// Detection counts a difference on any output, not just the first. In the
/// half adder, `co/0` shows only on the carry pin (at a=1 b=1 the sum is 0
/// either way), so a check of output 0 alone would call it redundant. I
/// worked the sizes out by hand before this code existed: half adder 18
/// faults and 3 tests of 4 rows; the 6-gate adder 34 faults, all
/// catchable, and 6 tests, every row but 000 and 111; the 8-gate adder 40
/// faults and 6 tests.
#[test]
fn two_output_any_bit_detects() {
    let half = synthesized("s = a^b; co = a&b");
    let t = atpg(&half);
    assert_eq!((t.faults.len(), t.tests.len()), (18, 3));
    let co0 = t.faults.iter().position(|f| f.name(&half) == "co/0");
    assert_eq!(t.detect[co0.unwrap()], 1 << 3);
    let t = atpg(&synthesized("s = a^b^c; co = a&b | c&(a^b)"));
    assert_eq!(coverage(&t), (34, 34));
    assert_eq!(t.tests, [1, 2, 3, 4, 5, 6]);
    let t = atpg(&synthesized("s = a^b^c; co = a&b | a&c | b&c"));
    assert_eq!((t.faults.len(), t.tests.len()), (40, 6));
}

/// The two minimum sizes the README quotes: the 6-gate full adder needs
/// 6 of its 8 rows for 34 faults, and the 2-bit equality comparator,
/// 3 gates over 4 inputs, needs 4 of its 16 rows for 14 faults.
#[test]
fn atpg_minimum_sizes() {
    let t = atpg(&synthesized("s = a^b^c; co = a&b | c&(a^b)"));
    assert_eq!((t.tests.len(), t.faults.len()), (6, 34));
    let eq = synthesized("eq = ~(a1^b1) & ~(a0^b0)");
    let t = atpg(&eq);
    assert_eq!((eq.gates.len(), 1 << eq.inputs.len()), (3, 16));
    assert_eq!((t.tests.len(), t.faults.len()), (4, 14));
}

/// More than 4 inputs is more rows than a `u16` holds, so `atpg`
/// refuses with a clear message instead of answering wrongly.
#[test]
#[should_panic(expected = "at most 4 inputs")]
fn atpg_refuses_more_than_four_inputs() {
    let n = netlist("a b c d e", "ND2 0 1, ND2 2 3, NR2 5 6, NR2 7 4", "out 8");
    let _ = atpg(&n);
}
