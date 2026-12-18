//! tapeout: a boolean formula in, a verified two-layer chip layout out.
//!
//! I'm building a miniature of the path a real chip takes before it goes to
//! the factory: synthesis turns the formula into gates, placement puts the
//! gates on a grid, routing draws the wires, and then the layout is checked
//! twice from its own geometry, against the wiring rules (DRC) and against the
//! formula (LVS). Last, I work out the smallest set of test inputs that catches
//! every stuck wire that can change the answer.
//!
//! Everything here is exhaustive on purpose: at most 4 inputs means at most 16
//! truth-table rows, so every proof is "I tried every case", not "I sampled".
#![warn(missing_docs)]

// Seedable randomness for the self-checks. Each module documents itself with
// `//!` inside its own file; I keep outer `///` docs off these declarations,
// because rustdoc would then resolve the module's intra-doc links from here,
// where names like `Rng` are not in scope.
pub mod rng;
// The example formulas and the random formula generator. The spec calls this
// file gen.rs, but `gen` is a reserved keyword in Rust 2024, so it's
// generate.rs.
pub mod generate;
// The pipeline stages, in the order a formula flows through them. Each one
// documents itself at the top of its own file.
pub mod place;
pub mod route;
pub mod synth;

use place::Placement;
use route::Layout;
use synth::Netlist;

// ANCHOR: layout
/// Lays out a netlist, letting `edit` change the placement before the wires
/// are drawn.
///
/// Layout is the two physical stages in a row: [`place::place`] decides
/// where every cell sits, then [`route::route`] draws the wires between the
/// pins. The hook between them exists for one caller, `--break swap`, which
/// exchanges the net labels of two input pins of a cell to show that LVS
/// (layout versus schematic: re-reading the drawn wires to check they compute
/// the formula) catches a chip wired to the wrong pins. Relabelling before
/// routing, rather than editing a finished layout, keeps that fault honest:
/// the router wires every pin exactly as labelled, so the geometry stays legal
/// and DRC (the design rules: no shorts, no breaks, no stray metal) passes.
/// Only a check against the formula can object, which is the point of the
/// demonstration.
///
/// It cannot fail, so it returns a [`Layout`], not a `Result`: placement
/// sizes every gap for the router, and the router gives every wire private
/// tracks (the docs of [`route`] explain why that is enough).
#[must_use]
pub fn layout_with(n: &Netlist, edit: impl Fn(&mut Placement)) -> Layout {
    let mut p = place::place(n);
    edit(&mut p);
    route::route(n, p)
}

/// Lays out a netlist: places its cells and routes its wires, with no edit in
/// between. Every caller except `--break swap` uses this.
///
/// # Examples
///
/// `~(a|b)` is one NOR gate reading nets 0 and 1 and driving net 2. Its die
/// is 13 tiles wide and 7 tall, the smallest any formula gets.
///
/// ```
/// use tapeout::synth::{Gate, GateKind, NetId, Netlist};
/// let nor = Netlist {
///     inputs: vec![("a".into(), NetId(0)), ("b".into(), NetId(1))],
///     outputs: vec![("out".into(), NetId(2))],
///     gates: vec![Gate {
///         kind: GateKind::Nor2,
///         inputs: vec![NetId(0), NetId(1)],
///         output: NetId(2),
///     }],
///     net_count: 3,
/// };
/// let l = tapeout::layout(&nor);
/// assert_eq!((l.grid.width(), l.grid.height()), (13, 7));
/// ```
#[must_use]
pub fn layout(n: &Netlist) -> Layout {
    layout_with(n, |_| {})
}
// ANCHOR_END: layout
