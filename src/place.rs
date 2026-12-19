//! Placement: deciding where every gate sits on the die.
//!
//! # What placement means here
//!
//! A chip is a flat rectangle of silicon, the **die**, and every gate is drawn
//! on it as a **cell**: a fixed rectangle with its connection points, the
//! **pins**, on its edges. Before any wire can be drawn, each cell needs a
//! spot on the die. Choosing those spots is placement.
//!
//! I model the die as a grid of square tiles. A cell is 5 tiles wide and 3
//! tiles tall: input pins on its left edge, the output pin on its right edge,
//! and its body in between (wires may not run through a body). The die's own
//! inputs are pins on its left border, and its outputs on its right border,
//! so signals flow from west to east, the way the schematic reads.
//!
//! Placement is the third stage of the pipeline, after synthesis and before
//! routing. It takes the [`Netlist`] synthesis built and hands the router a
//! [`Placement`]: every cell's corner, every pin with its net label, the die
//! size, and where each routing gap starts. Placement on a commercial chip is
//! an optimisation over millions of cells
//! (<https://en.wikipedia.org/wiki/Placement_(electronic_design_automation)>);
//! I have at most 8 cells, so I can use rules simple enough to check by hand,
//! chosen so that the router after me cannot fail.
//!
//! # Columns by logic depth
//!
//! A gate's **logic depth** is the number of gates on the longest path from a
//! die input to its output. A gate that reads only inputs has depth 1; a gate
//! that reads a depth-1 gate has depth 2; and so on. I put every gate in the
//! column numbered by its depth, so each gate reads only from columns to its
//! west, and every wire flows west to east, the way the schematic reads. No
//! wire ever has to double back.
//!
//! There is one exception. Each output's **root**, the gate that drives the
//! output, goes in the last column, L, even when its own depth is smaller,
//! stacked top to bottom in the order the formula names the outputs. Then
//! every die output pin can sit on the east edge, level with its root, and the
//! root reaches it with one straight wire. No other gate can end up there: a
//! gate that isn't a root feeds a deeper gate, so its depth is at most L − 1.
//!
//! For the hero `(a&b)|~c`, synthesis builds `ND2(a, b) → n3` (depth 1) and
//! `ND2(n3, c) → n4` (depth 2, the root), so the die has two cell columns.
//!
//! # Rows, and the barycenter sweeps
//!
//! In each column the cells stack from row `top` down, 4 rows apart: 3 rows of
//! cell and 1 empty row. The die inputs sit on the west edge from row `top`,
//! 2 rows apart, in name order. Electrically the spare rows aren't needed:
//! wires on the lower layer only join east and west, never across rows. They
//! keep the drawing readable, and every die size the tests pin assumes them.
//!
//! Which cell goes on top of a column changes neither whether routing works
//! nor how big the die is: the router's argument never looks at rows.
//! It does change how far the vertical wires run and how tidy the drawing is.
//! So I order the middle columns with the classic heuristic for drawing
//! layered graphs (Sugiyama, Tagawa and Toda, 1981;
//! <https://en.wikipedia.org/wiki/Layered_graph_drawing>): sort each column by
//! the **barycenter**, the mean row, of the pins the gate connects to in the
//! neighbouring columns, so that connected pins end up close in height. The
//! classic method alternates sweeps forward (over the pins that drive each
//! gate) and backward (over the pins each gate drives). Here one backward
//! sweep gives the same answer as any number of them, because the last column
//! never moves; the docs on `barycenter` say why.
//!
//! # Gaps exactly as wide as the router needs
//!
//! Between two columns of cells lies a **gap**, the free band the wires run
//! in. The router (next stage) gives every wire private vertical **tracks**
//! in the gaps, so a gap must be wide enough for all of them. I size each gap
//! from its **demand**: one track for every net that leaves column g and one
//! for every net that arrives in column g + 1, plus one spare column next to
//! the west pins, where wires leave the pins. Only the nets that climb to the
//! top margin, the **top-routed** nets (all of them except an output's own
//! net, which runs straight east), use tracks, so the last gap's demand is 0.
//!
//! The hero has four top-routed nets, `a b c n3`, so the top margin holds 4
//! private rows and 1 empty one: `top` is 5. Gap 0 has a, b and c leaving the
//! die inputs and a and b arriving at the first NAND: demand 5, 6 tiles wide.
//! Gap 1 has n3 leaving and n3 and c arriving at the root: demand 3, 4 wide.
//! The last gap only carries the root's output: 1 wide. With the input and
//! output columns and two cells 5 wide, the die is 1 + 6 + 5 + 4 + 5 + 1 + 1
//! = 23 tiles wide. It is 11 rows tall: 5 rows of margin, 5 rows for the three
//! inputs (2 apart), and one empty row at the bottom.
//!
//! I rejected the obvious alternative, one fixed gap width for every design.
//! Any fixed width is either too narrow for some netlist, and then the router
//! could fail, or wider than most need. Sizing from demand makes routing
//! impossible to fail at the smallest width that guarantees it.
//!
//! # The contract with the router and the checkers
//!
//! [`Placement`] carries every pin's **net label**: which net the pin is
//! supposed to be on. The router draws wires between pins with equal labels
//! and never looks at the netlist. That's what makes `--break swap` honest:
//! it swaps two labels here, before routing, and only LVS (which compares the
//! drawn chip with the formula) can catch it.
//!
//! What the rest of the crate relies on:
//!
//! - `cells[g]` implements gate g, with its pins in pin order (`A`, `B`, `Y`)
//!   at the positions [`Cell`] shows, labelled with the gate's own nets.
//! - Cells never overlap, and each keeps at least one free tile on every side
//!   inside the die.
//! - `io` holds the die inputs in netlist order, then the die outputs in
//!   formula order, each output on its root's `Y` row.
//! - Gap g starts at `gap_x[g]` and is exactly its demand plus one tile wide,
//!   which is the number of tracks the router puts there.
//! - The same netlist always gives the same placement: no hashing, no
//!   floating point, and every tie goes to the lower gate index.

