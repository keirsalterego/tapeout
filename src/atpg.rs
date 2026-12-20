//! ATPG: the factory test, and the proof that it is the smallest one.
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
//! `--break stuck` picks the first one that fits.
//!
//! Faults are named the way a person reads the drawing: a stem by its net
//! ([`Netlist::net_name`]: `a/0`, `n3/1`, `out/0`), a branch by its cell and
//! pin (`c1.A/0` is pin A of cell 1 stuck at 0; cell `i` is gate `i`).
//!
//! The limits bound the list. At most 4 inputs and 8 gates make at most 12
//! nets, so 24 stem faults, and at most 16 gate input pins, so 32 branch
//! faults: 56 faults in all.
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
//! of two such words is `!(x & y)`, and those two machine instructions
//! compute the gate on all 16 rows. This is parallel-pattern simulation, the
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
//! set for every fault, and `--break stuck` uses it to show one faulty chip
//! failing its tests.
//!
//! # The smallest test set, exactly
//!
//! With every detect set known, choosing the tests is a puzzle about rows.
//! Each row catches some set of faults, and I want the fewest rows that
//! together catch every fault that can be caught. That is **set cover**, one
//! of the classic NP-hard problems: nobody knows a fast method for large
//! instances, so ATPG tools for production chips shrink their test sets with
//! heuristics (test compaction) and don't claim the result is the smallest.
//!
//! Here the instance is tiny. There are at most 16 rows, so at most 2^16 =
//! 65,536 sets of rows, and I check every one. Each row's caught faults go
//! in a `u64`, one bit per fault (56 at most), and a dynamic program fills in
//! what every set of rows catches, one table entry per set, written as a
//! bitmask `m` of rows:
//!
//! ```text
//! cov[0] = no faults
//! cov[m] = cov[m without its lowest row] | row_cov[lowest row of m]
//! ```
//!
//! Each entry is one OR with an entry already filled in, because clearing
//! the lowest set bit (`m & (m - 1)`) always gives a smaller number. The
//! table is at most 65,536 `u64`s, 512 KiB, built once per call. Then I take
//! the mask with the fewest rows whose entry holds every catchable fault,
//! and among those the smallest mask, so the answer is the same on every run
//! and every machine. Every candidate was looked at, so the test set is the
//! smallest there is, not a good guess.
//!
//! # How I know it is right
//!
//! These numbers are the project's headline claim, so each step has a check
//! written apart from it:
//!
//! - the scalar [`simulate_with_fault`] against the bit-parallel detect sets,
//!   on every fault and every row;
//! - a naive loop over every set of k − 1 rows, without the table, that must
//!   find none catching everything. Adding a row never uncovers a fault, so
//!   if no k − 1 rows suffice, no smaller set does either;
//! - results from outside this project. Testing textbooks (Abramovici,
//!   Breuer and Friedman, *Digital Systems Testing and Testable Design*, for
//!   one) give the tests for small gates: a 2-input NAND needs exactly 01,
//!   10 and 11, and an n-input AND or OR needs exactly n + 1. The checkpoint
//!   theorem says that in a circuit without fan-out, the tests for the input
//!   faults catch every fault. Synthesis builds `a&b&c&d` from several gates
//!   but with no fan-out, so n + 1 must hold there too, and it does.
//!
//! # Where it sits
//!
//! ATPG is the last check in the pipeline, after LVS and before render.
//! [`atpg`] reads the netlist LVS rebuilt from the layout and hands on an
//! [`Atpg`]: render prints the tests line, the redundant faults and the
//! verdict line from it, and `tapeout verify` checks it again.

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
/// one, the faults no row can catch, and the smallest set of rows that
/// catches all the rest.
///
/// `detect` is parallel to the fault list, and `redundant` holds indices
/// into it: `detect[i]` and an index `i` in `redundant` both mean
/// `faults[i]`.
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
    /// The factory test: the fewest rows that together catch every
    /// catchable fault, the smallest bitmask among sets of that size, listed
    /// in ascending row order. The tests line prints each row with
    /// `inputs[0]` leftmost, so the hero's rows 0, 5, 6 and 7 print as `000
    /// 101 011 111`.
    pub tests: Vec<u32>,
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

/// Builds the factory test for a netlist: the fault list, every fault's
/// detect set from the bit-parallel simulator, and the smallest test set.
///
/// `n` is meant to be the netlist LVS extracted from the layout, so that the
/// test is for the chip as drawn. The cost is one simulation of at most 8
/// gates per fault, at most 57 runs (56 faults and the good circuit), then
/// the exhaustive search over at most 2^16 sets of rows.
///
/// # Panics
///
/// If `n` has more than 4 inputs or more than 64 faults. The words hold 16
/// rows and the coverage sets 64 faults; parsing and synthesis never build
/// such a netlist (at most 4 inputs and 8 gates, so 56 faults), so this is a
/// bug in the caller, and I'd rather stop than answer wrongly.
///
/// # Examples
///
/// The hero, `(a&b)|~c`: 10 faults, all catchable, by the rows printed as
/// `000 101 011 111`.
///
/// ```
/// use tapeout::atpg::{atpg, coverage};
///
/// let n = tapeout::synth::synth(&tapeout::parse::parse("(a&b)|~c")?)?;
/// let t = atpg(&n);
/// assert_eq!(coverage(&t), (10, 10));
/// assert_eq!(t.tests, [0, 5, 6, 7]);
/// assert_eq!(t.faults[6].name(&n), "n3/0");
/// # Ok::<(), tapeout::error::Error>(())
/// ```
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
    let rows = 1 << n.inputs.len();
    let real_rows = u32::MAX >> (32 - rows);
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
    let tests = minimum_tests(&detect, rows);
    Atpg {
        faults,
        detect,
        redundant,
        tests,
    }
}

