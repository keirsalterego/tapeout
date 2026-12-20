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
//! Production chips are built from a small library of **standard cells**,
//! pre-drawn gates every chip on a process can reuse. I use four, the
//! cheapest ones in CMOS:
//!
//! | Kind | Label | Function | Transistors |
//! |---|---|---|---|
//! | [`GateKind::Inv`] | `INV` | NOT a | 2 |
//! | [`GateKind::Nand2`] | `ND2` | NOT (a AND b) | 4 |
//! | [`GateKind::Nor2`] | `NR2` | NOT (a OR b) | 4 |
//! | [`GateKind::Xor2`] | `XR2` | a XOR b | 12 in a common static design |
//!
//! # Why every cheap gate inverts
//!
//! CMOS (complementary metal-oxide-semiconductor, the way nearly every
//! digital chip is built) makes each gate from two networks of transistors
//! used as switches. The pull-down network is made of NMOS transistors,
//! which conduct when their input is 1, and it connects the output to ground
//! (0). The pull-up network is made of PMOS transistors, which conduct when
//! their input is 0, and it connects the output to the supply (1). For every
//! combination of inputs exactly one of the two networks conducts, so the
//! output is always driven to a clean 0 or 1.
//!
//! An inverter is the smallest case: one PMOS above, one NMOS below, the
//! input on both. Input 1 turns the NMOS on and the PMOS off, so the output
//! falls to 0. A NAND puts two NMOS in series below (both inputs must be 1 to
//! pull the output down) and two PMOS in parallel above; a NOR is the mirror
//! image. The pictures are on <https://en.wikipedia.org/wiki/CMOS>.
//!
//! Here is what that means for synthesis. Raising an input can only turn an
//! NMOS on or a PMOS off, so within one stage it can only pull the output
//! down: every single-stage CMOS gate computes a function that falls, or
//! stays put, when an input rises. NOT, NAND and NOR are such functions. AND
//! and OR rise with their inputs, so they take two stages: an AND cell is a
//! NAND followed by an inverter, six transistors instead of four and one gate
//! delay slower. XOR goes both ways (whether raising `a` raises the output
//! depends on `b`), so an XOR cell makes both polarities of its inputs inside
//! itself, which is why it's the largest of the four.
//!
//! So my library has no AND or OR cell, and synthesis has to think in
//! inverted logic.
//!
//! # Where this sits
//!
//! Synthesis is the second stage of the pipeline. [`synth`] takes the parser's
//! [`Design`] and hands on a [`Netlist`]. Placement gives each gate a spot on
//! the die, routing draws its nets, and the layout checks compare the drawing
//! against this netlist, so it has to be exactly right. [`simulate`] runs a
//! netlist on one row of its truth table; the tests here compare it with the
//! formula on every row.
//!
//! # Step 1: fold the constants away
//!
//! A formula may hold the constants `0` and `1`, but my chip has no wire that
//! carries one: the library has no tie cell (a cell that holds a wire at 0 or
//! 1), and an input pin carries a signal, not a fixed value. So before I
//! choose any gate I fold constants away with identities every programmer
//! knows (`x & 0 = 0`, `x | 0 = x`, `x ^ 1 = ~x`, and the rest listed on
//! `fold`), and I remove double negations, `~~x = x`, in the same pass.
//! What's left is either a single constant, or a tree with no constant in it:
//! every leaf is an input.
//!
//! Folding first has three consequences worth knowing:
//!
//! - An input can disappear. `a & 0 | b & c` doesn't depend on `a`, and its
//!   netlist lists only `b` and `c`. Anything that compares the chip with the
//!   formula must walk every row of the formula's own inputs and project each
//!   one onto the chip's ([`project_row`]). Walking the chip's inputs instead
//!   would never set an input synthesis wrongly dropped, and the two sides
//!   would agree on a broken chip (see [`eval`](crate::parse::eval)).
//! - An output can turn out to be a constant (`a & 0`) or just an input
//!   (`~~a`, `a & 1`). A chip for either would have no gate on it, so
//!   [`synth`] refuses both with an error that says what the formula became.
//!   Removing `~~` here is what makes that work: without it, `~~a` would
//!   reach the gate picker, cost nothing, and come out as a netlist whose
//!   output pin is its input pin.
//! - Folding only knows about constants. `a | ~a` is always 1, but no rule
//!   above sees that, so it becomes two real gates. Tautology detection is
//!   out of scope.
//!
//! # Step 2: pick the gates with a dual-polarity dynamic program
//!
//! Every node of the formula tree can be built in two **polarities**:
//! positive, a wire carrying the node's own value, or negative, a wire
//! carrying its complement. Inverting cells make negative polarity the cheap
//! one for AND and OR: one NAND over `a` and `b` gives `~(a&b)`. De Morgan's
//! laws (<https://en.wikipedia.org/wiki/De_Morgan%27s_laws>) build the
//! positive one from the complements: `a & b = ~(~a | ~b) = NOR(~a, ~b)`.
//!
//! So for each node I want two numbers: how many gates it takes to get its
//! value onto a wire (pos), and how many to get its complement (neg). A
//! node's two numbers depend only on its children's two numbers, so one pass
//! from the leaves up computes them all. That's a dynamic program, and it's
//! the function `plan` below:
//!
//! | Node | pos | neg |
//! |---|---|---|
//! | input `a` | 0 (the wire) | 1 (INV) |
//! | `~x` | x.neg | x.pos |
//! | `x & y` | 1 + x.neg + y.neg (NOR of the complements) | 1 + x.pos + y.pos (NAND) |
//! | `x \| y` | 1 + x.neg + y.neg (NAND of the complements) | 1 + x.pos + y.pos (NOR) |
//! | `x ^ y` | 1 + min(x.pos + y.pos, x.neg + y.neg) | 1 + min(x.pos + y.neg, x.neg + y.pos) |
//!
//! A NOT costs nothing by itself: it only swaps which polarity its operand
//! has to deliver. XOR has two ways to make each polarity, because inverting
//! both inputs of an XOR leaves its output alone, and inverting one flips it.
//! Last, every operator node has a fallback: build the other polarity and add
//! one INV. So `pos = min(pos, neg + 1)` and `neg = min(neg, pos + 1)`, both
//! from the direct costs in the table.
//!
//! ## The hero, worked by hand
//!
//! For `(a&b)|~c`, from the leaves up:
//!
//! ```text
//! node        pos  neg   how
//! a, b, c      0    1    pos: the input wire        neg: INV(input)
//! a&b          2    1    pos: INV(NAND(a, b)),      neg: NAND(a, b)
//!                             beating NOR(~a, ~b) = 3
//! ~c           1    0    c's two costs, swapped
//! (a&b)|~c     2    3    pos: NAND(neg of a&b,      neg: INV over pos,
//!                             neg of ~c) = 1+1+0         beating NOR = 1+2+1
//! ```
//!
//! Then I read the choices back from the top. The output pin wants the
//! formula's own value, so the root is built in positive polarity: a NAND
//! over the complements of `a&b` and `~c`. The complement of `a&b` is its
//! neg, NAND(a, b). The complement of `~c` is `c` itself, no gate. The result
//! is NAND(NAND(a, b), c): two gates. Mapping each operator to its own cell
//! (AND as NAND+INV, OR as NOR+INV, NOT as INV) would take five.
//!
//! Within its rules (each operator becomes one gate that computes it in
//! either polarity, with inverters added where they pay), the DP finds the
//! fewest gates for the tree it's given. It never rewrites the tree, so
//! `a&(a|b)`, which equals `a`, still costs 3.
//!
//! ## Emitting the gates
//!
//! The function `emit` walks each root's tree from the top down, builds each
//! node the way the plan chose for the polarity its parent asked for, and
//! pushes a gate only after the gates of its operands (post-order, left
//! operand first). Outputs go in source order. A gate's output net is the
//! next free number, so net ids follow emission order: in the hero, the
//! inputs `a b c` are nets 0 to 2, the first NAND drives net 3 (`n3`) and
//! the second net 4, which messages call `out` because it drives the output.
//!
//! ## Ties
//!
//! When two choices cost the same, my rules fix the winner, so a formula
//! always gives the same gates and the same drawing on every machine. A
//! direct gate beats the INV fallback. A positive XOR keeps both operands
//! as written. A negative XOR inverts the right operand. `~(a^b)` costs 2
//! three ways, and comes out as INV(b), then XR2(a, INV(b)). Each node and
//! polarity has exactly one kind of direct gate, so a tie is never between
//! two gate kinds: it is a direct gate against the INV fallback, or one XOR
//! form against the other. All of the rules come down to argument order in
//! one small function, `cheaper`.
//!
//! # No sharing
//!
//! In `~a&b | ~a&c` the subformula `~a` appears twice, and I emit INV(a)
//! twice. One shared inverter would save a gate. I don't share, on purpose
//! (common-subexpression elimination, CSE, is a non-goal):
//!
//! - The DP is exact because the formula is a tree: a node's cost is its own
//!   gate plus its children's costs, and no two subtrees compete for a gate.
//!   Once one gate may feed two places, the best choice at a node depends on
//!   choices elsewhere, and covering a graph with shared nodes optimally is
//!   NP-hard in general. Classic technology mappers, from Kurt Keutzer's
//!   DAGON (1987) on, cut the graph into trees and map each tree with a
//!   dynamic program like this one.
//! - The cost the DP computes for a root is exactly the number of gates I
//!   emit for it, so the 8-gate limit is checked against the true size.
//! - Every gate output drives exactly one place, its parent gate or an output
//!   pin; only inputs fan out. A formula that uses each input once therefore
//!   becomes a fanout-free circuit, the simplest kind to test.
//!
//! Outputs don't share either: each is synthesised on its own, over the same
//! input nets.
//!
//! # What synthesis refuses
//!
//! Three errors, all the user's to fix (exit 1), in this order: an output
//! that folds to a constant ([`Error::Constant`]) or to a bare input
//! ([`Error::JustWire`]), reported for the first such output in source order;
//! then a design that needs more than [`MAX_GATES`] gates in total
//! ([`Error::TooLarge`]).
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
//! - Each output names the net that drives it, and that net is a gate's
//!   output, never an input, and never another output's. With one output and
//!   no name in the formula, the output is called `out`.
//!
//! No stage assumes there is only one output: the full adder has two.

