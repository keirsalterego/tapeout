//! Breaking layouts on purpose: the one edit injector every negative test
//! uses.
//!
//! # Why a checker needs a saboteur
//!
//! A checker that has only ever seen clean layouts has proved nothing. DRC
//! returning "0 violations" on everything the router draws looks the same
//! whether DRC is right or whether it never looks at anything. The only way
//! to know it works is to damage a layout in a known way and watch it
//! complain. Chip teams do the same thing with their own rule decks: they keep
//! a library of deliberately broken test layouts, one per rule, and every
//! version of the checker has to flag each one.
//!
//! This module is that saboteur. It knows how to make four kinds of damage,
//! the [`Edit`] variants, and [`apply`] is the only way anything outside the
//! router changes a finished layout. The negative tests, the `--break` flag
//! and the corruption sweep all go through it, so "DRC catches a cut wire"
//! means the same cut everywhere. That's also why the grid's mutable access
//! is crate-private: a test can't poke tiles by hand and accidentally build a
//! fault that no real edit could make.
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

use crate::route::{E, Layer, Layout, N, S, Tile, W, opposite};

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::Placement;
    use crate::route::Grid;

    /// An empty `w` × `h` layout with no cells and no pins: the canvas for
    /// the edit tests.
    fn blank(w: usize, h: usize) -> Layout {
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

    /// A link edit writes both halves of the link, east on M1 and south on
    /// M2, and removing it clears both; nothing else on the grid changes.
    #[test]
    fn link_edits_set_and_clear_both_sides() {
        let mut l = blank(3, 3);
        apply(
            &mut l,
            &Edit::Link {
                x: 0,
                y: 1,
                layer: Layer::M1,
                add: true,
            },
        );
        apply(
            &mut l,
            &Edit::Link {
                x: 2,
                y: 0,
                layer: Layer::M2,
                add: true,
            },
        );
        let g = &l.grid;
        assert_eq!(g.at(0, 1).map(|t| t.m1), Some(E));
        assert_eq!(g.at(1, 1).map(|t| t.m1), Some(W));
        assert_eq!(g.at(2, 0).map(|t| t.m2), Some(S));
        assert_eq!(g.at(2, 1).map(|t| t.m2), Some(N));
        assert_eq!(g.tiles().iter().filter(|t| !t.is_empty()).count(), 4);
        apply(
            &mut l,
            &Edit::Link {
                x: 0,
                y: 1,
                layer: Layer::M1,
                add: false,
            },
        );
        apply(
            &mut l,
            &Edit::Link {
                x: 2,
                y: 0,
                layer: Layer::M2,
                add: false,
            },
        );
        assert_eq!(l, blank(3, 3));
    }

    /// The off-die edit sets the side of each edge that the layer runs
    /// towards, and nothing on tiles where that layer has no such edge.
    #[test]
    fn off_die_sets_the_outward_side() {
        let mut l = blank(3, 3);
        for (x, y, layer) in [
            (0, 1, Layer::M1),
            (2, 1, Layer::M1),
            (1, 0, Layer::M2),
            (1, 2, Layer::M2),
        ] {
            apply(&mut l, &Edit::OffDie { x, y, layer });
        }
        let g = &l.grid;
        assert_eq!(g.at(0, 1).map(|t| t.m1), Some(W));
        assert_eq!(g.at(2, 1).map(|t| t.m1), Some(E));
        assert_eq!(g.at(1, 0).map(|t| t.m2), Some(N));
        assert_eq!(g.at(1, 2).map(|t| t.m2), Some(S));
        let before = l.clone();
        // An interior tile, and M1 on the middle of the north edge: no side
        // of this layer leaves the die there.
        apply(
            &mut l,
            &Edit::OffDie {
                x: 1,
                y: 1,
                layer: Layer::M1,
            },
        );
        apply(
            &mut l,
            &Edit::OffDie {
                x: 1,
                y: 0,
                layer: Layer::M1,
            },
        );
        assert_eq!(l, before);
    }

    /// A side-bit edit flips exactly the bits it names on one tile, so it can
    /// make the half links and wrong-way bits the other edits never make.
    #[test]
    fn side_bit_flips_one_tile_only() {
        let mut l = blank(2, 1);
        apply(
            &mut l,
            &Edit::SideBit {
                x: 0,
                y: 0,
                layer: Layer::M1,
                bit: N,
            },
        );
        assert_eq!(l.grid.at(0, 0).map(|t| (t.m1, t.m2)), Some((N, 0)));
        assert_eq!(l.grid.at(1, 0), Some(Tile::default()));
        apply(
            &mut l,
            &Edit::SideBit {
                x: 0,
                y: 0,
                layer: Layer::M1,
                bit: N,
            },
        );
        assert_eq!(l, blank(2, 1));
    }

    /// Every edit kind aimed off the die, including at `usize::MAX` where a
    /// careless `x + 1` would overflow, leaves the layout untouched and does
    /// not panic. So does a link whose second tile would be off the die.
    #[test]
    fn edits_off_the_die_do_nothing() {
        let mut l = blank(2, 2);
        let far = usize::MAX;
        let edits = [
            Edit::Link {
                x: 1,
                y: 0,
                layer: Layer::M1,
                add: true,
            },
            Edit::Link {
                x: 0,
                y: 1,
                layer: Layer::M2,
                add: true,
            },
            Edit::Link {
                x: far,
                y: 0,
                layer: Layer::M1,
                add: true,
            },
            Edit::Link {
                x: 0,
                y: far,
                layer: Layer::M2,
                add: true,
            },
            Edit::Via {
                x: 2,
                y: 0,
                add: true,
            },
            Edit::OffDie {
                x: far,
                y: 0,
                layer: Layer::M1,
            },
            Edit::OffDie {
                x: 0,
                y: far,
                layer: Layer::M2,
            },
            Edit::SideBit {
                x: 0,
                y: 2,
                layer: Layer::M1,
                bit: E,
            },
        ];
        for e in &edits {
            apply(&mut l, e);
        }
        assert_eq!(l, blank(2, 2));
        let mut empty = blank(0, 0);
        for e in &edits {
            apply(&mut empty, e);
        }
        assert_eq!(empty, blank(0, 0));
    }
}