use crate::synth::{Gate, GateKind, NetId, Netlist};

/// A cell's width in tiles: input pins in column 0, body in columns 1–3,
/// output pin in column 4.
pub const CELL_W: usize = 5;

/// A cell's height in tiles: input A in row 0, the output Y in row 1,
/// input B in row 2 (an inverter uses only row 1, for both A and Y).
pub const CELL_H: usize = 3;

/// Rows from one cell's top edge to the next one down in the same column: the
/// cell's 3 rows and 1 empty row. The empty row is for the eye, not the
/// electricity (M1 wires on neighbouring rows never connect): it keeps one
/// cell's B pin and the next cell's A pin from sitting on adjacent rows.
const CELL_PITCH: usize = CELL_H + 1;

/// Rows between neighbouring die input pins: one empty row between two input
/// wires, matching the A and B pins of a cell, which are also 2 rows apart.
const INPUT_PITCH: usize = 2;

/// The row of a cell's output pin Y below its top edge: the middle row.
const OUTPUT_ROW: usize = 1;

/// One connection point on the die: a tile position plus the net that is
/// supposed to arrive there.
///
/// Every pin is on the lower metal layer (M1) and is entered only from its
/// outward side: from the west for a cell input or a die output, from the east
/// for a cell output or a die input (the pin contract in the router's docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    /// Column of the pin's tile, counted from the die's west edge.
    pub x: usize,
    /// Row of the pin's tile, counted from the die's north edge.
    pub y: usize,
    /// The net this pin is labelled with: the net the router connects it to,
    /// and the net DRC expects to find there.
    pub net: NetId,
}

/// One placed gate: a [`CELL_W`] × [`CELL_H`] rectangle with its pins.
///
/// Pins are stored in pin order: `A`, then `B` (two-input cells only), then
/// the output `Y`, always last. Positions, with `(x, y)` the cell's top-left
/// tile:
///
/// ```text
///   two-input cell        inverter
///   A . . . .             . . . . .
///   . . . . Y             A . . . Y
///   B . . . .             . . . . .
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The index of the netlist gate this cell implements. Cells are stored
    /// in gate order, so `cells[g].gate == g`.
    pub gate: usize,
    /// The standard cell drawn here. I keep it on the cell, not only in the
    /// netlist, so the layout is a self-contained drawing: LVS reads gate
    /// kinds from the cells it finds, the way a real extractor recognises
    /// cell instances in the layout.
    pub kind: GateKind,
    /// Column of the cell's top-left tile.
    pub x: usize,
    /// Row of the cell's top-left tile.
    pub y: usize,
    /// The pins in pin order: `A`, (`B`), `Y`.
    pub pins: Vec<Pin>,
}

impl Cell {
    /// The input pins, in order (`A`, then `B` if any).
    #[must_use]
    pub fn inputs(&self) -> &[Pin] {
        self.pins.split_last().map_or(&[], |(_, inputs)| inputs)
    }

    /// The output pin `Y`, which is always the last pin.
    #[must_use]
    pub fn output(&self) -> Option<&Pin> {
        self.pins.last()
    }

    /// The pin names in the order of [`Cell::pins`], for messages such as
    /// `cell 0 (ND2) pin A`.
    #[must_use]
    pub fn pin_names(&self) -> &'static [&'static str] {
        if self.kind.arity() == 1 {
            &["A", "Y"]
        } else {
            &["A", "B", "Y"]
        }
    }

    /// Whether tile `(x, y)` lies inside this cell's rectangle, pins included.
    #[must_use]
    pub fn contains(&self, x: usize, y: usize) -> bool {
        (self.x..self.x + CELL_W).contains(&x) && (self.y..self.y + CELL_H).contains(&y)
    }
}

