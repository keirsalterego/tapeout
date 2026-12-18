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
//! The placement algorithm itself (columns by logic depth, a compact spacing
//! that leaves exactly enough room for the router) arrives with the
//! placement task; this file starts with the data it produces, because the
//! router, the extractor, DRC and LVS all read it.
//!
//! # The contract with the router and the checkers
//!
//! [`Placement`] carries every pin's **net label**: which net the pin is
//! supposed to be on. The router draws wires between pins with equal labels
//! and never looks at the netlist. That's what makes `--break swap` honest:
//! it swaps two labels here, before routing, and only LVS (which compares the
//! drawn chip with the formula) can catch it.

use crate::synth::{GateKind, NetId};

/// A cell's width in tiles: input pins in column 0, body in columns 1–3,
/// output pin in column 4.
pub const CELL_W: usize = 5;

/// A cell's height in tiles: input A in row 0, the output Y in row 1,
/// input B in row 2 (an inverter uses only row 1, for both A and Y).
pub const CELL_H: usize = 3;

/// One connection point on the die: a tile position plus the net that is
/// supposed to arrive there.
///
/// Every pin is on the lower metal layer (M1) and is entered only from its
/// outward side: from the west for a cell input or a die output, from the
/// east for a cell output or a die input (spec §4.5, the pin contract).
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
