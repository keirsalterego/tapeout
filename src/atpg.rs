//! ATPG: the factory test.
//!
//! # Why a correct design still needs a test
//!
//! DRC and LVS prove that the *drawing* is right. They say nothing about any
//! one chip that comes out of the factory. Chips are printed, not assembled:
//! light shines through a mask onto a silicon wafer, layer after layer, and
//! one wafer carries hundreds of copies of the design, called dies. The
//! process is very good and never perfect. A speck of dust breaks a wire, two
//! wires that should stay apart bridge, a via fails to form. These are
//! **manufacturing defects**, and a die with one is broken however good its
//! design was.
//!
//! So every die is tested before it is packaged and sold. A machine (ATE,
//! automatic test equipment) drives the chip's input pins with chosen values
//! and compares its output pins with the values a good chip gives. It can't
//! look inside; it only sees pins. Each set of input values is a **test** (a
//! test pattern, or test vector), and choosing them is **ATPG**, automatic
//! test pattern generation. It has two goals that pull against each other:
//! catch every defect that can be caught, and use as few tests as possible,
//! because every test costs tester time on every die shipped.
//!
//! # The single stuck-at fault model
//!
//! Nobody can list every physical defect, so test engineers reason about a
//! model of what defects do to the logic. The classic one, described by
//! R. D. Eldred in 1959 and still the baseline that test coverage is quoted
//! against, is the **stuck-at fault**: one net behaves as if it were tied to
//! 0 (stuck-at-0, written `/0`) or to 1 (`/1`), whatever its driver does. A
//! wire shorted to ground looks like a stuck-at-0; a gate input left floating
//! often settles at a fixed value. **Single** means one fault at a time: a
//! broken die is assumed to have exactly one. It's a simplification, and
//! everyone in the field knows it. Its value is that it is small enough to
//! reason about exactly, and test sets built for it catch a large share of
//! other defects as well.
//!
//! A row of the truth table **detects** a fault when the faulty chip's
//! outputs differ from the good chip's on that row. The tester compares every
//! output pin, so a difference on **any** output counts: a fault in the carry
//! logic of an adder is caught on the carry pin even when the sum pin is
//! fine.
//!
//! # Stems and fan-out branches
//!
//! A net with one driver and several readers (it **fans out**) is a small
//! tree of metal: a **stem** leaving the driver, and one **branch** into each
//! reader. A defect on the stem changes what every reader sees; a defect on
//! one branch changes only that reader. That is a different fault, often
//! caught by different rows. So a net with two or more sinks (readers) has
//! more places to break than one with a single sink. On a net with one sink
//! the stem and its only branch are the same wire, and a fault on either is
//! the same fault, so listing both would count it twice.
//!
//! That gives the fault list, built on the netlist LVS extracts from the
//! drawing, so the test is for the chip as drawn, not as intended:
//!
//! 1. a stem fault on every net, in net order: the inputs, then the gate
//!    outputs;
//! 2. then a branch fault on every gate input pin whose net has two or more
//!    sinks, in gate order and pin order (A, then B).
//!
//! Each site gets `/0`, then `/1`. Output pins on the die edge count as sinks
//! too, but get no branch fault of their own. In tapeout's netlists that
//! never changes the list, because synthesis shares no gates: a net that
//! drives an output drives nothing else. The order is part of the output, so
//! it is fixed here once: the redundant line lists faults in it, and
//! `--break stuck` is specified to pick the first one that fits.
//!
//! Faults are named the way a person reads the drawing: a stem by its net
//! ([`Netlist::net_name`]: `a/0`, `n3/1`, `out/0`), a branch by its cell and
//! pin (`c1.A/0` is pin A of cell 1 stuck at 0; cell `i` is gate `i`).
//!
//! The limits (BUILD.md §1.2) bound the list. At most 4 inputs and 8 gates
//! make at most 12 nets, so 24 stem faults, and at most 16 gate input pins,
//! so 32 branch faults: 56 faults in all.
//!
//! # Faults no test can catch
//!
//! Some faults change nothing an output can show. Take `a | ~a`, which
//! synthesis builds as `NAND(INV(a), a)`. Its output is 1 on every row. If
//! `a` sticks at 0, the inverter gives 1 and the NAND sees (1, 0): still 1.
//! No input can tell that chip from a good one. Such a fault is
//! **redundant** (undetectable). It is a fact about the circuit, not a gap
//! in the test: the logic has a part whose value never matters. I list these
//! faults on their own line rather than hide them, and coverage is detected
//! over *all* faults, never quietly over the ones I could catch.
//!
//! Because I try every row, "no row detects it" is a proof. ATPG tools for
//! large circuits can't try every input, so they give up on some faults
//! (they report them as aborted) and can't always tell a hard fault from an
//! impossible one. With 16 rows at most, I never have to give up.
//!
//! # Simulating all 16 rows at once
//!
//! To find the rows that detect a fault, I simulate the circuit with the
//! fault in it and compare its outputs with the good circuit's. One row at a
//! time would work, but there are at most 16 rows, and a `u16` has 16 bits,
//! so one word can hold a net's value on every row at once: bit `r` is the
//! value on row `r`. Input `i` is 1 on the rows whose bit `i` is set, so `a`
//! is `0xAAAA`, `b` is `0xCCCC`, `c` is `0xF0F0` and `d` is `0xFF00`. A NAND
//! of two such words is `!(x & y)`, and that one machine instruction computes
//! the gate on all 16 rows. This is parallel-pattern simulation, the
//! textbook trick; run with one fault at a time, as here, it is called PPSFP
//! (parallel-pattern single-fault propagation).
//!
//! The fault goes in by forcing a value. A stem fault replaces the net's word
//! with all zeros or all ones the moment it is computed, so every reader sees
//! it. A branch fault replaces the word only where its own gate reads that
//! pin. Then I XOR the faulty output words with the good ones, OR the outputs
//! together (any output counts), and keep the bits of rows that exist (`a&b`
//! has 4 rows; bits 4 to 15 are padding). That is the fault's **detect
//! set**: bit `r` is set when row `r` catches it.
//!
//! [`simulate_with_fault`] does the same job the slow way: one row, one
//! `bool` per net, every gate through [`GateKind::eval`]. It exists to be the
//! second opinion. The tests check that both simulators find the same detect
//! set for every fault, and `--break stuck` is specified to use it to show
//! one faulty chip failing its tests.
//!
//! # Where it sits
//!
//! The pipeline is `parse → synth → place → route → extract → drc → lvs →
//! atpg → render`. [`atpg`] reads the netlist LVS rebuilt from the layout and
//! hands on an [`Atpg`]: render is specified to print the redundant faults
//! and the verdict line from it, and `tapeout verify` to check it again.