/// Where everything sits on the die, and how big the die is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    /// One cell per netlist gate, in gate order.
    pub cells: Vec<Cell>,
    /// The die's own pins: the inputs first (on the west edge, column 0,
    /// at rows `top + 2i`, in netlist input order), then the outputs (on the
    /// east edge, column `width - 1`, each on the row of its driving cell's
    /// `Y` pin, in formula order).
    pub io: Vec<Pin>,
    /// Die width in tiles.
    pub width: usize,
    /// Die height in tiles.
    pub height: usize,
    /// The number of rows above the cells, reserved for the router's
    /// horizontal tracks. Cells start at row `top`.
    pub top: usize,
    /// `gap_x[g]` is the first column of routing gap `g`, the free band
    /// between cell column `g` and cell column `g + 1` (column 0 holds the
    /// die inputs).
    pub gap_x: Vec<usize>,
}

// ANCHOR: place
/// Places every gate of `n` on a die sized exactly for the router.
///
/// The steps, in order: put each gate in the column of its logic depth, with
/// every root in the last column (`columns`); count the router's top rows
/// to find `top`; order each middle column by the barycenter sweeps
/// (`barycenter`); size every gap from its routing demand (`gap_demand`)
/// and add up the die; then write out the cells and the die pins. The module
/// docs walk through all of it on the hero.
///
/// It cannot fail and returns no `Result`: every netlist synthesis can build
/// has a placement. Each step is a few passes over at most 8 gates and 12
/// nets, so I never had a reason to make any of it clever.
#[must_use]
pub fn place(n: &Netlist) -> Placement {
    let mut stacks = columns(n);
    // One private row in the top margin for every net except a root's
    // output, plus one empty row between those rows and the first cells.
    let top = (0..n.net_count).filter(|&m| routed(n, NetId(m))).count() + 1;
    barycenter(n, &mut stacks, top);
    // ANCHOR: die_size
    // Walk west to east: column 0 holds the die inputs, then each gap is its
    // demand plus one tile wide, then a column of cells, and after the last
    // gap the column of die outputs. Gap g is followed by cell column g + 1,
    // which doesn't exist after the last gap.
    let (mut gap_x, mut cell_x, mut x) = (Vec::new(), vec![0; stacks.len()], 1);
    for (g, demand) in gap_demand(n, &stacks).into_iter().enumerate() {
        gap_x.push(x);
        x += demand + 1;
        if let Some(cx) = cell_x.get_mut(g + 1) {
            *cx = x;
            x += CELL_W;
        }
    }
    let width = x + 1;
    // Tall enough for the tallest stack (m cells and the m − 1 spare rows
    // between them) and for the die inputs (2 rows apart), plus one empty row
    // at the bottom.
    let tallest = stacks.iter().map(Vec::len).max().unwrap_or(0);
    let body = (CELL_PITCH * tallest).max(INPUT_PITCH * n.inputs.len());
    let height = top + body.saturating_sub(1) + 1;
    // ANCHOR_END: die_size
    let cells = cells(n, &stacks, &cell_x, top);
    let mut io = Vec::with_capacity(n.inputs.len() + n.outputs.len());
    for (i, &(_, net)) in n.inputs.iter().enumerate() {
        let (x, y) = (0, top + INPUT_PITCH * i);
        io.push(Pin { x, y, net });
    }
    // Each die output sits level with its root's Y pin, so the root reaches it
    // with one straight wire. Every output has a root (synthesis rejects a
    // bare wire), so the `top` fallback is never used.
    for &(_, net) in &n.outputs {
        let root = cells.iter().filter_map(Cell::output).find(|q| q.net == net);
        let (x, y) = (width - 1, root.map_or(top, |q| q.y));
        io.push(Pin { x, y, net });
    }
    Placement {
        cells,
        io,
        width,
        height,
        top,
        gap_x,
    }
}
// ANCHOR_END: place

/// Writes out one [`Cell`] per gate, in gate order, from the final stacking:
/// the cell in slot s of column c has its corner at `(cell_x[c], top + 4s)`,
/// and its pins at the fixed spots on its edges (see [`Cell`]).
fn cells(n: &Netlist, stacks: &[Vec<usize>], cell_x: &[usize], top: usize) -> Vec<Cell> {
    let mut corner = vec![(0, 0); n.gates.len()];
    for (stack, &cx) in stacks.iter().zip(cell_x) {
        for (slot, &g) in stack.iter().enumerate() {
            corner[g] = (cx, top + CELL_PITCH * slot);
        }
    }
    let placed = n.gates.iter().zip(corner).enumerate();
    placed
        .map(|(g, (gate, (x, y)))| {
            let inputs = gate.inputs.iter().zip(input_rows(gate.kind));
            let mut pins: Vec<Pin> = inputs.map(|(&net, dy)| Pin { x, y: y + dy, net }).collect();
            pins.push(Pin {
                x: x + CELL_W - 1,
                y: y + OUTPUT_ROW,
                net: gate.output,
            });
            Cell {
                gate: g,
                kind: gate.kind,
                x,
                y,
                pins,
            }
        })
        .collect()
}

