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
//! The limits bound the list. At most 4 inputs and 15 gates make at most 19
//! nets, so 38 stem faults, and at most 30 gate input pins, so 60 branch
//! faults: 98 faults in all.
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
//! in a `u128`, one bit per fault (98 at most), and a dynamic program fills in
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
//! table is at most 65,536 `u128`s, 1 MiB, built once per call. Then I take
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
/// test is for the chip as drawn. The cost is one simulation of at most 15
/// gates per fault, at most 99 runs (98 faults and the good circuit), then
/// the exhaustive search over at most 2^16 sets of rows.
///
/// # Panics
///
/// If `n` has more than 4 inputs or more than 128 faults. The words hold 16
/// rows and the coverage sets 128 faults; parsing and synthesis never build
/// such a netlist (at most 4 inputs and 15 gates, so 98 faults), so this is a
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
        n.inputs.len() <= 4 && faults.len() <= 128,
        "atpg handles at most 4 inputs and 128 faults, got {} and {}",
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
/// one OR each, then one pass to pick the best: 65,536 steps and 1 MiB at
/// 4 inputs, 256 steps at 3.
fn minimum_tests(detect: &[u32], rows: usize) -> Vec<u32> {
    // Turn the detect sets around: bit i of row_cov[r] is set when row r
    // catches fault i. Redundant faults set no bit anywhere, so `need` is
    // exactly the catchable faults.
    let mut row_cov = vec![0u128; rows];
    for (i, caught_by) in detect.iter().enumerate() {
        for (r, cov) in row_cov.iter_mut().enumerate() {
            *cov |= u128::from(caught_by >> r & 1) << i;
        }
    }
    let need = row_cov.iter().fold(0, |all, cov| all | cov);
    let mut cov = vec![0u128; 1 << rows];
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
/// it runs: one pass, at most 15 gates.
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
/// Like [`simulate`], it reports at most 15 outputs, the most the limits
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
pub fn simulate_with_fault(n: &Netlist, fault: &Fault, row: u32) -> u16 {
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
    // `take`, as in `simulate`: a `u16` has sixteen bits, so the shift can't
    // overflow, and no output is dropped because there are at most fifteen.
    debug_assert!(n.outputs.len() <= crate::synth::MAX_GATES);
    let outputs = n.outputs.iter().enumerate().take(u16::BITS as usize);
    outputs
        .filter(|(_, (_, net))| value[net.0])
        .map(|(k, _)| 1 << k)
        .sum()
}

#[cfg(test)]
mod tests;