use crate::synth::{GateKind, NetId, Netlist};

/// Where on a net a stuck-at fault sits: on the net as a whole, or on one
/// reader's input pin.
///
/// The module docs explain why a net with several readers has one stem and a
/// branch per reader, and why a net with one reader has only its stem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultSite {
    /// The net at its driver: every gate and output pin reading the net sees
    /// the stuck value.
    Stem(NetId),
    /// One input pin of one gate: only that gate sees the stuck value, and
    /// the net's other readers still see the driver. Listed only for nets
    /// with two or more sinks.
    Branch {
        /// The gate whose pin is stuck, as an index into
        /// [`Netlist::gates`]. Cell `i` of the layout is gate `i`, so this is
        /// also the cell number in the fault's name.
        gate: usize,
        /// Which input pin: 0 is pin A, 1 is pin B.
        pin: usize,
    },
}

/// One single stuck-at fault: a site, and the value it is stuck at.
///
/// It is `Copy` because it is two small numbers and a flag, and the
/// simulators pattern-match on it in their inner loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    /// Where the fault is.
    pub site: FaultSite,
    /// The value the site is stuck at: `false` for stuck-at-0, `true` for
    /// stuck-at-1.
    pub stuck_at: bool,
}

impl Fault {
    // ANCHOR: fault_name
    /// The fault's name, as every message prints it: `a/0`, `n3/1`, `out/0`
    /// for stem faults (the net's display name, [`Netlist::net_name`]), and
    /// `c1.A/0` for a branch fault on pin A of cell 1.
    ///
    /// The netlist must be the one the fault list was built from; it
    /// supplies the net names.
    #[must_use]
    pub fn name(&self, n: &Netlist) -> String {
        let site = match self.site {
            FaultSite::Stem(net) => n.net_name(net),
            FaultSite::Branch { gate, pin } => {
                format!("c{gate}.{}", if pin == 0 { 'A' } else { 'B' })
            }
        };
        format!("{site}/{}", u8::from(self.stuck_at))
    }
    // ANCHOR_END: fault_name
}