/// Whether net `m` is **top-routed**: every net is, except an output's own
/// net, which runs straight from its root to the die edge.
fn routed(n: &Netlist, m: NetId) -> bool {
    n.outputs.iter().all(|(_, o)| *o != m)
}

/// The rows of a cell's input pins below its top edge, in pin order: A on
/// row 0 and B on row 2, or an inverter's only input on row 1, level with Y.
fn input_rows(kind: GateKind) -> &'static [usize] {
    if kind.arity() == 1 { &[1] } else { &[0, 2] }
}

// ANCHOR: columns
/// Sorts the gates into columns by logic depth, and returns each column's
/// gates top to bottom in their starting order.
///
/// Index 0 is the die-input column and holds no gates; index L is the last
/// column. A gate's depth is one more than the deepest gate it reads (inputs
/// count as depth 0), found in one pass because gates come in topological
/// order. Each output's root goes in the last column in the order the formula
/// names the outputs; every other gate goes in the column of its depth, in
/// gate order. A non-root gate is never deeper than L − 1: it feeds a gate
/// that is deeper still.
fn columns(n: &Netlist) -> Vec<Vec<usize>> {
    let mut depth = vec![0; n.net_count];
    for gate in &n.gates {
        let deepest = gate
            .inputs
            .iter()
            .filter_map(|m| depth.get(m.0).copied())
            .max();
        if let Some(d) = depth.get_mut(gate.output.0) {
            *d = 1 + deepest.unwrap_or(0);
        }
    }
    let depth_of = |g: &Gate| depth.get(g.output.0).copied().unwrap_or(0);
    let last = n.gates.iter().map(depth_of).max().unwrap_or(0);
    let mut stacks = vec![Vec::new(); last + 1];
    // Both indices below are in range: `last` is the largest depth, and
    // `stacks` has `last + 1` columns.
    for (_, m) in &n.outputs {
        stacks[last].extend(n.gates.iter().position(|g| g.output == *m));
    }
    for (g, gate) in n.gates.iter().enumerate() {
        if routed(n, gate.output) {
            stacks[depth_of(gate)].push(g);
        }
    }
    stacks
}
// ANCHOR_END: columns

// ANCHOR: gap_demand
/// The routing demand of every gap: how many private vertical tracks the
/// router will put in it.
///
/// Gap g lies between column g and column g + 1. Its demand is the number of
/// top-routed nets driven from column g (each needs a source track to climb
/// to its top row) plus the number of distinct top-routed nets with a sink in
/// column g + 1 (each needs a sink track to come down to its pins). A net
/// that is driven from column g and read in column g + 1 counts twice: it
/// climbs on one track and comes down on another, because its top row is the
/// only horizontal wire it owns. The last gap's demand is 0: only roots are
/// driven from column L, and they need no track.
fn gap_demand(n: &Netlist, stacks: &[Vec<usize>]) -> Vec<usize> {
    let gates = |c: usize| stacks.get(c).into_iter().flatten().map(|&g| &n.gates[g]);
    (0..stacks.len())
        .map(|g| {
            // Column 0 drives the die inputs, which are always top-routed
            // (an output that is just an input is rejected by synthesis).
            let sources = if g == 0 {
                n.inputs.len()
            } else {
                gates(g).filter(|gate| routed(n, gate.output)).count()
            };
            // Gate inputs are always top-routed: a root's output feeds only
            // its die pin. Past the last column there are no gates, so the
            // die outputs add nothing here.
            let mut sinks: Vec<NetId> = gates(g + 1).flat_map(|gate| gate.inputs.clone()).collect();
            sinks.sort_unstable();
            sinks.dedup();
            sources + sinks.len()
        })
        .collect()
}
// ANCHOR_END: gap_demand

// ANCHOR: barycenter
/// Reorders the gates in columns L − 1 down to 1 by the barycenter of their
/// sinks: the mean row of the input pins each gate's output drives.
///
/// The sweep runs east to west, and a column is re-stacked as soon as it is
/// sorted, so the column to its west is keyed by rows that are already
/// final. Equal means go to the lower gate index. Columns 0 and L never move:
/// the die inputs are in name order, and the roots are in output order.
///
/// Why one backward sweep and not the four alternating sweeps the classic
/// method (and my first design) describes: my first version ran all four, and
/// while writing it up I worked out that the first three could never change
/// the result. They can't, for a simple reason. A backward sweep keys column c
/// only by rows in columns east of it, which this same sweep has already
/// fixed, all the way back to the roots' column, which never moves; and ties
/// go to the gate index, not to the previous order. So the last backward sweep
/// reaches the same order from any starting order, and the earlier sweeps were
/// dead work.
///
/// Means are compared exactly, as fractions, by cross-multiplying
/// (a/b < c/d ⇔ a·d < c·b), so there is no floating point and no rounding
/// to make two platforms disagree.
fn barycenter(n: &Netlist, stacks: &mut [Vec<usize>], top: usize) {
    let last = stacks.len().saturating_sub(1);
    for c in (1..last).rev() {
        let sink = sink_rows(n, stacks, top);
        // (sum of rows, number of rows, gate). Outside the last column every
        // gate drives exactly one sink (there is no gate sharing), so the
        // count is never 0; `max(1)` keeps the order total even if it were.
        let mut keyed: Vec<(usize, usize, usize)> = stacks[c]
            .iter()
            .map(|&g| {
                let rows = sink.get(n.gates[g].output.0).map_or(&[][..], Vec::as_slice);
                (rows.iter().sum(), rows.len().max(1), g)
            })
            .collect();
        keyed.sort_by(|a, b| (a.0 * b.1).cmp(&(b.0 * a.1)).then(a.2.cmp(&b.2)));
        stacks[c] = keyed.into_iter().map(|(.., g)| g).collect();
    }
}
// ANCHOR_END: barycenter