use crate::error::Error;
use crate::parse::{DEFAULT_OUTPUT, Design, Expr, bit, vars};
use std::collections::BTreeSet;

/// The most gates a design may synthesise to, over all its outputs together.
///
/// Eight cells keep the drawn chip small enough to read in a terminal, and
/// they bound everything after synthesis: the die size, the number of nets,
/// the work every check does. They also give each output a bit in the `u8`
/// that [`simulate`] returns, because every output I accept needs at least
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
/// The order of the variants decides nothing: no code compares two kinds.
/// When two choices cost the same, the winner comes from argument order in
/// `cheaper`, as the module doc explains.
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
    /// Only inputs that survive constant folding appear here, so `a & 0 | b &
    /// c` has no `a`.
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
    /// factory test all print nets this way.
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

// ANCHOR: synth
/// Synthesises a design into a netlist of INV, NAND, NOR and XOR gates.
///
/// This runs the two steps from the module docs on each output in turn:
/// fold the constants away, then let the dual-polarity dynamic program pick
/// the cheapest gates and emit them. All outputs share one set of input nets
/// and one gate list, but nothing else (no sharing, see the module docs), so
/// the gate count is the sum of what each output costs on its own.
///
/// The order of the checks decides which error a bad design gets. Outputs
/// are folded in source order, and the first one that folds to a constant or
/// to a bare input is reported. Only when every output has a gate to build do
/// I emit the gates and compare the total with [`MAX_GATES`].
///
/// Cost: folding and planning are linear in the size of the formula, and
/// emission re-plans each subtree it visits (see `emit`), so the whole call
/// is at worst quadratic in the formula's size, which is at most 256 bytes.
///
/// # Errors
///
/// - [`Error::Constant`] if an output folds to 0 or 1.
/// - [`Error::JustWire`] if an output folds to a bare input, or was one.
/// - [`Error::TooLarge`] if the outputs need more than [`MAX_GATES`] gates
///   together.
///
/// The output's name is in the first two errors whenever the user gave one
/// (several outputs, or one written `y = …`), so the message can say which
/// output is at fault; a lone output called `out`, typed or default, goes
/// unnamed. A wire error also says whether the wire was typed as more than
/// the bare name (`(a)`, `y = a`), which can't be the shell's doing.
///
/// # Examples
///
/// ```
/// use tapeout::{parse::parse, synth::{GateKind, synth}};
///
/// // The hero: NAND(NAND(a, b), c), two gates.
/// let n = synth(&parse("(a&b)|~c")?)?;
/// let kinds: Vec<_> = n.gates.iter().map(|g| g.kind).collect();
/// assert_eq!(kinds, [GateKind::Nand2, GateKind::Nand2]);
/// # Ok::<(), tapeout::error::Error>(())
/// ```
pub fn synth(d: &Design) -> Result<Netlist, Error> {
    let named = d.outputs.len() > 1;
    let mut roots = Vec::with_capacity(d.outputs.len());
    let mut names = BTreeSet::new();
    for (name, e) in &d.outputs {
        // I name the output in the error whenever the user did: with
        // several outputs, and with one they called `y`. Only the default
        // `out` stays unnamed.
        let output = (named || name != DEFAULT_OUTPUT).then(|| name.clone());
        match fold(e) {
            Expr::Const(value) => {
                let simplified = !matches!(e, Expr::Const(_));
                return Err(Error::Constant {
                    output,
                    value,
                    simplified,
                });
            }
            Expr::Var(input) => {
                // Three cases. A formula that folded down to the wire is told
                // what it became. A bare name typed as more than the name
                // (`(a)`, `y = a`) was quoted, so it's asked for a gate. The
                // text `a` alone gets the shell-quoting hint, unless the name
                // is `verify` (see `Error::synth_hint`).
                return Err(Error::JustWire {
                    output,
                    input,
                    simplified: !matches!(e, Expr::Var(_)),
                    quoted: !d.bare_name,
                });
            }
            root => {
                names.extend(vars(&root));
                roots.push((name, root));
            }
        }
    }
    // A BTreeSet sorts as it collects, so the inputs come out in byte order,
    // the same order `Design::inputs` uses, and they number the nets.
    let inputs: Vec<String> = names.into_iter().collect();
    let mut gates = Vec::new();
    let mut outputs = Vec::with_capacity(roots.len());
    for (name, root) in &roots {
        // Every root starts in positive polarity: the output pin carries the
        // formula's own value, not its complement.
        outputs.push(((*name).clone(), emit(root, false, &inputs, &mut gates)));
    }
    if gates.len() > MAX_GATES {
        return Err(Error::TooLarge { gates: gates.len() });
    }
    let net_count = inputs.len() + gates.len();
    let inputs = inputs
        .into_iter()
        .enumerate()
        .map(|(i, name)| (name, NetId(i)))
        .collect();
    Ok(Netlist {
        inputs,
        outputs,
        gates,
        net_count,
    })
}
// ANCHOR_END: synth