/// The factory test for one netlist: every fault, the rows that catch each
/// one, and the faults no row can catch.
///
/// The three vectors are parallel to the fault list: `detect[i]` and every
/// index in `redundant` refer to `faults[i]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Atpg {
    /// Every single stuck-at fault, in the order the module docs give:
    /// stems in net order, then branches in gate and pin order, `/0` before
    /// `/1` at each site.
    pub faults: Vec<Fault>,
    /// The detect set of each fault: bit `r` is set when truth-table row `r`
    /// catches it. Row `r` gives input `i` the value of bit `i` of `r`, the
    /// numbering `eval` and `simulate` use, so with inputs `a b c` row 5 is
    /// a=1 b=0 c=1. Only the low `2^inputs` bits can be set.
    pub detect: Vec<u32>,
    /// The indices of the redundant faults, the ones with an empty detect
    /// set, in ascending order.
    pub redundant: Vec<usize>,
}

/// How many faults the test catches, and how many there are: `(detected,
/// total)`.
///
/// Detected means the detect set is not empty. The difference is the
/// redundant faults, which no input can catch.
#[must_use]
pub fn coverage(a: &Atpg) -> (usize, usize) {
    // I count from `detect` rather than subtracting `redundant.len()`: the
    // fields are public, so this way the count can't disagree with the sets
    // it summarises, and there is no subtraction to underflow.
    let detected = a.detect.iter().filter(|&&rows| rows != 0).count();
    (detected, a.faults.len())
}

/// Builds the factory test for a netlist: the fault list, and every fault's
/// detect set from the bit-parallel simulator.
///
/// `n` is meant to be the netlist LVS extracted from the layout, so that the
/// test is for the chip as drawn. The cost is one simulation of at most 8
/// gates per fault, at most 57 runs (56 faults and the good circuit).
///
/// # Panics
///
/// If `n` has more than 4 inputs or more than 64 faults. The words hold 16
/// rows and the coverage sets 64 faults; parsing and synthesis never build
/// such a netlist (at most 4 inputs and 8 gates, so 56 faults), so this is a
/// bug in the caller, and I'd rather stop than answer wrongly.
#[must_use]
pub fn atpg(n: &Netlist) -> Atpg {
    let faults = fault_list(n);
    assert!(
        n.inputs.len() <= 4 && faults.len() <= 64,
        "atpg handles at most 4 inputs and 64 faults, got {} and {}",
        n.inputs.len(),
        faults.len()
    );
    // Rows 0..2^k exist; the word bits above them are padding, and a
    // difference there means nothing. With 4 inputs this keeps all 16 bits.
    let real_rows = u32::MAX >> (32 - (1 << n.inputs.len()));
    let good = simulate_rows(n, None);
    let detect: Vec<u32> = faults
        .iter()
        .map(|f| {
            // Any output counts: XOR each faulty output word with the good
            // one and OR them, so a row is set if some output differs there.
            let bad = simulate_rows(n, Some(f));
            let differ = good.iter().zip(&bad).fold(0, |d, (g, b)| d | (g ^ b));
            u32::from(differ) & real_rows
        })
        .collect();
    let redundant = (0..faults.len()).filter(|&i| detect[i] == 0).collect();
    Atpg {
        faults,
        detect,
        redundant,
    }
}

// ANCHOR: fault_list
/// Lists every single stuck-at fault of `n`, in the order the module docs
/// give: a stem on every net, then a branch on every gate input pin whose net
/// has two or more sinks, `/0` then `/1` at each site.
fn fault_list(n: &Netlist) -> Vec<Fault> {
    // Count each net's sinks first: every gate input pin, and every output
    // pin on the die edge. One pass over the pins, so the branch test below
    // is a lookup, not a search.
    let mut sinks = vec![0usize; n.net_count];
    let pins = n.gates.iter().flat_map(|g| &g.inputs);
    for net in pins.chain(n.outputs.iter().map(|(_, net)| net)) {
        sinks[net.0] += 1;
    }
    let stems = (0..n.net_count).map(|i| FaultSite::Stem(NetId(i)));
    let branches = n.gates.iter().enumerate().flat_map(|(gate, g)| {
        let sinks = &sinks;
        (0..g.inputs.len())
            .filter(move |&pin| sinks[g.inputs[pin].0] >= 2)
            .map(move |pin| FaultSite::Branch { gate, pin })
    });
    stems
        .chain(branches)
        .flat_map(|site| [false, true].map(|stuck_at| Fault { site, stuck_at }))
        .collect()
}
// ANCHOR_END: fault_list