/// For the current stacking, the rows of the cell input pins each net
/// drives, indexed by net id.
fn sink_rows(n: &Netlist, stacks: &[Vec<usize>], top: usize) -> Vec<Vec<usize>> {
    let mut sink = vec![Vec::new(); n.net_count];
    for stack in stacks {
        for (slot, &g) in stack.iter().enumerate() {
            let gate = &n.gates[g];
            let y = top + CELL_PITCH * slot;
            for (m, dy) in gate.inputs.iter().zip(input_rows(gate.kind)) {
                if let Some(s) = sink.get_mut(m.0) {
                    s.push(y + dy);
                }
            }
        }
    }
    sink
}

/// Netlists built by hand, so placement and routing can be tested before
/// synthesis exists.
///
/// Each one follows the synthesis rules exactly: inputs are
/// the sorted variable names, nets `0..k`; gate `i` drives net `k + i`; gates
/// come out in post-order, left operand first, roots in the order the formula
/// names the outputs; and every polarity choice comes from the dual-polarity
/// costs with synthesis's tie rules. The derivation sits on each function, so a
/// reader can redo it. Synthesis builds exactly these netlists from the
/// formulas named here, and `synth_matches_hand_fixtures` checks that it
/// does: if the two ever differ, one of them misread the rules.
#[cfg(test)]
pub(crate) mod fixtures {
    use crate::rng::Rng;
    use crate::synth::{Gate, GateKind, NetId, Netlist};
    use GateKind::{Inv, Nand2, Nor2, Xor2};

    /// Builds a netlist numbered the way synthesis numbers it, from a compact
    /// notation that reads like the derivations below. `inputs` lists the
    /// input names, which get nets `0..k` in order. `gates` lists the gates
    /// in emission order as a cell label and the input nets it reads
    /// (`"ND2 0 1, INV 3"`); gate `i` drives net `k + i`. `outputs` pairs
    /// each output name with the net that drives it (`"s 2, co 4"`).
    pub(crate) fn netlist(inputs: &str, gates: &str, outputs: &str) -> Netlist {
        let names: Vec<&str> = inputs.split(' ').collect();
        let k = names.len();
        let gates: Vec<Gate> = gates
            .split(", ")
            .enumerate()
            .map(|(i, g)| {
                let mut words = g.split(' ');
                let label = words.next().unwrap();
                let kind = [Inv, Nand2, Nor2, Xor2]
                    .into_iter()
                    .find(|k| k.label() == label);
                let inputs = words.map(|w| NetId(w.parse().unwrap())).collect();
                Gate {
                    kind: kind.unwrap(),
                    inputs,
                    output: NetId(k + i),
                }
            })
            .collect();
        let outputs = outputs.split(", ").map(|o| {
            let (name, m) = o.split_once(' ').unwrap();
            (name.to_string(), NetId(m.parse().unwrap()))
        });
        Netlist {
            inputs: names
                .iter()
                .enumerate()
                .map(|(i, s)| ((*s).to_string(), NetId(i)))
                .collect(),
            outputs: outputs.collect(),
            net_count: k + gates.len(),
            gates,
        }
    }

    /// The hero, `(a&b)|~c`. The root is an OR, cheapest as a NAND of its
    /// operands' complements: `~(a&b)` is one NAND (cost 1) and `~~c` is `c`
    /// itself (cost 0), total 2, against 4 for a NOR plus an inverter.
    /// Post-order emits `ND2(a, b) → n3`, then the root `ND2(n3, c) → n4`.
    pub(crate) fn hero() -> Netlist {
        netlist("a b c", "ND2 0 1, ND2 3 2", "out 4")
    }

    /// `~(a|b)`: the NOT of an OR is the OR's negative polarity, one NOR
    /// (cost 1). `NR2(a, b) → n2`.
    pub(crate) fn nor() -> Netlist {
        netlist("a b", "NR2 0 1", "out 2")
    }

