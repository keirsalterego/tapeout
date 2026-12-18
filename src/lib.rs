//! tapeout: a boolean formula in, a verified two-layer chip layout out.
//!
//! I'm building a miniature of the path a chip design takes before it goes to
//! the factory: synthesis turns the formula into gates, placement puts the
//! gates on a grid, routing draws the wires, and then the layout is checked
//! twice from its own geometry, against the wiring rules (DRC) and against the
//! formula (LVS). Last, I work out the smallest set of test inputs that catches
//! every stuck wire that can change the answer.
//!
//! Everything here is exhaustive on purpose: at most 4 inputs means at most 16
//! truth-table rows, so every proof is "I tried every case", not "I sampled".
#![warn(missing_docs)]

// Each module documents itself with `//!` inside its own file. I keep outer
// `///` docs off these declarations, because rustdoc would then resolve the
// module's intra-doc links from here, where names like `Expr` are not in scope.

// Errors for every stage, with the exact user-facing texts and exit codes.
pub mod error;
// The pipeline stages (rustfmt sorts these; the flow is parse → synth →
// place → route → the checkers).
pub mod parse;
pub mod place;
pub mod route;
pub mod synth;
// Seedable randomness and the formula generator, for the self-checks. The
// spec calls generate.rs gen.rs, but `gen` is reserved in Rust 2024.
pub mod generate;
pub mod rng;
// The terminal drawing and the report lines under it.
pub mod render;
// The edit injector: the one way tests, `--break` and the sweep damage a
// layout on purpose, so every checker is tested against the same faults.
pub mod corrupt;
// The checkers, which re-read the routed layout from its geometry alone:
// extraction finds what the metal connects, DRC judges it against the
// wiring rules.
pub mod drc;
pub mod extract;
// The factory test: every stuck wire that can change an output, and the
// fewest input rows that catch them all.
pub mod atpg;

use error::Error;
use parse::Design;
use place::Placement;
use route::Layout;
use synth::Netlist;

/// Everything one run of tapeout learned about a formula, ready to draw.
///
/// For now it holds the parsed design and its netlist. Each later stage
/// adds its result here as it lands (the layout, the extracted netlist, the
/// factory test, the notes), so `run` and `render` keep the signatures the
/// CLI is built against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The parsed formula: one or more named outputs.
    pub design: Design,
    /// The gates synthesis chose for it, after constant folding: the
    /// netlist every later stage places, routes and checks against.
    pub netlist: Netlist,
}

/// Runs the whole pipeline on one formula.
///
/// So far that's two stages: parse the text into a design, then synthesise
/// the design into gates. The first error stops the run, so a formula that
/// doesn't parse never reaches synthesis.
///
/// # Errors
///
/// Any [`Error`] a stage reports: a bad formula (exit 1), a formula with
/// nothing to build or too much to build (exit 1), or a layout that tapeout
/// rejected itself (exit 2).
pub fn run(src: &str) -> Result<Report, Error> {
    // shortcut: parse and synthesis only, until layout and the checks merge
    // into this function.
    let design = parse::parse(src)?;
    let netlist = synth::synth(&design)?;
    Ok(Report { design, netlist })
}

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

// The corruption sweep: every small edit near the metal, caught or proven
// harmless.
pub mod sweep;