// ANCHOR: fold
/// Folds the constants out of a formula, bottom up, and removes every double
/// NOT.
///
/// The rules, with the constant on either side of a binary operator:
///
/// | Formula | Folds to |
/// |---|---|
/// | `x & 0` | `0` |
/// | `x & 1` | `x` |
/// | `x \| 1` | `1` |
/// | `x \| 0` | `x` |
/// | `x ^ 0` | `x` |
/// | `x ^ 1` | `~x` |
/// | `~0`, `~1` | `1`, `0` |
/// | `~~x` | `x` |
///
/// Children fold first, so a constant deep inside (`(a & 0) | b`) reaches
/// its parent already folded, and one pass is enough. Every NOT goes through
/// [`not`], which applies the last three rules, including to the NOT that
/// `x ^ 1` builds: `~(a ^ 1)` becomes `~~a`, which becomes `a`.
///
/// What comes out is either a single `Const` (the whole formula was
/// constant) or a tree with no `Const` anywhere and no NOT directly over
/// another NOT. The rest of synthesis relies on both.
///
/// This doesn't simplify anything else: `a & ~a` stays two gates' worth of
/// formula, because spotting that needs reasoning about values, not just
/// about constants (tautology detection is out of scope).
fn fold(e: &Expr) -> Expr {
    match e {
        Expr::Var(_) | Expr::Const(_) => e.clone(),
        Expr::Not(x) => not(fold(x)),
        Expr::And(l, r) => match (fold(l), fold(r)) {
            (Expr::Const(false), _) | (_, Expr::Const(false)) => Expr::Const(false),
            (Expr::Const(true), x) | (x, Expr::Const(true)) => x,
            (l, r) => Expr::And(Box::new(l), Box::new(r)),
        },
        Expr::Or(l, r) => match (fold(l), fold(r)) {
            (Expr::Const(true), _) | (_, Expr::Const(true)) => Expr::Const(true),
            (Expr::Const(false), x) | (x, Expr::Const(false)) => x,
            (l, r) => Expr::Or(Box::new(l), Box::new(r)),
        },
        // Two constants land in the first arm that matches either side, and
        // that still gives the right answer: `1 ^ b` is `~b`, `0 ^ b` is `b`.
        Expr::Xor(l, r) => match (fold(l), fold(r)) {
            (Expr::Const(true), x) | (x, Expr::Const(true)) => not(x),
            (Expr::Const(false), x) | (x, Expr::Const(false)) => x,
            (l, r) => Expr::Xor(Box::new(l), Box::new(r)),
        },
    }
}

/// Builds the NOT of an already folded formula, folding as it goes: `~0 =
/// 1`, `~1 = 0`, and `~~x = x`.
///
/// Every NOT that [`fold`] makes comes through here, so no folded tree ever
/// holds two NOTs in a row, however many the formula had (`~~~~a` is `a`).
fn not(x: Expr) -> Expr {
    match x {
        Expr::Const(bit) => Expr::Const(!bit),
        Expr::Not(inner) => *inner,
        other => Expr::Not(Box::new(other)),
    }
}
// ANCHOR_END: fold

