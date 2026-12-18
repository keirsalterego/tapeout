//! Hand-drawn layouts for the checker tests.
//!
//! The checkers must be tested without the router: if both were wrong in the
//! same way, a test that routes a layout and then checks it would pass. So
//! the layouts here are drawn by hand, tile by tile, from the placement and
//! routing rules in the spec (BUILD.md §4.4 and §4.5), and every piece of
//! metal goes through [`apply`], the same injector the negative tests use to
//! damage them.

use crate::corrupt::{Edit, apply};
use crate::place::{Cell, Pin, Placement};
use crate::route::{Grid, Layer, Layout};
use crate::synth::{Gate, GateKind, NetId, Netlist};

/// An empty `w` × `h` layout with no cells and no pins: the canvas for the
/// small hand-made cases (and, at 0 × 0, the empty layout itself).
pub(crate) fn blank(w: usize, h: usize) -> Layout {
    Layout {
        placement: Placement {
            cells: vec![],
            io: vec![],
            width: w,
            height: h,
            top: 0,
            gap_x: vec![],
        },
        grid: Grid::new(w, h),
    }
}

/// A pin at `(x, y)` labelled with net `net`.
pub(crate) fn pin(x: usize, y: usize, net: usize) -> Pin {
    Pin {
        x,
        y,
        net: NetId(net),
    }
}

/// Draws one route through its corner points, the way the router describes
/// its wires: a horizontal run is M1, a vertical run is M2, and every
/// interior point gets a via, because that's where the route turns and so
/// changes layer. Each run is drawn link by link through [`apply`].
///
/// Every interior point must really be a corner; three points in a straight
/// line would put a via in the middle of a run.
pub(crate) fn wire(l: &mut Layout, corners: &[(usize, usize)]) {
    for run in corners.windows(2) {
        let [(x0, y0), (x1, y1)] = [run[0], run[1]];
        if y0 == y1 {
            for x in x0.min(x1)..x0.max(x1) {
                apply(
                    l,
                    &Edit::Link {
                        x,
                        y: y0,
                        layer: Layer::M1,
                        add: true,
                    },
                );
            }
        } else {
            for y in y0.min(y1)..y0.max(y1) {
                apply(
                    l,
                    &Edit::Link {
                        x: x0,
                        y,
                        layer: Layer::M2,
                        add: true,
                    },
                );
            }
        }
    }
    for &(x, y) in corners.iter().skip(1).take(corners.len().saturating_sub(2)) {
        apply(l, &Edit::Via { x, y, add: true });
    }
}

/// A two-input cell with its top-left tile at `(x, y)` and its pins where
/// §4.4 puts them: `A` at `(x, y)`, `B` at `(x, y + 2)`, `Y` at
/// `(x + 4, y + 1)`, labelled with `nets` in that order.
fn cell(gate: usize, kind: GateKind, x: usize, y: usize, nets: [usize; 3]) -> Cell {
    Cell {
        gate,
        kind,
        x,
        y,
        pins: vec![
            pin(x, y, nets[0]),
            pin(x, y + 2, nets[1]),
            pin(x + 4, y + 1, nets[2]),
        ],
    }
}

/// A netlist with the named inputs and the given two-input gates, numbered
/// as synthesis numbers them (inputs first, then one net per gate), whose
/// last gate drives the single output `out`. DRC only reads names from it.
fn netlist(inputs: &[&str], gates: &[(GateKind, [usize; 2])]) -> Netlist {
    let first = inputs.len();
    let gates: Vec<Gate> = gates
        .iter()
        .enumerate()
        .map(|(i, &(kind, ins))| Gate {
            kind,
            inputs: ins.map(NetId).to_vec(),
            output: NetId(first + i),
        })
        .collect();
    let net_count = first + gates.len();
    Netlist {
        inputs: inputs
            .iter()
            .enumerate()
            .map(|(i, s)| (s.to_string(), NetId(i)))
            .collect(),
        outputs: vec![("out".into(), NetId(net_count - 1))],
        gates,
        net_count,
    }
}