// ANCHOR: minimum_tests
/// The smallest set of rows that catches every catchable fault, in
/// ascending row order: the fewest rows, then the smallest bitmask (module
/// docs).
///
/// `detect` holds each fault's detect set, and `rows` is how many rows the
/// truth table has, at most 16. The cost is one table entry per set of rows,
/// one OR each, then one pass to pick the best: 65,536 steps and 512 KiB at
/// 4 inputs, 256 steps at 3.
fn minimum_tests(detect: &[u32], rows: usize) -> Vec<u32> {
    // Turn the detect sets around: bit i of row_cov[r] is set when row r
    // catches fault i. Redundant faults set no bit anywhere, so `need` is
    // exactly the catchable faults.
    let mut row_cov = vec![0u64; rows];
    for (i, caught_by) in detect.iter().enumerate() {
        for (r, cov) in row_cov.iter_mut().enumerate() {
            *cov |= u64::from(caught_by >> r & 1) << i;
        }
    }
    let need = row_cov.iter().fold(0, |all, cov| all | cov);
    let mut cov = vec![0u64; 1 << rows];
    for m in 1..cov.len() {
        cov[m] = cov[m & (m - 1)] | row_cov[m.trailing_zeros() as usize];
    }
    // `min_by_key` keeps the first of equal keys and the masks come in
    // ascending order, so a tie in size goes to the smallest mask. The mask
    // of every row always covers `need`, so the search can't come back
    // empty; the fallback, every bit set and so every row, only spares an
    // unwrap.
    let best = (0..cov.len())
        .filter(|&m| cov[m] == need)
        .min_by_key(|m| m.count_ones())
        .unwrap_or(usize::MAX);
    (0u32..)
        .take(rows)
        .filter(|&r| best >> r & 1 == 1)
        .collect()
}
// ANCHOR_END: minimum_tests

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
        // The rows' bits are distinct, so their sum sets each one.
        word[net.0] = stem(net, rows.map(|row| 1 << row).sum());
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
/// fault exactly when this differs from [`simulate`] on that row. I wrote it
/// apart from the bit-parallel simulator on purpose: `bool`s instead of
/// words, one row instead of sixteen, [`GateKind::eval`] instead of word
/// operators. Only the rule for where a fault goes is shared, because that
/// rule is the definition; the hand-worked tests pin it down separately.
///
/// Like [`simulate`], it reports at most 8 outputs, the most the limits
/// allow.
///
/// [`simulate`]: crate::synth::simulate
///
/// # Examples
///
/// The hero's first NAND stuck at 0 (`n3/0`) makes the output 1 on every
/// row. On row 5 (a=1 b=0 c=1) the formula gives 0, so that row catches it.
///
/// ```
/// use tapeout::atpg::{Fault, FaultSite, simulate_with_fault};
/// use tapeout::synth::{NetId, simulate, synth};
///
/// let n = synth(&tapeout::parse::parse("(a&b)|~c")?)?;
/// let n3_stuck_at_0 = Fault { site: FaultSite::Stem(NetId(3)), stuck_at: false };
/// assert_eq!(simulate(&n, 5), 0);
/// assert_eq!(simulate_with_fault(&n, &n3_stuck_at_0, 5), 1);
/// # Ok::<(), tapeout::error::Error>(())
/// ```
#[must_use]
pub fn simulate_with_fault(n: &Netlist, fault: &Fault, row: u32) -> u8 {
    let stem = |net: NetId, value: bool| match *fault {
        Fault {
            site: FaultSite::Stem(at),
            stuck_at,
        } if at == net => stuck_at,
        _ => value,
    };
    let mut value = vec![false; n.net_count];
    for (i, &(_, net)) in n.inputs.iter().enumerate() {
        value[net.0] = stem(net, row >> i & 1 == 1);
    }
    for (g, gate) in n.gates.iter().enumerate() {
        let pin = |p: usize| match *fault {
            Fault {
                site: FaultSite::Branch { gate: fg, pin: fp },
                stuck_at,
            } if (fg, fp) == (g, p) => stuck_at,
            _ => gate.inputs.get(p).is_some_and(|net| value[net.0]),
        };
        value[gate.output.0] = stem(gate.output, gate.kind.eval(&[pin(0), pin(1)]));
    }
    // `take`, as in `simulate`: a `u8` has eight bits, so the shift can't
    // overflow, and no output is dropped because there are at most eight.
    debug_assert!(n.outputs.len() <= crate::synth::MAX_GATES);
    let outputs = n.outputs.iter().enumerate().take(u8::BITS as usize);
    outputs
        .filter(|(_, (_, net))| value[net.0])
        .map(|(k, _)| 1 << k)
        .sum()
}

#[cfg(test)]
mod tests {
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
}