    /// `a&~b|c^d`. The root OR costs 5 either way: a NAND of the complements
    /// (2 + 2 + 1) or a NOR plus an inverter (4 + 1); the direct gate wins the
    /// tie. `~(a&~b)` is `NAND(a, INV(b))`, cost 2. `~(c^d)` costs 2 as an XOR
    /// with one operand inverted, and the XOR tie rule inverts the right one:
    /// `XR2(c, INV(d))`. Post-order: `INV(b) → n4`, `ND2(a, n4) → n5`,
    /// `INV(d) → n6`, `XR2(c, n6) → n7`, `ND2(n5, n7) → n8`.
    pub(crate) fn mixed() -> Netlist {
        netlist(
            "a b c d",
            "INV 1, ND2 0 4, INV 3, XR2 2 6, ND2 5 7",
            "out 8",
        )
    }

    /// `a & 0 | b & c`. Folding turns `a & 0` into `0` and `0 | b&c` into
    /// `b & c`, so `a` disappears and the inputs are `b, c`. An AND in positive
    /// polarity costs 2 as an inverted NAND (a NOR of complements costs 3):
    /// `ND2(b, c) → n2`, `INV(n2) → n3`.
    pub(crate) fn folded() -> Netlist {
        netlist("b c", "ND2 0 1, INV 2", "out 3")
    }

    /// The mux, `y = s&a | ~s&b`, inputs `a b s`. The root OR is a NAND of
    /// complements: `~(s&a)` is `NAND(s, a)` (1), and `~(~s&b)` is
    /// `NAND(INV(s), b)` (2, beating the inverter fallback at 3); total 4.
    /// Post-order: `ND2(s, a) → n3`, `INV(s) → n4`, `ND2(n4, b) → n5`,
    /// `ND2(n3, n5) → n6`.
    pub(crate) fn mux() -> Netlist {
        netlist("a b s", "ND2 2 0, INV 2, ND2 4 1, ND2 3 5", "y 6")
    }

    /// Majority, `y = a&b | a&c | b&c`, parsed as `(a&b | a&c) | b&c`. The
    /// inner OR is cheapest positive as `NAND(NAND(a,b), NAND(a,c))` (3); the
    /// root needs it negative, where an inverter on that (4) beats a NOR of two
    /// inverted NANDs (5). The root is a NAND of complements, 4 + 1 + 1 = 6.
    /// Post-order: `ND2(a, b) → n3`, `ND2(a, c) → n4`, `ND2(n3, n4) → n5`,
    /// `INV(n5) → n6`, `ND2(b, c) → n7`, `ND2(n6, n7) → n8`.
    pub(crate) fn majority() -> Netlist {
        netlist(
            "a b c",
            "ND2 0 1, ND2 0 2, ND2 3 4, INV 5, ND2 1 2, ND2 6 7",
            "y 8",
        )
    }

    /// The half adder, `s = a^b; co = a&b`, synthesised output by output over
    /// shared input nets: `XR2(a, b) → n2` for `s`, then `ND2(a, b) → n3` and
    /// `INV(n3) → n4` for `co` (no sharing between outputs, so no CSE).
    pub(crate) fn half_adder() -> Netlist {
        netlist("a b", "XR2 0 1, ND2 0 1, INV 3", "s 2, co 4")
    }

    /// The 6-gate full adder, `s = a^b^c; co = a&b | c&(a^b)`. `s` is
    /// `XR2(XR2(a, b), c)`, both operands positive (cost 2). `co` is a NAND of
    /// complements: `NAND(a, b)` (1) and `NAND(c, XR2(a, b))` (2), plus the
    /// root, 4; the XOR is built again, since nothing is shared. Post-order:
    /// `XR2(a, b) → n3`, `XR2(n3, c) → n4`, `ND2(a, b) → n5`,
    /// `XR2(a, b) → n6`, `ND2(c, n6) → n7`, `ND2(n5, n7) → n8`.
    pub(crate) fn adder6() -> Netlist {
        netlist(
            "a b c",
            "XR2 0 1, XR2 3 2, ND2 0 1, XR2 0 1, ND2 2 6, ND2 5 7",
            "s 4, co 8",
        )
    }

    /// The 8-gate full adder, `s = a^b^c; co = a&b | a&c | b&c`: the two
    /// XORs of [`adder6`], then the six gates of [`majority`] renumbered after
    /// them: `ND2(a, b) → n5`, `ND2(a, c) → n6`, `ND2(n5, n6) → n7`,
    /// `INV(n7) → n8`, `ND2(b, c) → n9`, `ND2(n8, n9) → n10`.
    pub(crate) fn adder8() -> Netlist {
        netlist(
            "a b c",
            "XR2 0 1, XR2 3 2, ND2 0 1, ND2 0 2, ND2 5 6, INV 7, ND2 1 2, ND2 8 9",
            "s 4, co 10",
        )
    }

    /// Every fixture: the six `EXAMPLES` in their order, then the half adder
    /// and both full adders.
    pub(crate) fn all() -> Vec<Netlist> {
        vec![
            hero(),
            nor(),
            mixed(),
            folded(),
            mux(),
            majority(),
            half_adder(),
            adder6(),
            adder8(),
        ]
    }