/// How the dynamic program builds one node of the tree in one polarity:
/// which step, at what cost.
///
/// I keep the cost and the step together so the choice that set a cost is
/// the one emission follows; there's no second place where the same decision
/// could be made differently. The `usize` is the number of gates the step
/// needs, its own and everything under it.
type Choice<'e> = (usize, Step<'e>);

/// One step of the plan for a node, before any gate exists.
///
/// The references point into the folded tree, so a plan costs no
/// allocation. `Copy` lets [`emit`] pick one of a node's two choices out of
/// the array [`plan`] returns.
#[derive(Clone, Copy)]
enum Step<'e> {
    /// The input wire with this name, as it is: no gate. Only an input in
    /// positive polarity is planned this way.
    Wire(&'e str),
    /// The operand of a NOT, built in the opposite polarity: no gate. A NOT
    /// never costs anything by itself; it only swaps which polarity its
    /// operand has to deliver.
    Through(&'e Expr),
    /// One direct gate of this kind over the node's two operands, each built
    /// in the polarity given (`true` means inverted).
    Gate(GateKind, [(&'e Expr, bool); 2]),
    /// The same node built in the opposite polarity, then one INV. For an
    /// input that's simply the inverter on its wire. For an operator node
    /// it's the INV fallback, and it never points at another `Inv` (see
    /// [`plan`]), so emission always terminates.
    Inv,
}

// ANCHOR: dp_costs
/// The dynamic program: the cheapest way to build `e` in each polarity,
/// `[positive, negative]`, computed from the leaves up.
///
/// This is the table in the module docs, row for row. An input is free in
/// positive polarity and costs one INV in negative. A NOT swaps its
/// operand's two costs. AND and OR each have one direct gate per polarity,
/// from De Morgan's laws; XOR has two ways to build each polarity, and I
/// take the cheaper with [`cheaper`]. Then every operator node gets the INV
/// fallback: build the other polarity directly and invert it, if that's
/// strictly cheaper.
///
/// Both fallbacks read the *direct* costs, and they can't both fire: `neg +
/// 1 < pos` and `pos + 1 < neg` contradict each other. So whenever a
/// polarity falls back to an INV, the other polarity is a direct gate, which
/// is what keeps [`emit`] from bouncing between two INVs forever.
///
/// A constant never gets here: [`fold`] leaves none below a root, and
/// [`synth`] refuses a constant root before it plans anything. The match
/// must still say something for it, and rather than a panic I plan it as a
/// nameless wire, which emission would read as net 0.
///
/// Cost: one call visits each node below `e` once, so it's linear in the
/// subtree. Costs never overflow: each is at most two gates per node of a
/// formula of at most 256 bytes.
fn plan(e: &Expr) -> [Choice<'_>; 2] {
    use GateKind::{Nand2, Nor2, Xor2};
    let [pos, neg] = match e {
        Expr::Var(name) => return [(0, Step::Wire(name)), (1, Step::Inv)],
        Expr::Const(_) => return [(0, Step::Wire("")), (1, Step::Inv)],
        Expr::Not(x) => {
            let [pos, neg] = plan(x);
            return [(neg.0, Step::Through(x)), (pos.0, Step::Through(x))];
        }
        // a & b = NOR(~a, ~b), and ~(a & b) = NAND(a, b).
        Expr::And(l, r) => {
            let gate = gate_over(l, r);
            [gate(Nor2, true, true), gate(Nand2, false, false)]
        }
        // a | b = NAND(~a, ~b), and ~(a | b) = NOR(a, b).
        Expr::Or(l, r) => {
            let gate = gate_over(l, r);
            [gate(Nand2, true, true), gate(Nor2, false, false)]
        }
        // a ^ b = ~a ^ ~b, and ~(a ^ b) = a ^ ~b = ~a ^ b. The first of each
        // pair wins a tie: both operands as written for the positive form,
        // the right operand inverted for the negative one.
        Expr::Xor(l, r) => {
            let gate = gate_over(l, r);
            [
                cheaper(gate(Xor2, false, false), gate(Xor2, true, true)),
                cheaper(gate(Xor2, false, true), gate(Xor2, true, false)),
            ]
        }
    };
    // ANCHOR: inv_fallback
    [
        cheaper(pos, (neg.0 + 1, Step::Inv)),
        cheaper(neg, (pos.0 + 1, Step::Inv)),
    ]
    // ANCHOR_END: inv_fallback
}
// ANCHOR_END: dp_costs

/// Plans both operands of a binary node once, and returns a pricer for any
/// one gate over them.
///
/// Given a gate kind and whether each operand must arrive inverted, the
/// pricer gives that gate's total cost (1 for the gate, plus each operand in
/// the polarity it needs) and its step. XOR prices four variants from the
/// same two plans; calling [`plan`] per variant instead would redo each
/// subtree four times per level, which is exponential in the depth.
fn gate_over<'e>(l: &'e Expr, r: &'e Expr) -> impl Fn(GateKind, bool, bool) -> Choice<'e> {
    let (lc, rc) = (plan(l).map(|c| c.0), plan(r).map(|c| c.0));
    move |kind, l_neg, r_neg| {
        let cost = 1 + lc[usize::from(l_neg)] + rc[usize::from(r_neg)];
        (cost, Step::Gate(kind, [(l, l_neg), (r, r_neg)]))
    }
}

// ANCHOR: cheaper
/// The cheaper of two choices, and the `first` one on a tie.
///
/// Every tie rule in synthesis is an argument order at a call site of
/// this one function: the direct gate goes first against the INV fallback,
/// and the preferred XOR form first against the other. Keeping the tie
/// decision here, with a strict `<`, means the same input always gives the
/// same gates, so the drawings, the snapshots and every coordinate printed
/// later are stable.
fn cheaper<'e>(first: Choice<'e>, second: Choice<'e>) -> Choice<'e> {
    if second.0 < first.0 { second } else { first }
}
// ANCHOR_END: cheaper

// ANCHOR: emit
/// Emits the gates that build `e` in polarity `neg` (`true` for its
/// complement) and returns the net that carries the result.
///
/// This is the top-down half of the dynamic program. The caller asks for a
/// polarity; I look up how [`plan`] chose to build that polarity and do
/// exactly that, asking each operand in turn for the polarity the chosen
/// gate needs. Gates are pushed in post-order, left operand first: both
/// operands' gates go in before the gate that reads them, so the list is in
/// topological order, and each new gate's output net is simply the next
/// free number, `inputs.len() + gates.len()`.
///
/// An input's net is its position in the sorted `inputs`, found by binary
/// search. `inputs` holds every name of every folded root, so the name is
/// always there; if it somehow weren't, `partition_point` would still return
/// an index instead of panicking.
///
/// Cost: each visited node re-plans its own subtree, so emission does at
/// most (nodes × depth) planning steps, twice over where an INV re-visits a
/// node. A formula of at most 256 bytes keeps both factors small, and I'd
/// rather pay that than keep a second, cost-annotated copy of the tree in
/// sync with the first.
fn emit(e: &Expr, neg: bool, inputs: &[String], gates: &mut Vec<Gate>) -> NetId {
    let (_, step) = plan(e)[usize::from(neg)];
    let (kind, pins) = match step {
        Step::Wire(name) => return NetId(inputs.partition_point(|n| n.as_str() < name)),
        Step::Through(x) => return emit(x, !neg, inputs, gates),
        Step::Inv => (GateKind::Inv, vec![emit(e, !neg, inputs, gates)]),
        Step::Gate(kind, [(l, l_neg), (r, r_neg)]) => {
            let a = emit(l, l_neg, inputs, gates);
            let b = emit(r, r_neg, inputs, gates);
            (kind, vec![a, b])
        }
    };
    let output = NetId(inputs.len() + gates.len());
    gates.push(Gate {
        kind,
        inputs: pins,
        output,
    });
    output
}
// ANCHOR_END: emit

// ANCHOR: simulate
/// Computes every output of a netlist on one row of its truth table.
///
/// `n.inputs[i]` takes bit `i` of `row`, the same numbering
/// [`eval`](crate::parse::eval) uses, so with the netlist's input names the
/// two can be compared row for row. Bit `k` of the result is output `k`, in
/// source order.
///
/// It's one pass over the gates, front to back, keeping one `bool` per net:
/// the gates are in topological order, so every gate's inputs already hold
/// their values when its turn comes. That is the whole simulator. Each gate's
/// logic is [`GateKind::eval`], the root of trust that synthesis checks, LVS
/// and the scalar fault simulator share. ATPG (automatic test pattern
/// generation, the stage that works out the factory test) has a
/// bit-parallel simulator with its own word operators, cross-checked
/// against the scalar one.
///
/// LVS runs this on netlists rebuilt from a drawn layout, which may be
/// broken in ways a synthesised netlist never is. So nothing here can panic
/// in a release build: a net past `net_count` reads as 0 and a write to one
/// is dropped, a gate with pins missing reads them as 0, and an output past
/// the eighth has no bit in a `u8` and is left out. A debug build asserts
/// there are at most eight outputs instead, which every netlist synthesis or
/// LVS builds keeps (each output needs a gate, and the limit is
/// [`MAX_GATES`]). A broken netlist then gives some fixed answer, and the
/// comparison that called this reports the mismatch.
///
/// # Examples
///
/// ```
/// use tapeout::{parse::parse, synth::{simulate, synth}};
///
/// let n = synth(&parse("(a&b)|~c")?)?;
/// // Row 3 is a=1 b=1 c=0: a&b holds, so the output is 1.
/// assert_eq!(simulate(&n, 3), 1);
/// // Row 4 is a=0 b=0 c=1: neither side holds.
/// assert_eq!(simulate(&n, 4), 0);
/// # Ok::<(), tapeout::error::Error>(())
/// ```
#[must_use]
pub fn simulate(n: &Netlist, row: u32) -> u8 {
    let mut value = vec![false; n.net_count];
    for (i, (_, net)) in n.inputs.iter().enumerate() {
        // Numbered as in `eval`: an input past bit 31 reads as 0.
        if let Some(v) = value.get_mut(net.0) {
            *v = bit(row, i);
        }
    }
    for g in &n.gates {
        let pin = |k: usize| g.inputs.get(k).and_then(|net| value.get(net.0)).copied();
        // Two pins on the stack, no allocation per gate; INV reads only the
        // first.
        let out = g
            .kind
            .eval(&[pin(0).unwrap_or(false), pin(1).unwrap_or(false)]);
        if let Some(v) = value.get_mut(g.output.0) {
            *v = out;
        }
    }
    let mut bits = 0u8;
    // `take`: a `u8` has eight bits, so `1 << k` can't overflow. It never
    // drops an output: each one is driven by a gate of its own (a bare wire
    // is refused), so there are at most `MAX_GATES` = 8 of them.
    debug_assert!(n.outputs.len() <= MAX_GATES, "{} outputs", n.outputs.len());
    for (k, (_, net)) in n.outputs.iter().enumerate().take(u8::BITS as usize) {
        if value.get(net.0).copied().unwrap_or(false) {
            bits |= 1 << k;
        }
    }
    bits
}

// ANCHOR: project_row
/// Turns a row over the formula's inputs into the matching row over the
/// netlist's inputs.
///
/// Every check that compares a netlist with a formula has to decide which
/// rows to try. Trying only the netlist's own rows looks natural, and it is
/// wrong: an input that synthesis dropped by mistake is then never set to 1,
/// and since [`crate::parse::eval`] reads a missing name as 0, a netlist for
/// `~a & (b ^ c)` that forgot `a` entirely would pass. So the checks walk
/// every row of the formula's own inputs (`names`, bit `i` = `names[i]`) and
/// use this to feed the netlist the bits of the inputs it kept. An input
/// that folded away legitimately (`a & 0 | b & c`) still passes, because the
/// formula's answer doesn't depend on it.
///
/// A netlist input missing from `names` reads as 0. That can't happen for
/// a netlist built from this formula, whose inputs are a subset of its names.
/// Past the 32nd the netlist's inputs have no bit in the row and are left
/// off, so the shift can't overflow whatever netlist LVS hands in.
///
/// # Examples
///
/// ```
/// use tapeout::{parse::parse, synth::{project_row, synth}};
/// let n = synth(&parse("a & 0 | b & c")?)?; // inputs: b, c
/// let names = ["a".to_owned(), "b".to_owned(), "c".to_owned()];
/// // a=1 b=0 c=1 is row 0b101; the netlist sees b=0 c=1, its row 0b10.
/// assert_eq!(project_row(&n, &names, 0b101), 0b10);
/// # Ok::<(), tapeout::error::Error>(())
/// ```
#[must_use]
pub fn project_row(n: &Netlist, names: &[String], row: u32) -> u32 {
    // Each input that is on adds its own bit; the bits are distinct powers
    // of two, so the sum is the row, and no `|` is left for a mutant to swap.
    let on = |name: &String| {
        names
            .iter()
            .position(|m| m == name)
            .is_some_and(|j| bit(row, j))
    };
    (n.inputs.iter().take(32).enumerate())
        .filter(|(_, (name, _))| on(name))
        .map(|(i, _)| 1 << i)
        .sum()
}
// ANCHOR_END: project_row
// The book's `simulate` listing ends with `project_row`, its companion.
// ANCHOR_END: simulate

#[cfg(test)]
mod tests {
    use super::*;

    use crate::generate::{DEFAULT_SEED, EXAMPLES, case_seed, case_size, gen_expr};
    use crate::parse::{Expr, eval, parse, vars};
    use crate::rng::Rng;
    use GateKind::{Inv, Nand2, Xor2};

    /// Parses and synthesises `src`, failing the test on any error.
    fn netlist(src: &str) -> Netlist {
        synth(&parse(src).unwrap()).unwrap()
    }

    /// Parses `src` and returns what synthesis says about it, error or not.
    fn try_synth(src: &str) -> Result<Netlist, Error> {
        synth(&parse(src).unwrap())
    }

    /// One gate of an expected netlist, with nets written as plain numbers.
    fn gate(kind: GateKind, inputs: &[usize], output: usize) -> Gate {
        Gate {
            kind,
            inputs: inputs.iter().map(|&net| NetId(net)).collect(),
            output: NetId(output),
        }
    }

    /// The first `(row, output)` where the netlist and the formula disagree,
    /// or `None` if they agree on every row of every output.
    ///
    /// The rows run over the formula's own inputs, not the netlist's, and
    /// each is projected onto the netlist with [`project_row`]: that way an
    /// input synthesis wrongly dropped is still set to 1 on half the rows,
    /// where the formula notices it's missing.
    fn first_mismatch(d: &Design, n: &Netlist) -> Option<(u32, usize)> {
        let names = d.inputs();
        (0..1u32 << names.len()).find_map(|row| {
            let bits = simulate(n, project_row(n, &names, row));
            d.outputs
                .iter()
                .enumerate()
                .find(|(k, (_, e))| (bits >> k & 1 == 1) != eval(e, &names, row))
                .map(|(k, _)| (row, k))
        })
    }

    /// Checks the invariants the module docs promise every later stage:
    /// inputs are nets `0..n` in sorted name order, gate `i` drives net
    /// `n + i`, every gate has its kind's arity and reads only earlier nets,
    /// every output is driven by a gate, and `net_count` counts every net.
    fn assert_invariants(n: &Netlist, context: &str) {
        let first_gate_net = n.inputs.len();
        for (i, (_, net)) in n.inputs.iter().enumerate() {
            assert_eq!(*net, NetId(i), "{context}");
        }
        assert!(n.inputs.windows(2).all(|w| w[0].0 < w[1].0), "{context}");
        for (i, g) in n.gates.iter().enumerate() {
            assert_eq!(g.output, NetId(first_gate_net + i), "{context}");
            assert_eq!(g.inputs.len(), g.kind.arity(), "{context}");
            assert!(g.inputs.iter().all(|net| *net < g.output), "{context}");
        }
        assert_eq!(n.net_count, first_gate_net + n.gates.len(), "{context}");
        let driven = |net: &NetId| (first_gate_net..n.net_count).contains(&net.0);
        assert!(n.outputs.iter().all(|(_, net)| driven(net)), "{context}");
    }

    /// The gate counts the dual-polarity DP must reach, and one formula well
    /// past the 8-gate limit (13 gates, the count the `TooLarge` docs
    /// quote). Each count is the cheapest NAND/NOR/XOR/INV tree for its
    /// formula, so one gate too many means a polarity choice went wrong
    /// somewhere.
    #[test]
    fn dp_gate_counts() {
        let cases = [
            ("(a&b)|~c", 2),
            ("~~a&b", 2),
            ("a&(a|b)", 3),
            ("a&b|a&c", 3),
            ("y = s&a | ~s&b", 4),
            ("a^b^c", 2),
            ("y = a&b | a&c | b&c", 6),
            ("a&~b|c^d", 5),
        ];
        for (src, gates) in cases {
            assert_eq!(netlist(src).gates.len(), gates, "{src}");
        }
        assert_eq!(
            try_synth("a&b|c&d|a&c|b&d|a&d|b&c"),
            Err(Error::TooLarge { gates: 13 })
        );
    }

    /// The hero, `(a&b)|~c`, is exactly NAND(NAND(a, b), c): two gates where
    /// one cell per operator would take five. Placement, routing and the book
    /// all draw this netlist, so I pin every net, not just the count.
    #[test]
    fn and_or_inv_example() {
        let expected = Netlist {
            inputs: vec![
                ("a".into(), NetId(0)),
                ("b".into(), NetId(1)),
                ("c".into(), NetId(2)),
            ],
            outputs: vec![("out".into(), NetId(4))],
            gates: vec![gate(Nand2, &[0, 1], 3), gate(Nand2, &[3, 2], 4)],
            net_count: 5,
        };
        assert_eq!(netlist("(a&b)|~c"), expected);
    }

    /// The netlist computes the formula on every row, for an XOR, a NOR and
    /// a 4-input mix of NAND, XOR and INV (the last two are also examples),
    /// and for the six examples.
    #[test]
    fn preserves_function_examples() {
        for src in ["a^b", "~(a|b)", "a&~b|c^d"].into_iter().chain(EXAMPLES) {
            let n = netlist(src);
            assert_eq!(first_mismatch(&parse(src).unwrap(), &n), None, "{src}");
        }
    }

    /// Folding removes constants before any gate is chosen: `a & 0 | b` is
    /// only the wire `b`, and in `a & 0 | b & c` the input `a` disappears
    /// from the chip entirely.
    #[test]
    fn folds_constants() {
        assert_eq!(
            try_synth("a & 0 | b"),
            Err(Error::JustWire {
                output: None,
                input: "b".into(),
                simplified: true,
                quoted: true,
            })
        );
        let n = netlist("a & 0 | b & c");
        let names: Vec<_> = n.inputs.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["b", "c"]);
    }

    /// A formula that folds to a constant is refused, but only folding finds
    /// constants: `a | ~a` is always 1, and still becomes 2 real gates,
    /// because tautology detection is out of scope.
    #[test]
    fn rejects_constant() {
        assert_eq!(
            try_synth("1"),
            Err(Error::Constant {
                output: None,
                value: true,
                simplified: false,
            })
        );
        assert_eq!(netlist("a | ~a").gates.len(), 2);
    }

    /// Synthesis shares no gates, the first of the README's Known limits:
    /// a subformula used twice is built twice, `~a` in `~a&b | ~a&c` and
    /// `a^b` in the full adder (once in the sum's chain of two XORs, once
    /// more in the carry: three XR2 cells).
    #[test]
    fn no_gate_sharing() {
        let count = |n: &Netlist, k: GateKind| n.gates.iter().filter(|g| g.kind == k).count();
        assert_eq!(count(&netlist("~a&b | ~a&c"), Inv), 2);
        assert_eq!(count(&netlist("s = a^b^c; co = a&b | c&(a^b)"), Xor2), 3);
    }

    /// `~~a` folds to `a` before the DP sees it, so `~~a & b` is the same
    /// chip as `a & b`, gate for gate.
    #[test]
    fn double_negation() {
        assert_eq!(netlist("~~a & b").gates, netlist("a & b").gates);
    }

    /// A root that cancels down to a bare input is a wire, never a 0-gate
    /// netlist whose output pin is an input pin. `~(a^1)` gets there through
    /// two rules: `x^1 = ~x`, then `~~x = x`.
    #[test]
    fn double_negation_root_is_wire() {
        for (src, input) in [("~~a", "a"), ("~(a^1)", "a"), ("0|~~b", "b")] {
            let wire = Error::JustWire {
                output: None,
                input: input.into(),
                simplified: true,
                quoted: true,
            };
            assert_eq!(try_synth(src), Err(wire), "{src}");
        }
    }

    /// A bare name is not a simplified wire, and the text around it picks
    /// the hint: `a` alone is the shell-quoting case, while `(a)`, `a;`,
    /// ` a ` and `out = a` were quoted. None names an output the user didn't.
    #[test]
    fn bare_input_is_an_unsimplified_wire() {
        for src in ["a", "(a)", "a;", " a ", "out = a"] {
            let wire = Error::JustWire {
                output: None,
                input: "a".into(),
                simplified: false,
                quoted: src != "a",
            };
            assert_eq!(try_synth(src), Err(wire), "{src:?}");
        }
    }

    /// The error names the output whenever the user named it: a lone output
    /// called `y`, and `out` too when it sits among others, where the default
    /// name is just one of several.
    #[test]
    fn errors_name_a_named_output() {
        let wire = |output: &str| Error::JustWire {
            output: Some(output.into()),
            input: "a".into(),
            simplified: false,
            quoted: true,
        };
        assert_eq!(try_synth("y = a"), Err(wire("y")));
        assert_eq!(try_synth("out = a; y = a & b"), Err(wire("out")));
    }

    /// With two or more outputs, the error names the output at fault: here
    /// the second one, `co`, behind a good first output `s`.
    #[test]
    fn named_outputs_name_the_culprit() {
        let a = || Box::new(Expr::Var("a".into()));
        let design = |second: Expr| Design {
            outputs: vec![("s".into(), Expr::Not(a())), ("co".into(), second)],
            bare_name: false,
        };
        let wire = synth(&design(Expr::Var("a".into())));
        let constant = synth(&design(Expr::And(a(), Box::new(Expr::Const(false)))));
        assert_eq!(
            wire,
            Err(Error::JustWire {
                output: Some("co".into()),
                input: "a".into(),
                simplified: false,
                quoted: true,
            })
        );
        assert_eq!(
            constant,
            Err(Error::Constant {
                output: Some("co".into()),
                value: false,
                simplified: true,
            })
        );
    }

    /// The XOR `neg` tie: `~(a^b)` costs 2 as XR2(a, INV(b)), as
    /// XR2(INV(a), b), or as INV(XR2(a, b)). A direct gate beats the INV
    /// fallback, and between the two direct forms the right operand is the
    /// one inverted.
    #[test]
    fn xor_tie_inverts_right_operand() {
        let expected = [gate(Inv, &[1], 2), gate(Xor2, &[0, 2], 3)];
        assert_eq!(netlist("~(a^b)").gates, expected);
    }

    /// The XOR `pos` tie: `a^~b` costs 2 as XR2(a, INV(b)) or as
    /// XR2(INV(a), b), and the rule keeps both operands as written.
    #[test]
    fn xor_tie_keeps_operands_positive() {
        let expected = [gate(Inv, &[1], 2), gate(Xor2, &[0, 2], 3)];
        assert_eq!(netlist("a^~b").gates, expected);
    }

    /// The XOR `neg` choice when it isn't a tie: in `~(~a^b)` inverting the
    /// left operand is free (it is already `~a`), so the whole formula is
    /// one XR2(a, b). Always inverting the right operand would cost 3.
    #[test]
    fn xor_inverts_whichever_operand_is_cheaper() {
        assert_eq!(netlist("~(~a^b)").gates, [gate(Xor2, &[0, 1], 2)]);
    }

    /// The limit is exactly [`MAX_GATES`]: `a&b|c&d|a&c|b&d` is 8 gates and
    /// accepted, and its complement is 9 and refused with that count.
    #[test]
    fn gate_limit_is_eight() {
        assert_eq!(netlist("a&b|c&d|a&c|b&d").gates.len(), 8);
        assert_eq!(
            try_synth("~(a&b|c&d|a&c|b&d)"),
            Err(Error::TooLarge { gates: 9 })
        );
    }

    /// Synthesis builds exactly the netlists the placement fixtures derive by
    /// hand from the rules: the six examples in order, then the half adder and
    /// both full adders. Two independent readings of the rules agreeing net
    /// for net is what lets the layout tests use either; if they ever
    /// disagree, one of us misread a tie rule.
    #[test]
    fn synth_matches_hand_fixtures() {
        use crate::parse::parse;
        use crate::place::fixtures;
        let single = [
            fixtures::hero(),
            fixtures::nor(),
            fixtures::mixed(),
            fixtures::folded(),
            fixtures::mux(),
            fixtures::majority(),
        ];
        for (src, hand) in EXAMPLES.iter().zip(single) {
            assert_eq!(netlist(src), hand, "{src}");
        }
        let multi = [
            ("s = a^b; co = a&b", fixtures::half_adder()),
            ("s = a^b^c; co = a&b | c&(a^b)", fixtures::adder6()),
            ("s = a^b^c; co = a&b | a&c | b&c", fixtures::adder8()),
        ];
        for (src, hand) in multi {
            assert_eq!(synth(&parse(src).unwrap()), Ok(hand), "{src}");
        }
    }

    /// Bit `k` of `simulate`'s answer is output `k`. I build the half adder's
    /// design, `s = a^b; co = a&b`, by hand rather than parse it, so the
    /// parser plays no part (synthesis still builds the netlist): on row 3
    /// (a=1, b=1) only `co` is 1, on row 1 only `s` is. Each output also
    /// gets its own driving gate (no sharing).
    #[test]
    fn two_output_simulate_bits() {
        let var = |name: &str| Box::new(Expr::Var(name.into()));
        let half_adder = Design {
            outputs: vec![
                ("s".into(), Expr::Xor(var("a"), var("b"))),
                ("co".into(), Expr::And(var("a"), var("b"))),
            ],
            bare_name: false,
        };
        let n = synth(&half_adder).unwrap();
        assert_ne!(n.outputs[0].1, n.outputs[1].1);
        assert_eq!(simulate(&n, 3), 0b10);
        assert_eq!(simulate(&n, 1), 0b01);
    }

    /// The property every later check rests on, over 500 generated formulas of
    /// 1 to 8 operators (seeds and sizes as in the property tests): an
    /// accepted design keeps the netlist invariants, computes its formula on
    /// every row and has exactly as many gates as the DP priced it at (one
    /// per gate or INV, nothing per wire; with no sharing they can't drift
    /// apart), and a refused one really is the constant or the wire the
    /// error names. A failure prints the seed and the formula, so the case can
    /// be replayed.
    #[test]
    fn generated_formulas_keep_their_function() {
        const CASES: u64 = 500;
        let mut accepted = 0;
        for i in 0..CASES {
            let seed = case_seed(DEFAULT_SEED, i);
            let src = gen_expr(&mut Rng::new(seed), case_size(i, CASES));
            let context = format!("seed {seed:#x}, formula {src:?}");
            let d = parse(&src).unwrap();
            let e = &d.outputs[0].1;
            let names = vars(e);
            let rows = 0..1u32 << names.len();
            match synth(&d) {
                Ok(n) => {
                    accepted += 1;
                    assert_invariants(&n, &context);
                    assert_eq!(first_mismatch(&d, &n), None, "{context}");
                    assert_eq!(plan(&fold(e))[0].0, n.gates.len(), "{context}");
                }
                Err(Error::Constant { value, .. }) => {
                    assert!(
                        rows.into_iter().all(|row| eval(e, &names, row) == value),
                        "{context}"
                    );
                }
                Err(Error::JustWire { input, .. }) => {
                    let wire = Expr::Var(input);
                    let same = |row| eval(e, &names, row) == eval(&wire, &names, row);
                    assert!(rows.into_iter().all(same), "{context}");
                }
                Err(Error::TooLarge { gates }) => assert!(gates > MAX_GATES, "{context}"),
                Err(other) => panic!("{context}: unexpected {other:?}"),
            }
        }
        // Guard against a vacuous pass: if synthesis refused nearly
        // everything, the function check above would prove nothing.
        assert!(accepted > CASES / 2, "only {accepted} of {CASES} accepted");
    }

    /// Each cell computes its textbook truth table, on all input
    /// combinations. `simulate` (synthesis checks, LVS) and the scalar fault
    /// simulator `simulate_with_fault` bottom out in `GateKind::eval`, so
    /// this is their root of trust. The bit-parallel simulator that finds
    /// ATPG's detect sets uses word operators of its own, and
    /// `prop_fault_sim_matches_literal_injection` ties it back to this one.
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

    /// Net names follow three cases: input names, output names,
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

    /// The oracle sees an input synthesis wrongly dropped. A netlist for
    /// `~a & (b ^ c)` that forgot `a` (just XR2(b, c)) agrees with the formula
    /// on every row where a = 0, so a check over only the netlist's own rows
    /// would pass it. Walking the formula's rows catches it at a=1 b=1 c=0.
    #[test]
    fn dropped_live_input_is_caught() {
        let d = parse("~a & (b ^ c)").unwrap();
        let wrong = Netlist {
            inputs: vec![("b".into(), NetId(0)), ("c".into(), NetId(1))],
            outputs: vec![("out".into(), NetId(2))],
            gates: vec![Gate {
                kind: GateKind::Xor2,
                inputs: vec![NetId(0), NetId(1)],
                output: NetId(2),
            }],
            net_count: 3,
        };
        assert_eq!(first_mismatch(&d, &wrong), Some((0b011, 0)));
        assert_eq!(first_mismatch(&d, &synth(&d).unwrap()), None);
    }
}
