//! Breaking layouts on purpose: the one edit injector every negative test
//! uses.
//!
//! # Why a checker needs a saboteur
//!
//! A checker that has only ever seen clean layouts has proved nothing. DRC
//! (design rule checking, the check of the metal against the wiring rules)
//! returning "0 violations" on everything the router draws looks the same
//! whether DRC is right or whether it never looks at anything. The only way
//! to know it works is to damage a layout in a known way and watch it
//! complain. Chip teams do the same thing with their own rule decks (the
//! rule files their checkers run): they keep a library of deliberately
//! broken test layouts, one per rule, and every version of the checker has
//! to flag each one.
//!
//! This module is that saboteur. It knows how to make four kinds of damage,
//! the [`Edit`] variants, and [`apply`] is the only way anything outside the
//! router changes a finished layout. The negative tests go through it, and
//! so do the `--break` flag and the corruption sweep, so "DRC catches a cut
//! wire" means the same cut everywhere. That's also why the grid's mutable
//! access is crate-private: no caller outside the crate can poke tiles by
//! hand and build a fault no real edit could make (the router's own tests
//! do set tiles, to check the router).
//!
//! # Edits work on links, not on bits
//!
//! A tile stores side bits (see [`crate::route`]): its metal on a layer
//! reaches its east side, its west side, and so on. Two tiles are joined only
//! when both point at each other. So the natural unit of metal is not a bit
//! but a **link**: the pair of bits that joins a tile to its neighbour. An
//! [`Edit::Link`] adds or removes both halves together, which is what adding
//! or removing a short piece of wire does on a mask. That keeps every link
//! edit honest: it can join two pieces of metal or split one, but it can
//! never leave half a link behind.
//!
//! Half a link is still worth testing, so [`Edit::SideBit`] flips one bit on
//! one tile, and [`Edit::OffDie`] adds a bit that points past the edge of the
//! die. Those two are the faults DRC's DANGLING and BOUNDS rules exist for.
//!
//! # Edits off the die do nothing
//!
//! Every edit names a tile, and some name a tile that isn't there: a link
//! east of the last column, a via at `x = usize::MAX`. I make those no-ops
//! instead of errors. The callers generate edits by scanning around metal and
//! near the edges, and forcing each of them to clamp coordinates first would
//! spread the same bounds check over every caller. Defining the out-of-range
//! case away in one place means [`apply`] can't fail and never panics, which
//! is what a fault injector inside a checker must be.
//!
//! # The `--break` sites
//!
//! `tapeout '<formula>' --break <kind>` plants one fault and shows that the
//! checks find it. Three of the kinds change the layout, and their sites
//! are chosen here, so the negative tests and `--break` plant exactly the
//! same thing:
//!
//! - [`short_edits`] bridges the first two die inputs with a strip of M2 down
//!   the die's west edge and a via onto each input pin. Two inputs tied
//!   together is the plainest short there is, and DRC must call it SHORT.
//! - [`open_edit`] cuts the first wire that has room to be cut: the first
//!   M1 link in scan order (else the first M2 link) between two tiles that
//!   are neither pins nor vias. Cutting beside a via would leave the via with
//!   metal on one layer only, and DRC would rightly report VIA before OPEN;
//!   cutting beside a pin could strip the pin bare. Away from both, the only
//!   thing wrong is the break.
//! - `--break swap` is the odd one out, and lives in [`crate::sweep`]
//!   ([`crate::sweep::swap_site`]): it changes the placement's labels before
//!   routing, not the metal after it, so the router draws the wrong circuit
//!   perfectly and only LVS (layout versus schematic, the check of the
//!   wiring against the netlist) can tell.

use crate::extract::{link, pins};
use crate::route::{E, Layer, Layout, N, S, Tile, W, opposite};
use crate::synth::NetId;