// ANCHOR: simulate_rows
/// Simulates every row of the truth table at once, with at most one fault
/// forced, and returns one word per output: bit `r` of word `k` is output
/// `k` on row `r` (the module docs explain the encoding).
///
/// Only the low `2^inputs` bits mean anything. The gates run in netlist
/// order, which is topological, so each gate's input words are ready when
/// it runs: one pass, at most 8 gates.
fn simulate_rows(n: &Netlist, fault: Option<&Fault>) -> Vec<u16> {
    let forced = |stuck_at: bool| if stuck_at { u16::MAX } else { 0 };
    // A stem fault overrides its net's word as soon as the net is driven,
    // whether by an input pin or a gate, so every reader sees the stuck value.
    let stem = |net: NetId, word: u16| match fault {
        Some(&Fault {
            site: FaultSite::Stem(at),
            stuck_at,
        }) if at == net => forced(stuck_at),
        _ => word,
    };
    let mut word = vec![0u16; n.net_count];
    for (i, &(_, net)) in n.inputs.iter().enumerate() {
        // Input i is 1 exactly on the rows with bit i set: 0xAAAA for i = 0.
        let rows = (0..16u32).filter(|row| row >> i & 1 == 1);
        word[net.0] = stem(net, rows.fold(0, |w, row| w | 1 << row));
    }
    for (g, gate) in n.gates.iter().enumerate() {
        // A branch fault overrides only what this gate reads on that pin; the
        // net's other readers still see its real word. A missing pin (B of an
        // INV) reads as 0 and is never used.
        let pin = |p: usize| match fault {
            Some(&Fault {
                site: FaultSite::Branch { gate: fg, pin: fp },
                stuck_at,
            }) if (fg, fp) == (g, p) => forced(stuck_at),
            _ => gate.inputs.get(p).map_or(0, |net| word[net.0]),
        };
        let (a, b) = (pin(0), pin(1));
        let y = match gate.kind {
            GateKind::Inv => !a,
            GateKind::Nand2 => !(a & b),
            GateKind::Nor2 => !(a | b),
            GateKind::Xor2 => a ^ b,
        };
        word[gate.output.0] = stem(gate.output, y);
    }
    n.outputs.iter().map(|(_, net)| word[net.0]).collect()
}
// ANCHOR_END: simulate_rows

/// Runs one row of the truth table through the netlist with one fault in it,
/// one gate at a time, and returns the outputs: bit `k` is output `k`.
///
/// Row `r` gives input `i` the value of bit `i` of `r`, as `simulate` does.
/// The fault is forced the same way the bit-parallel simulator forces it: a
/// stem fault replaces its net's value as soon as the net is driven, a branch
/// fault replaces only the value its own gate reads on that pin. Everything
/// else is a plain simulation through [`GateKind::eval`].
///
/// This is the second opinion on [`atpg`] (module docs): a row detects a
/// fault exactly when this differs from the good circuit's outputs on that
/// row. The `u8` holds 8 outputs, the most the limits allow.
#[must_use]
pub fn simulate_with_fault(n: &Netlist, fault: &Fault, row: u32) -> u8 {
    simulate_row(n, Some(fault), row)
}