/// The hero, `(a&b)|~c`, laid out by hand: ND2(a, b) drives `n3`, and
/// ND2(n3, c) drives `out`, on a 23 × 11 die.
///
/// I derived every tile from the spec, not from the router. Four nets need
/// a top row (all but the root's output), so `top = 5`: rows 0–3 carry
/// `a`, `b`, `c` and `n3` in net-id order, and row 4, just above the cells,
/// carries no top-row wire. The routing gaps are 6, 4 and 1 tiles wide,
/// starting at columns 1, 12 and 21. In gap 0, column 1 holds no track,
/// columns 2–4 are the source tracks of `a`, `b`, `c` and columns 5–6 the
/// sink tracks of `a` and `b`; in gap 1, column 13 is `n3`'s source track and
/// columns 14–15 the sink tracks of `n3` and `c`. Drawn with the renderer's
/// glyphs (`▓` pin, `░` cell body, `●` via, `┼` a crossing without a via):
///
/// ```text
///    01234567890123456789012
///  0 ··●──●·················
///  1 ··│●─┼●················
///  2 ··││●┼┼────────●·······
///  3 ··│││││······●●│·······
///  4 ··│││││······│││·······
///  5 ▓─●││●┼▓░░░░·│●┼▓░░░░··
///  6 ···││·│░░░░▓─●·│░░░░▓─▓
///  7 ▓──●│·●▓░░░░···●▓░░░░··
///  8 ····│··················
///  9 ▓───●··················
/// 10 ·······················
/// ```
pub(crate) fn hero() -> (Layout, Netlist) {
    let n = netlist(
        &["a", "b", "c"],
        &[(GateKind::Nand2, [0, 1]), (GateKind::Nand2, [3, 2])],
    );
    let placement = Placement {
        cells: vec![
            cell(0, GateKind::Nand2, 7, 5, [0, 1, 3]),
            cell(1, GateKind::Nand2, 16, 5, [3, 2, 4]),
        ],
        io: vec![pin(0, 5, 0), pin(0, 7, 1), pin(0, 9, 2), pin(22, 6, 4)],
        width: 23,
        height: 11,
        top: 5,
        gap_x: vec![1, 12, 21],
    };
    let mut l = Layout {
        placement,
        grid: Grid::new(23, 11),
    };
    wire(&mut l, &[(0, 5), (2, 5), (2, 0), (5, 0), (5, 5), (7, 5)]);
    wire(&mut l, &[(0, 7), (3, 7), (3, 1), (6, 1), (6, 7), (7, 7)]);
    wire(&mut l, &[(0, 9), (4, 9), (4, 2), (15, 2), (15, 7), (16, 7)]);
    wire(
        &mut l,
        &[(11, 6), (13, 6), (13, 3), (14, 3), (14, 5), (16, 5)],
    );
    wire(&mut l, &[(20, 6), (22, 6)]);
    (l, n)
}

/// The smallest example, `~(a|b)`: one NR2 cell on a 13 × 7 die, derived
/// the same way as [`hero`]. `b`'s sink track crosses `a`'s pin access tile
/// at `(5, 3)` on M2, the crossing the pin contract allows.
///
/// ```text
///    0123456789012
///  0 ··●─●········
///  1 ··│●┼●·······
///  2 ··││││·······
///  3 ▓─●│●┼▓░░░░··
///  4 ···│·│░░░░▓─▓
///  5 ▓──●·●▓░░░░··
///  6 ·············
/// ```
pub(crate) fn nor() -> (Layout, Netlist) {
    let n = netlist(&["a", "b"], &[(GateKind::Nor2, [0, 1])]);
    let placement = Placement {
        cells: vec![cell(0, GateKind::Nor2, 6, 3, [0, 1, 2])],
        io: vec![pin(0, 3, 0), pin(0, 5, 1), pin(12, 4, 2)],
        width: 13,
        height: 7,
        top: 3,
        gap_x: vec![1, 11],
    };
    let mut l = Layout {
        placement,
        grid: Grid::new(13, 7),
    };
    wire(&mut l, &[(0, 3), (2, 3), (2, 0), (4, 0), (4, 3), (6, 3)]);
    wire(&mut l, &[(0, 5), (3, 5), (3, 1), (5, 1), (5, 5), (6, 5)]);
    wire(&mut l, &[(10, 4), (12, 4)]);
    (l, n)
}
