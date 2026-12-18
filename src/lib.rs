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
// wiring rules, and LVS rebuilds the netlist from it and compares that with
// the formula.
pub mod drc;
pub mod extract;
// The factory test: every stuck wire that can change an output, and the
// fewest input rows that catch them all.
pub mod atpg;
pub mod lvs;

use error::Error;
use parse::Design;
use place::Placement;
use route::Layout;
use synth::Netlist;

/// Everything one run of tapeout learned about a formula, ready to draw.
///
/// It holds each stage's result, from the parsed design to the netlist the
/// checkers rebuilt from the drawn metal. The factory test and the notes join
/// it when their stages land, so `run` and `render` keep the signatures the
/// CLI is built against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The parsed formula: one or more named outputs.
    pub design: Design,
    /// The gates synthesis chose for it, after constant folding: the
    /// netlist every later stage places, routes and checks against.
    pub netlist: Netlist,
    /// The placed and routed chip: the cells, the die pins and the metal,
    /// which is what the terminal drawing shows.
    pub layout: Layout,
    /// The netlist LVS rebuilt from the layout's metal alone. A report only
    /// exists once LVS has passed, and then this equals [`Report::netlist`]
    /// field for field. Later stages read this one anyway, so the factory
    /// test is computed on what was drawn, not on what was meant.
    pub extracted: Netlist,
    /// The factory test, computed on the extracted netlist: every single
    /// stuck wire, which input rows catch each one, and the smallest set of
    /// rows that catches every catchable one.
    pub atpg: atpg::Atpg,
    /// Facts about the formula worth telling the user, from its truth table:
    /// an input that never changes an output, an output that is always the
    /// same. They never change the exit code.
    pub notes: Vec<String>,
}

// ANCHOR: run
/// Runs the whole pipeline on one formula: parse the text into a design,
/// synthesise the design into gates, lay the gates out on a die, and check
/// the layout against the wiring rules and the formula.
///
/// The first error stops the run, so a formula that doesn't parse never
/// reaches synthesis, and a layout that fails DRC never reaches LVS.
///
/// # Errors
///
/// Any [`Error`] a stage reports: a bad formula (exit 1), a formula with
/// nothing to build or too much to build (exit 1), or a layout that tapeout
/// rejected itself, [`Error::Drc`] or [`Error::Lvs`] (exit 2).
pub fn run(src: &str) -> Result<Report, Error> {
    let design = parse::parse(src)?;
    let netlist = synth::synth(&design)?;
    let layout = layout(&netlist);
    let extracted = signoff(&design, &netlist, &layout)?;
    let atpg = atpg::atpg(&extracted);
    let notes = render::notes(&design);
    Ok(Report {
        design,
        netlist,
        layout,
        extracted,
        atpg,
        notes,
    })
}
// ANCHOR_END: run

// ANCHOR: signoff
/// Checks a finished layout: extracts its connectivity from the metal, runs
/// DRC on it, and only if DRC finds nothing, runs LVS. Returns the netlist
/// LVS rebuilt from the metal.
///
/// The order lives here, in one function, because everything that checks a
/// layout goes through it: `run` for every formula, and later `--break`, the
/// corruption sweep and `verify`. DRC must come first. A short or a break
/// reported by LVS reads as "this pin found the wrong net" or "this output
/// is wrong on row 5", true but useless; DRC says which nets touch, and on
/// which tile. And once DRC passes, the pieces of metal are exactly the nets
/// the router was asked to draw, so an LVS failure after it can only mean the
/// labels or the netlist were wrong, never the metal ([`lvs`] explains why).
///
/// Extraction runs once and both checkers read it, so the two can never
/// disagree about what the metal connects.
///
/// # Errors
///
/// [`Error::Drc`] with every violation, sorted, if DRC finds any; otherwise
/// [`Error::Lvs`] if the layout doesn't match the netlist or the formula.
///
/// # Examples
///
/// ```
/// use tapeout::{layout, parse::parse, signoff, synth::synth};
///
/// let d = parse("(a&b)|~c")?;
/// let n = synth(&d)?;
/// // A layout the router drew for `n` passes, and the netlist rebuilt from
/// // its metal is the one synthesis built.
/// assert_eq!(signoff(&d, &n, &layout(&n))?, n);
/// # Ok::<(), tapeout::error::Error>(())
/// ```
pub fn signoff(d: &Design, n: &Netlist, l: &Layout) -> Result<Netlist, Error> {
    let e = extract::extract(l);
    let violations = drc::drc(l, n, &e);
    if !violations.is_empty() {
        return Err(Error::Drc(violations));
    }
    lvs::lvs(d, n, l, &e)
}
// ANCHOR_END: signoff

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
// `tapeout verify`: the self-checks, built into the binary.
pub mod verify;
// `--break`: plant a fault on purpose and watch a check catch it.
pub mod plant;