    /// A random netlist of the shape synthesis produces: 1 to 4 inputs, 1 to
    /// 8 gates of any kinds, 1 or 2 outputs. Each output is a random tree of
    /// gates, so every gate output feeds exactly one gate (no sharing) and
    /// only the inputs fan out. It is written in [`netlist`]'s notation, so
    /// it is numbered the way synthesis numbers nets. Synthesis never leaves
    /// an input unread (folding drops it), so a draw that does is redrawn.
    pub(crate) fn random(rng: &mut Rng) -> Netlist {
        loop {
            let k = 1 + rng.below(4) as usize;
            let total = 1 + rng.below(8) as usize;
            let two = total > 1 && rng.below(2) == 1;
            let first = if two {
                1 + rng.below(total as u64 - 1) as usize
            } else {
                total
            };
            let mut gates = Vec::new();
            let y = tree(rng, k, first, &mut gates);
            let outputs = if two {
                format!("y {y}, z {}", tree(rng, k, total - first, &mut gates))
            } else {
                format!("out {y}")
            };
            let n = netlist(&"a b c d"[..2 * k - 1], &gates.join(", "), &outputs);
            if (0..k).all(|i| n.gates.iter().any(|g| g.inputs.contains(&NetId(i)))) {
                return n;
            }
        }
    }