/// One deliberate change to a layout's metal.
///
/// Coordinates are tiles, `x` growing east and `y` south, as everywhere in
/// tapeout. An edit whose tile (or whose link's second tile) is off the die
/// changes nothing; see the module docs for why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// Adds or removes the link between `(x, y)` and its neighbour: the east
    /// neighbour on M1, the south one on M2, because those are the directions
    /// each layer runs. Both side bits change together, so the edit joins or
    /// splits metal without ever leaving half a link.
    Link {
        /// Column of the west (M1) or north (M2) tile of the link.
        x: usize,
        /// Row of the west (M1) or north (M2) tile of the link.
        y: usize,
        /// The layer the link is on.
        layer: Layer,
        /// `true` draws the link, `false` cuts it.
        add: bool,
    },
    /// Adds or removes the via in tile `(x, y)`. The side bits stay as they
    /// are, so adding a via where one layer has no metal makes exactly the
    /// fault DRC's VIA rule looks for.
    Via {
        /// Column of the tile.
        x: usize,
        /// Row of the tile.
        y: usize,
        /// `true` drills the via, `false` removes it.
        add: bool,
    },
    /// Sets the side bit on `layer` that points off the die from an edge
    /// tile: `W` in the first column or `E` in the last for M1, `N` in the
    /// first row or `S` in the last for M2. On a tile where the layer has no
    /// such side (an M1 edit on the middle of the north edge, or any interior
    /// tile) it does nothing: I only make wires that run the layer's own way,
    /// and [`Edit::SideBit`] covers every other bit.
    OffDie {
        /// Column of the edge tile.
        x: usize,
        /// Row of the edge tile.
        y: usize,
        /// The layer to extend past the edge.
        layer: Layer,
    },
    /// Flips the bits in `bit` (usually one of [`E`], [`W`], [`N`], [`S`])
    /// on one layer of one tile, and nothing else. This is the only edit that
    /// can make half a link, a bit that points the wrong way for its layer,
    /// or a bit that is no direction at all, which is exactly why it exists:
    /// the checks must report each of those, not skip them.
    SideBit {
        /// Column of the tile.
        x: usize,
        /// Row of the tile.
        y: usize,
        /// The layer whose bits flip.
        layer: Layer,
        /// The bits to flip (XOR).
        bit: u8,
    },
}

/// The side bits of one layer of a tile, for changing them in place.
///
/// [`Tile::bits`] reads them; this is its writing twin, kept here because
/// only the injector (and the router, in its own module) writes metal.
fn bits_mut(t: &mut Tile, layer: Layer) -> &mut u8 {
    match layer {
        Layer::M1 => &mut t.m1,
        Layer::M2 => &mut t.m2,
    }
}

// ANCHOR: apply
/// Applies one edit to a layout, in place.
///
/// It never fails and never panics: an edit that names a tile off the die,
/// or a link whose far end is off the die, leaves the layout unchanged. Each
/// edit costs O(1).
pub fn apply(l: &mut Layout, e: &Edit) {
    let g = &mut l.grid;
    match *e {
        Edit::Link { x, y, layer, add } => {
            let dir = match layer {
                Layer::M1 => E,
                Layer::M2 => S,
            };
            // `neighbour` returns `None` when either end of the link is off
            // the die (an `x` past the last column has no east neighbour on
            // the die either), so checking it first makes the edit all or
            // nothing: I never set one half and skip the other.
            let Some((nx, ny)) = g.neighbour(x, y, dir) else {
                return;
            };
            for (tx, ty, side) in [(x, y, dir), (nx, ny, opposite(dir))] {
                if let Some(t) = g.at_mut(tx, ty) {
                    let bits = bits_mut(t, layer);
                    *bits = if add { *bits | side } else { *bits & !side };
                }
            }
        }
        Edit::Via { x, y, add } => {
            if let Some(t) = g.at_mut(x, y) {
                t.via = add;
            }
        }
        Edit::OffDie { x, y, layer } => {
            let sides = match layer {
                Layer::M1 => [W, E],
                Layer::M2 => [N, S],
            };
            // An edge is exactly where `neighbour` finds nothing. Asking it,
            // instead of comparing `x + 1` with the width, keeps the overflow
            // and the empty-die cases out of this code entirely.
            let off = sides.into_iter().find(|&d| g.neighbour(x, y, d).is_none());
            if let (Some(side), Some(t)) = (off, g.at_mut(x, y)) {
                *bits_mut(t, layer) |= side;
            }
        }
        Edit::SideBit { x, y, layer, bit } => {
            if let Some(t) = g.at_mut(x, y) {
                *bits_mut(t, layer) ^= bit;
            }
        }
    }
}
// ANCHOR_END: apply

/// A planted short: its edits, the tile marked `X`, and the two nets it ties.
pub type Short = (Vec<Edit>, (usize, usize), [NetId; 2]);

