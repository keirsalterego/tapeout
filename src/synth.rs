//! Synthesis: turning a formula into a netlist of real gates.
//!
//! # What synthesis means here
//!
//! A formula like `(a&b)|~c` describes *what* to compute. A chip needs to know
//! *which gates* compute it and *how they are wired*. That second description
//! is a **netlist**: a list of gates, each reading some wires and driving one,
//! where a wire is called a **net**. Turning the first description into the
//! second is synthesis.
//!
//! Real chips are built from a small library of **standard cells**, pre-drawn
//! gates every chip on a process can reuse. I use four, the cheapest ones in
//! CMOS:
//!
//! | Kind | Label | Function | Transistors |
//! |---|---|---|---|
//! | [`GateKind::Inv`] | `INV` | NOT a | 2 |
//! | [`GateKind::Nand2`] | `ND2` | NOT (a AND b) | 4 |
//! | [`GateKind::Nor2`] | `NR2` | NOT (a OR b) | 4 |
//! | [`GateKind::Xor2`] | `XR2` | a XOR b | 12 in a common static design |
//!
//! There is no AND or OR cell, and that's no accident. In CMOS the natural
//! gates invert: a NAND is four transistors, while an AND is a NAND followed
//! by an inverter, six transistors and one gate delay more. So good synthesis
//! thinks in inverted logic: `a & b` is cheapest as `NOR(~a, ~b)` when the
//! inverted inputs are already around, or as `NAND` when the next gate wants
//! the inverted value anyway. Choosing well is the job of the dual-polarity
//! dynamic program in this module (spec: BUILD.md §4.3).
//!
//! # The netlist this module hands on
//!
//! [`Netlist`] is the contract between synthesis and everything after it:
//! placement, routing, and above all LVS, which rebuilds a netlist from the
//! drawn layout and compares it with this one. The invariants:
//!
//! - Nets are numbered `0..net_count`. The inputs come first (`0..n_inputs`,
//!   in sorted name order), then one net per gate output, in the order the
//!   gates are emitted. So the hero's first NAND drives net `n3`, after the
//!   inputs `a`, `b` and `c`.
//! - Gates are in topological order: every gate reads only inputs and nets
//!   driven by earlier gates. Simulation is then one pass, front to back.
//! - Every gate has exactly as many inputs as its kind takes (1 for `INV`,
//!   2 for the rest).
//! - Each output names the net that drives it. With one output and no name in
//!   the formula, the output is called `out`.
//!
//! Nothing outside the parser assumes there is only one output: the full
//! adder has two.

/// The most gates a design may synthesise to, over all its outputs together.
///
/// Eight cells keep the drawn chip small enough to read in a terminal, and
/// they bound everything after synthesis: the die size, the number of nets,
/// the work every check does. They also give each output a bit in the `u8`
/// that `simulate` returns, because every output I accept needs at least
/// one gate of its own, so a ninth output can only arrive with a ninth gate.
///
/// The limit counts the gates synthesis actually emits, after folding and
/// after the dynamic program has picked the cheapest form, so a formula that
/// looks big but simplifies is fine.
pub const MAX_GATES: usize = 8;

/// The identity of one net (one electrical wire) in a [`Netlist`].
///
/// A newtype rather than a bare `usize`, so a net id can't be mixed up with a
/// gate index, a cell index or a grid coordinate (all `usize` in this crate).
/// The number is the net's position in the numbering described in the module
/// docs: inputs first, then gate outputs in emission order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NetId(pub usize);

/// The four kinds of standard cell tapeout builds with.
///
/// The order of the variants is also the tie-break order synthesis uses when
/// two choices cost the same number of gates (NAND, then NOR, then XOR, then
/// INV; spec §4.3), so it is part of the deterministic output, not decoration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GateKind {
    /// An inverter: one input, output `NOT a`.
    Inv,
    /// A two-input NAND: output `NOT (a AND b)`.
    Nand2,
    /// A two-input NOR: output `NOT (a OR b)`.
    Nor2,
    /// A two-input XOR: output `a XOR b`.
    Xor2,
}

impl GateKind {
    /// The three-letter cell name drawn in the middle of each cell and used in
    /// messages: `INV`, `ND2`, `NR2`, `XR2`. These follow the usual standard
    /// cell naming (function, then input count), shortened to fit in a cell
    /// drawn 5 tiles wide.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Inv => "INV",
            Self::Nand2 => "ND2",
            Self::Nor2 => "NR2",
            Self::Xor2 => "XR2",
        }
    }

    /// How many inputs a gate of this kind reads: 1 for `INV`, 2 otherwise.
    #[must_use]
    pub fn arity(self) -> usize {
        match self {
            Self::Inv => 1,
            Self::Nand2 | Self::Nor2 | Self::Xor2 => 2,
        }
    }

    /// Evaluates the gate on its input bits.
    ///
    /// The inputs are passed as the `inputs` slice of a [`Gate`], already
    /// turned into values. For `INV` only `inputs[0]` is read; for the
    /// two-input kinds, `inputs[0]` and `inputs[1]`. A missing input reads as
    /// `false`. That can't happen for a netlist that keeps the arity
    /// invariant, and a fixed answer beats a panic in a checker that exists to
    /// examine possibly broken netlists.
    #[must_use]
    pub fn eval(self, inputs: &[bool]) -> bool {
        let a = inputs.first().copied().unwrap_or(false);
        let b = inputs.get(1).copied().unwrap_or(false);
        match self {
            Self::Inv => !a,
            Self::Nand2 => !(a && b),
            Self::Nor2 => !(a || b),
            Self::Xor2 => a ^ b,
        }
    }
}