    /// Writes a random tree of exactly `size` gates over `k` inputs into
    /// `gates`, children first, and returns the tree's net: a random input
    /// when `size` is 0, else its root gate's output, numbered after the
    /// inputs in emission order.
    fn tree(rng: &mut Rng, k: usize, size: usize, gates: &mut Vec<String>) -> usize {
        if size == 0 {
            return rng.below(k as u64) as usize;
        }
        let label = ["INV", "ND2", "NR2", "XR2"][rng.below(4) as usize];
        let gate = if label == "INV" {
            format!("INV {}", tree(rng, k, size - 1, gates))
        } else {
            let left = rng.below(size as u64) as usize;
            let a = tree(rng, k, left, gates);
            format!("{label} {a} {}", tree(rng, k, size - 1 - left, gates))
        };
        gates.push(gate);
        k + gates.len() - 1
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;
    use crate::generate::DEFAULT_SEED;
    use crate::rng::Rng;

    /// A two-input cell's pins split into inputs A, B and output Y, and its
    /// rectangle covers exactly 5 × 3 tiles from its corner.
    #[test]
    fn cell_pins_and_extent() {
        let pin = |x, y, n| Pin {
            x,
            y,
            net: NetId(n),
        };
        let cell = Cell {
            gate: 0,
            kind: GateKind::Nand2,
            x: 4,
            y: 3,
            pins: vec![pin(4, 3, 0), pin(4, 5, 1), pin(8, 4, 3)],
        };
        assert_eq!(cell.inputs().len(), 2);
        assert_eq!(cell.output().map(|p| p.net), Some(NetId(3)));
        assert_eq!(cell.pin_names(), ["A", "B", "Y"]);
        assert!(cell.contains(4, 3) && cell.contains(8, 5));
        assert!(!cell.contains(9, 4) && !cell.contains(4, 6) && !cell.contains(3, 3));
    }

    /// A gate sits in the column after the gates it reads. In the hero, the
    /// root NAND reads the first NAND's output, so it is further east.
    #[test]
    fn columns_follow_depth() {
        let p = place(&hero());
        assert!(p.cells[1].x > p.cells[0].x);
    }

    /// No two cells overlap, and every cell keeps a free tile on all four
    /// sides inside the die, on every fixture. The router counts on both: a
    /// wire may never cross a cell body, and the edges hold only the die pins.
    #[test]
    fn no_overlap_and_in_bounds() {
        for n in all() {
            let p = place(&n);
            for (i, a) in p.cells.iter().enumerate() {
                assert!(a.x >= 1 && a.y >= 1, "cell {i} touches the edge: {p:?}");
                assert!(
                    a.x + CELL_W < p.width && a.y + CELL_H < p.height,
                    "cell {i}: {p:?}"
                );
                for (j, b) in p.cells.iter().enumerate().skip(i + 1) {
                    let apart = a.x + CELL_W <= b.x
                        || b.x + CELL_W <= a.x
                        || a.y + CELL_H <= b.y
                        || b.y + CELL_H <= a.y;
                    assert!(apart, "cells {i} and {j} overlap: {p:?}");
                }
            }
        }
    }

    /// Input pins sit on a cell's west edge (A on row 0 and B on row 2, or an
    /// inverter's A on row 1), the output on its east edge on row 1, and each
    /// pin carries the net its gate reads or drives, in pin order.
    #[test]
    fn pins_on_cell_edges() {
        for n in all() {
            for c in place(&n).cells {
                let gate = &n.gates[c.gate];
                let rows: Vec<usize> = c.inputs().iter().map(|q| q.y - c.y).collect();
                let want: &[usize] = if c.kind == GateKind::Inv {
                    &[1]
                } else {
                    &[0, 2]
                };
                assert_eq!(rows, want, "cell {}", c.gate);
                assert!(c.inputs().iter().all(|q| q.x == c.x), "cell {}", c.gate);
                let nets: Vec<NetId> = c.inputs().iter().map(|q| q.net).collect();
                assert_eq!(nets, gate.inputs, "cell {}", c.gate);
                let y = c.output().map(|q| (q.x, q.y, q.net));
                assert_eq!(y, Some((c.x + 4, c.y + 1, gate.output)), "cell {}", c.gate);
            }
        }
    }

    /// The half adder's roots (`XR2 → s` is shallower than `INV → co`) both go
    /// in the last column, `s` above `co` because the formula names it first,
    /// and each die output pin sits on the east edge, on its root's `Y` row.
    #[test]
    fn roots_in_last_column() {
        let p = place(&half_adder());
        let last = p.cells.iter().map(|c| c.x).max();
        let (s, co) = (&p.cells[0], &p.cells[2]);
        assert_eq!((Some(s.x), Some(co.x)), (last, last));
        assert!(s.y < co.y);
        let outs: Vec<(usize, usize)> = p.io[2..].iter().map(|q| (q.x, q.y)).collect();
        assert_eq!(outs, [(p.width - 1, s.y + 1), (p.width - 1, co.y + 1)]);
    }

    /// Die sizes I worked out by hand from the placement and routing rules,
    /// before this code existed. Agreeing with a count made without the code,
    /// on five designs, pins the demand count and the height rule.
    #[test]
    fn die_sizes_match_model() {
        let size = |n: Netlist| {
            let p = place(&n);
            (p.width, p.height)
        };
        assert_eq!(size(hero()), (23, 11));
        assert_eq!(size(mux()), (33, 15));
        assert_eq!(size(majority()), (43, 21));
        assert_eq!(size(adder6()), (36, 20));
        assert_eq!(size(adder8()), (46, 26));
    }

    /// Placing the same netlist twice gives the same placement: every later
    /// stage, and every snapshot, depends on it.
    #[test]
    fn place_deterministic() {
        for n in all() {
            assert_eq!(place(&n), place(&n));
        }
    }

    /// The hero placed by hand from the rules above. Four top-routed nets (`a
    /// b c n3`) make `top` 5. Gap 0 carries a, b, c out and a, b in (demand 5,
    /// 6 wide); gap 1 carries n3 out and n3, c in (demand 3, 4 wide); the last
    /// gap only passes the root's output (1 wide).
    #[test]
    fn hero_placement_by_hand() {
        let p = place(&hero());
        assert_eq!((p.top, &p.gap_x[..]), (5, &[1, 12, 21][..]));
        let corners: Vec<(usize, usize)> = p.cells.iter().map(|c| (c.x, c.y)).collect();
        assert_eq!(corners, [(7, 5), (16, 5)]);
        let io: Vec<(usize, usize, usize)> = p.io.iter().map(|q| (q.x, q.y, q.net.0)).collect();
        assert_eq!(io, [(0, 5, 0), (0, 7, 1), (0, 9, 2), (22, 6, 4)]);
    }

    /// The barycenter sweep reorders a column. In the 6-gate adder, column 1
    /// holds `XR2 → n3`, `ND2 → n5` and `XR2 → n6`, all reading a and b, and
    /// their sinks differ: n3 feeds the `s` root's A (row 8), n6 feeds the
    /// column-2 NAND's B (row 10), n5 feeds the `co` root's A (row 12). So the
    /// backward sweep stacks gates 0, 3, 2, where gate order alone would give
    /// 0, 2, 3.
    #[test]
    fn barycenter_orders_by_sink_rows() {
        let p = place(&adder6());
        let y = |g: usize| p.cells[g].y;
        assert_eq!((y(0), y(3), y(2)), (8, 12, 16));
    }

    /// Every column between the first and the last is stacked in the order
    /// of its gates' sinks, and each of those gates has exactly one sink,
    /// as [`barycenter`] assumes. The adder above has sinks two rows apart;
    /// random netlists also put two gates on the A and B pins of one cell,
    /// one row apart, where an off-by-one in the comparison would swap them.
    #[test]
    fn every_column_follows_its_sinks() {
        let mut rng = Rng::new(DEFAULT_SEED);
        let randoms = (0..300).map(|_| random(&mut rng));
        for (i, n) in all().into_iter().chain(randoms).enumerate() {
            let p = place(&n);
            let mut stacks = columns(&n);
            for stack in &mut stacks {
                stack.sort_by_key(|&g| p.cells[g].y);
            }
            let sink = sink_rows(&n, &stacks, p.top);
            let last = stacks.len().saturating_sub(1);
            for stack in stacks.iter().take(last).skip(1) {
                let rows: Vec<usize> = stack
                    .iter()
                    .map(|&g| match sink[n.gates[g].output.0][..] {
                        [row] => row,
                        ref rows => panic!("netlist {i}: gate {g} has sinks {rows:?}"),
                    })
                    .collect();
                assert!(rows.is_sorted(), "netlist {i}: {rows:?}");
            }
        }
    }
}