// ANCHOR: short_edits
/// The `--break short` fault: the edits that tie the first two die inputs
/// together, the tile `--break` marks with an `X`, and the two nets it ties,
/// so the `planted:` line names the pair chosen here rather than choosing
/// again.
///
/// The bridge is M2 down column 0 from one input pin's row to the other's,
/// with a via on both pin tiles, so the two inputs become one piece of
/// metal. The marker is the middle tile of the bridge, rounded north. The
/// die inputs are the io pins in column 0, where placement puts them, in
/// netlist input order. `None` when there are fewer than two, as for `~a`:
/// there is nothing to short.
pub fn short_edits(l: &Layout) -> Option<Short> {
    let mut inputs = l.placement.io.iter().filter(|p| p.x == 0);
    let (a, b) = (inputs.next()?, inputs.next()?);
    let (top, bottom) = (a.y.min(b.y), a.y.max(b.y));
    let mut edits: Vec<Edit> = (top..bottom)
        .map(|y| Edit::Link {
            x: 0,
            y,
            layer: Layer::M2,
            add: true,
        })
        .collect();
    edits.extend([a, b].map(|p| Edit::Via {
        x: 0,
        y: p.y,
        add: true,
    }));
    Some((edits, (0, top + (bottom - top) / 2), [a.net, b.net]))
}
// ANCHOR_END: short_edits

// ANCHOR: open_edit
/// The `--break open` fault: the edit that cuts one wire, and the tile
/// `--break` marks (the west tile of an M1 link, the north tile of an M2 link,
/// which is the edit's own `(x, y)` in both cases).
///
/// It cuts the first M1 link in scan order whose two tiles are neither pin
/// tiles nor via tiles, or, if there is none, the first such M2 link (the
/// module docs explain the exclusions). `None` when no wire is long enough
/// to cut that way.
pub fn open_edit(l: &Layout) -> Option<(Edit, (usize, usize))> {
    let g = &l.grid;
    let pinned: Vec<(usize, usize)> = pins(&l.placement).map(|p| (p.x, p.y)).collect();
    let free = |x, y| !pinned.contains(&(x, y)) && g.at(x, y).is_some_and(|t| !t.via);
    for (layer, dir) in [(Layer::M1, E), (Layer::M2, S)] {
        for y in 0..g.height() {
            for x in 0..g.width() {
                let Some((nx, ny)) = link(g, x, y, layer, dir) else {
                    continue;
                };
                if free(x, y) && free(nx, ny) {
                    return Some((
                        Edit::Link {
                            x,
                            y,
                            layer,
                            add: false,
                        },
                        (x, y),
                    ));
                }
            }
        }
    }
    None
}
// ANCHOR_END: open_edit

// Hand-drawn layouts for the checker tests, drawn through `apply`.
#[cfg(test)]
pub(crate) mod fixtures;

// ANCHOR: swap_edit
/// A test's swap: the first cell, in cell order, whose two input pins carry
/// different nets, and the placement edit that exchanges those two nets.
/// `--break swap` once planted exactly this; it now plants
/// [`crate::sweep::swap_site`]'s choice, which crosses wires between cells
/// when that changes the answer. The LVS tests still want this one, the
/// swap the function can't see.
///
/// This is the kind of fault that isn't a change to the metal. The edit goes to
/// [`crate::layout_with`], which runs it between placement and routing, so
/// the router reads the swapped labels and wires pin A to B's net and pin B
/// to A's, legally, with every rule kept. DRC judges the metal against those
/// same labels and passes it. Only LVS, which never reads the labels, can see
/// that the chip is wired differently from its netlist; that's the
/// demonstration.
///
/// I look for the site in the netlist, not the placement: cell `g` implements
/// gate `g`, so the first such gate is the first such cell, and the caller
/// learns whether there is a site before laying anything out. `None` when no
/// cell has two different inputs, as for `~a` (one inverter) or `a&a` (a NAND
/// that reads `a` twice, then an inverter): swapping a net with itself
/// changes nothing.
#[cfg(test)]
pub(crate) fn swap_edit(
    n: &crate::synth::Netlist,
) -> Option<(usize, impl Fn(&mut crate::place::Placement))> {
    let cell = (n.gates.iter()).position(|g| matches!(g.inputs[..], [a, b] if a != b))?;
    let edit = move |p: &mut crate::place::Placement| {
        // A two-input cell's pins are A, B, Y; anything else at this index
        // isn't the cell the site was found for, so it's left alone.
        if let Some([a, b, _]) = p.cells.get_mut(cell).map(|c| &mut c.pins[..]) {
            std::mem::swap(&mut a.net, &mut b.net);
        }
    };
    Some((cell, edit))
}
// ANCHOR_END: swap_edit

#[cfg(test)]
mod tests;