/// The scalar simulator behind [`simulate_with_fault`]; `None` runs the good
/// circuit, which the tests use as the reference.
///
/// I wrote it apart from [`simulate_rows`] on purpose: `bool`s instead of
/// words, one row instead of sixteen, and [`GateKind::eval`] instead of word
/// operators. Only the rule for where a fault goes is the same, because that
/// rule is the spec; the hand-worked tests pin it down separately.
fn simulate_row(n: &Netlist, fault: Option<&Fault>, row: u32) -> u8 {
    let stem = |net: NetId, value: bool| match fault {
        Some(&Fault {
            site: FaultSite::Stem(at),
            stuck_at,
        }) if at == net => stuck_at,
        _ => value,
    };
    let mut value = vec![false; n.net_count];
    for (i, &(_, net)) in n.inputs.iter().enumerate() {
        value[net.0] = stem(net, row >> i & 1 == 1);
    }
    for (g, gate) in n.gates.iter().enumerate() {
        let pin = |p: usize| match fault {
            Some(&Fault {
                site: FaultSite::Branch { gate: fg, pin: fp },
                stuck_at,
            }) if (fg, fp) == (g, p) => stuck_at,
            _ => gate.inputs.get(p).is_some_and(|net| value[net.0]),
        };
        value[gate.output.0] = stem(gate.output, gate.kind.eval(&[pin(0), pin(1)]));
    }
    let outputs = n.outputs.iter().enumerate();
    outputs.fold(0, |bits, (k, (_, net))| bits | u8::from(value[net.0]) << k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::DEFAULT_SEED;
    use crate::parse::{eval, parse};
    use crate::place::fixtures::{self, netlist};
    use crate::rng::Rng;

    // The formulas the Task 8 table needs that have no placement fixture,
    // each with the netlist I derived by hand from synthesis's rules (BUILD.md
    // §4.3: the dual-polarity costs, the INV fallback, a direct gate winning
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

    /// The hand-derived netlist for `formula`, from [`HAND`].
    fn hand(formula: &str) -> Netlist {
        let (_, inputs, gates, outputs) = HAND.iter().find(|h| h.0 == formula).unwrap();
        netlist(inputs, gates, outputs)
    }

    /// Every netlist the whole-table tests run on: the fixtures (the six
    /// examples and the adders), the hand-built ones, and 300 random
    /// netlists of every shape synthesis can produce.
    fn every() -> Vec<Netlist> {
        let mut rng = Rng::new(DEFAULT_SEED);
        let hand = HAND.iter().map(|h| self::hand(h.0));
        let random = (0..300).map(|_| fixtures::random(&mut rng));
        fixtures::all()
            .into_iter()
            .chain(hand)
            .chain(random)
            .collect()
    }

    /// The names of some faults of `n`, in order.
    fn names<'a>(n: &Netlist, faults: impl IntoIterator<Item = &'a Fault>) -> Vec<String> {
        faults.into_iter().map(|f| f.name(n)).collect()
    }

    /// The rows on which `fault` changes some output, found the slow way:
    /// [`simulate_with_fault`] against the good circuit, one row at a time.
    fn rows_changed(n: &Netlist, fault: &Fault) -> u32 {
        (0..1 << n.inputs.len())
            .filter(|&row| simulate_with_fault(n, fault, row) != simulate_row(n, None, row))
            .fold(0, |rows, row| rows | 1 << row)
    }

    /// My hand derivations must at least compute their formulas: every row
    /// of the good circuit equals `eval` of the parsed formula. Otherwise the
    /// textbook tests below would be checking the wrong circuit.
    #[test]
    fn hand_netlists_compute_their_formulas() {
        for (formula, ..) in HAND {
            let n = hand(formula);
            let e = &parse(formula).unwrap().outputs[0].1;
            let vars: Vec<String> = n.inputs.iter().map(|(s, _)| s.clone()).collect();
            for row in 0..1 << vars.len() {
                let want = u8::from(eval(e, &vars, row));
                assert_eq!(simulate_row(&n, None, row), want, "{formula} row {row}");
            }
        }
    }

    /// `a&b | a&c` reads `a` in two gates, so `a` gets a branch fault on
    /// each sink, pin A of cells 0 and 1. `b` and `c` have one sink each and
    /// get none (their stem fault is the same fault).
    #[test]
    fn fanout_branches_listed() {
        let t = atpg(&hand("a&b | a&c"));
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

    /// Fault names follow §4.9 (`a/0`, `out/1`, `c0.A/1`), and the whole
    /// list, in order, pins the fault-list order the render and `--break
    /// stuck` rely on: stems in net order, then branches, `/0` before `/1`.
    #[test]
    fn fault_names_format() {
        let n = hand("a&b | a&c");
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
        let n = hand("a&b | a&c");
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
        let n = hand("a & (a | b)");
        let t = atpg(&n);
        let redundant = t.redundant.iter().map(|&i| &t.faults[i]);
        assert_eq!(names(&n, redundant), ["b/0", "b/1", "n3/0", "c1.A/1"]);
        assert_eq!(coverage(&t), (10, 14));
    }

    /// `a | ~a` is 1 on every row, so 6 of its 10 faults can never show:
    /// exactly the example redundant line of BUILD.md §4.10, in its order.
    /// The 4 left are the ones that pull the output to 0 somewhere.
    #[test]
    fn tautology_note() {
        let n = hand("a | ~a");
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
            assert_eq!(coverage(&t), (caught, t.faults.len()));
            assert_eq!(caught + t.redundant.len(), t.faults.len());
            assert!(t.redundant.iter().all(|&i| t.detect[i] == 0));
        }
    }

    /// Oracle 4 of BUILD.md §6.2: the scalar simulator, one row at a time
    /// through `GateKind::eval`, must find exactly the detect set the
    /// bit-parallel simulator found, for every fault (stems and branches) of
    /// every fixture, every hand-built netlist and 300 random netlists.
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

    /// More than 4 inputs is more rows than a `u16` holds, so `atpg`
    /// refuses with a clear message instead of answering wrongly.
    #[test]
    #[should_panic(expected = "at most 4 inputs")]
    fn atpg_refuses_more_than_four_inputs() {
        let n = netlist("a b c d e", "ND2 0 1, ND2 2 3, NR2 5 6, NR2 7 4", "out 8");
        let _ = atpg(&n);
    }
}