/// One gate instance in a netlist: its kind, the nets it reads, and the net
/// it drives.
///
/// Invariant: `inputs.len() == kind.arity()`, and every input net is either a
/// primary input or the output of a gate earlier in [`Netlist::gates`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gate {
    /// Which standard cell this gate is.
    pub kind: GateKind,
    /// The nets on the gate's input pins, in pin order (A, then B).
    pub inputs: Vec<NetId>,
    /// The net the gate's output pin (Y) drives.
    pub output: NetId,
}

/// A gate-level circuit: named inputs, named outputs, and the gates between
/// them. See the module docs for the numbering and ordering invariants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Netlist {
    /// The primary inputs, in sorted name order, with nets `0..inputs.len()`.
    /// Only inputs that survive constant folding appear here, so `a & 0 | b`
    /// has no `a`.
    pub inputs: Vec<(String, NetId)>,
    /// The outputs, in the order the formula defines them, each with the net
    /// that drives it.
    pub outputs: Vec<(String, NetId)>,
    /// The gates, in topological (emission) order.
    pub gates: Vec<Gate>,
    /// The number of nets: `inputs.len() + gates.len()`, since every gate
    /// drives exactly one new net.
    pub net_count: usize,
}

impl Netlist {
    // ANCHOR: net_name
    /// The name a person reads for a net in every message: DRC, LVS and the
    /// factory test all print nets this way (spec §4.7).
    ///
    /// - an input net is called by the input's name (`a`);
    /// - a net that drives an output is called by the output's name (`out`,
    ///   `co`);
    /// - every other net is `n` plus its number (`n3`), the internal wires
    ///   between gates, which have no name in the formula.
    ///
    /// An input can never also drive an output: synthesis rejects a formula
    /// whose output is just an input wire. So the order of the first two
    /// checks only matters for broken netlists, and there the input name wins.
    ///
    /// This is a linear scan over at most 4 inputs and 8 outputs, so a lookup
    /// table would cost more than it saves.
    #[must_use]
    pub fn net_name(&self, net: NetId) -> String {
        self.inputs
            .iter()
            .chain(&self.outputs)
            .find(|(_, id)| *id == net)
            .map_or_else(|| format!("n{}", net.0), |(name, _)| name.clone())
    }
    // ANCHOR_END: net_name
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each cell computes its textbook truth table, on all input
    /// combinations. Every simulation in tapeout (synthesis checks, LVS, fault
    /// simulation) bottoms out in `GateKind::eval`, so this is the root of
    /// trust for all of them.
    #[test]
    fn gate_kinds_compute_their_truth_tables() {
        for a in [false, true] {
            assert_eq!(GateKind::Inv.eval(&[a]), !a);
            for b in [false, true] {
                assert_eq!(GateKind::Nand2.eval(&[a, b]), !(a && b));
                assert_eq!(GateKind::Nor2.eval(&[a, b]), !(a || b));
                assert_eq!(GateKind::Xor2.eval(&[a, b]), a != b);
            }
        }
    }

    /// Net names follow the spec's three cases: input names, output names,
    /// and `n<id>` for the internal wires. The netlist is the hero's,
    /// `(a&b)|~c` = ND2(ND2(a, b), c), built by hand.
    #[test]
    fn net_names_follow_the_three_cases() {
        let hero = Netlist {
            inputs: vec![
                ("a".into(), NetId(0)),
                ("b".into(), NetId(1)),
                ("c".into(), NetId(2)),
            ],
            outputs: vec![("out".into(), NetId(4))],
            gates: vec![
                Gate {
                    kind: GateKind::Nand2,
                    inputs: vec![NetId(0), NetId(1)],
                    output: NetId(3),
                },
                Gate {
                    kind: GateKind::Nand2,
                    inputs: vec![NetId(3), NetId(2)],
                    output: NetId(4),
                },
            ],
            net_count: 5,
        };
        let names: Vec<_> = (0..5).map(|i| hero.net_name(NetId(i))).collect();
        assert_eq!(names, ["a", "b", "c", "n3", "out"]);
    }

    /// Labels and arities match the cell names used in the drawing, the key
    /// line and every message.
    #[test]
    fn gate_labels_and_arity() {
        let kinds = [
            GateKind::Inv,
            GateKind::Nand2,
            GateKind::Nor2,
            GateKind::Xor2,
        ];
        let labels: Vec<_> = kinds.iter().map(|k| k.label()).collect();
        assert_eq!(labels, ["INV", "ND2", "NR2", "XR2"]);
        let arities: Vec<_> = kinds.iter().map(|k| k.arity()).collect();
        assert_eq!(arities, [1, 2, 2, 2]);
    }
}
