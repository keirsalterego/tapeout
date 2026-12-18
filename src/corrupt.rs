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
//! router changes a finished layout. The negative tests go through it, and
//! the `--break` flag and the corruption sweep are specified to as well, so
//! "DRC catches a cut wire" means the same cut everywhere. That's also why the grid's mutable access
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
//!
//! # The `--break` sites
//!
//! `tapeout '<formula>' --break <kind>` is specified to plant one fault and
//! show that the checks find it. Three of the kinds change the layout, and
//! their sites are chosen here, so the negative tests and `--break` plant
//! exactly the same thing:
//!
//! - [`short_edits`] bridges the first two die inputs with a strip of M2 down
//!   the die's west edge and a via onto each input pin. Two inputs tied
//!   together is the plainest short there is, and DRC must call it SHORT.
//! - [`open_edit`] cuts the first wire that has room to be cut: the first
//!   link, in scan order, between two tiles that are neither pins nor vias.
//!   Cutting beside a via would leave the via with metal on one layer only,
//!   and DRC would rightly report VIA before OPEN; cutting beside a pin could
//!   strip the pin bare. Away from both, the only thing wrong is the break.
//! - [`swap_edit`] exchanges the nets on the two input pins of the first cell
//!   that has two different ones. It's the odd one out: it changes the
//!   placement's labels before routing, not the metal after it, so the
//!   router draws the wrong circuit perfectly and only LVS can tell.

use crate::extract::{link, pins};
use crate::place::Placement;
use crate::route::{E, Layer, Layout, N, S, Tile, W, opposite};
use crate::synth::Netlist;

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

// ANCHOR: short_edits
/// The `--break short` fault: the edits that tie the first two die inputs
/// together, and the tile §5.6 marks with an `X`.
///
/// The bridge is M2 down column 0 from one input pin's row to the other's,
/// with a via on both pin tiles, so the two inputs become one piece of
/// metal. The marker is the middle tile of the bridge, rounded north. The
/// die inputs are the io pins in column 0, where placement puts them, in
/// netlist input order. `None` when there are fewer than two, as for `~a`:
/// there is nothing to short.
pub fn short_edits(l: &Layout) -> Option<(Vec<Edit>, (usize, usize))> {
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
    Some((edits, (0, top + (bottom - top) / 2)))
}
// ANCHOR_END: short_edits

// ANCHOR: open_edit
/// The `--break open` fault: the edit that cuts one wire, and the tile §5.6
/// marks (the west tile of an M1 link, the north tile of an M2 link, which
/// is the edit's own `(x, y)` in both cases).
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

// ANCHOR: swap_edit
/// The `--break swap` fault: the first cell, in cell order, whose two input
/// pins carry different nets, and the placement edit that exchanges those
/// two nets.
///
/// This is the one fault that isn't a change to the metal. The edit goes to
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
/// changes nothing (spec §5.3 item 34).
pub fn swap_edit(n: &Netlist) -> Option<(usize, impl Fn(&mut Placement))> {
    let cell = (n.gates.iter()).position(|g| matches!(g.inputs[..], [a, b] if a != b))?;
    let edit = move |p: &mut Placement| {
        // A two-input cell's pins are A, B, Y; anything else at this index
        // isn't the cell the site was found for, so it's left alone.
        if let Some([a, b, _]) = p.cells.get_mut(cell).map(|c| &mut c.pins[..]) {
            std::mem::swap(&mut a.net, &mut b.net);
        }
    };
    Some((cell, edit))
}
// ANCHOR_END: swap_edit

// ANCHOR: oracle_partition
/// A second, independent answer to "which pins are connected?": a union-find
/// over the grid, sharing nothing with [`crate::extract`] except the four
/// side-bit constants.
///
/// # Why a second extractor
///
/// The corruption sweep makes thousands of small edits to good layouts. Most
/// are caught by DRC or LVS. The rest pass every check, and for each of those
/// I have to prove the edit really was harmless, not that the checkers missed
/// it. "Harmless" means the edit didn't change which pins are electrically
/// connected. But if I asked the extractor itself, a bug in the extractor
/// would vouch for itself. So this function re-derives connectivity from
/// scratch, a different way: instead of flood-filling components, it unions
/// nodes pairwise, one tile at a time.
///
/// The rules are the physical ones, written out again here on purpose:
///
/// - On M1, a tile joins its east neighbour when it points east and the
///   neighbour points west. On M2, a tile joins its south neighbour when it
///   points south and the neighbour points north. Each link is seen once,
///   from its west or north end. A bit pointing the wrong way for its layer
///   joins nothing.
/// - A via joins a tile's two layers, but only when both layers carry metal.
/// - A pin sits on M1. A pin whose tile has no M1 metal (or that lies off the
///   die) touches nothing, so it's alone in its own group.
///
/// # The result
///
/// One group number per pin, in the order every checker uses (each cell's
/// pins in cell order, then the die's io pins), numbered by first appearance:
/// the first pin is group 0, the next pin not connected to it is group 1, and
/// so on. Numbering by first appearance makes two partitions equal exactly
/// when they connect the same pins, whatever the internal node numbers were.
///
/// Time is O(w · h · α), effectively linear: every node is touched a constant
/// number of times and the union-find uses path halving.
#[must_use]
pub fn oracle_partition(l: &Layout) -> Vec<usize> {
    let g = &l.grid;
    let (w, h) = (g.width(), g.height());
    // Node 2·i is tile i's M1, node 2·i + 1 its M2, the same layout extract
    // uses, but nothing below depends on extract's own helpers.
    let mut parent: Vec<usize> = (0..w * h * 2).collect();
    for y in 0..h {
        for x in 0..w {
            let Some(t) = g.at(x, y) else { continue };
            let here = (y * w + x) * 2;
            let east = g.at(x + 1, y);
            if t.m1 & E != 0 && east.is_some_and(|n| n.m1 & W != 0) {
                union(&mut parent, here, here + 2);
            }
            let south = g.at(x, y + 1);
            if t.m2 & S != 0 && south.is_some_and(|n| n.m2 & N != 0) {
                union(&mut parent, here + 1, here + w * 2 + 1);
            }
            if t.via && t.m1 != 0 && t.m2 != 0 {
                union(&mut parent, here, here + 1);
            }
        }
    }
    let roots: Vec<Option<usize>> = l
        .placement
        .cells
        .iter()
        .flat_map(|c| &c.pins)
        .chain(&l.placement.io)
        .map(|p| {
            let metal = g.at(p.x, p.y).is_some_and(|t| t.m1 != 0);
            metal.then(|| find(&mut parent, (p.y * w + p.x) * 2))
        })
        .collect();
    canonical_groups(&roots)
}
// ANCHOR_END: oracle_partition

/// The root of node `n`'s set, halving the path on the way up so later finds
/// are shorter.
fn find(parent: &mut [usize], mut n: usize) -> usize {
    while parent[n] != n {
        parent[n] = parent[parent[n]];
        n = parent[n];
    }
    n
}

/// Joins the sets holding nodes `a` and `b`.
fn union(parent: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    parent[ra] = rb;
}

/// Renumbers per-pin group keys by first appearance, giving every `None` (a
/// pin touching no metal) a group of its own.
///
/// Both the oracle and [`crate::extract`]'s `pin_component` go through this,
/// so the two partitions can be compared with `==`. It's bookkeeping, not
/// connectivity, which is why sharing it doesn't weaken the cross-check.
#[must_use]
pub fn canonical_groups(keys: &[Option<usize>]) -> Vec<usize> {
    let mut seen: Vec<usize> = Vec::new();
    let mut next = 0;
    keys.iter()
        .map(|k| {
            let found = k.and_then(|k| seen.iter().position(|&s| s == k));
            found.unwrap_or_else(|| {
                // A `None` key never matches, so each one opens a new group;
                // pushing `usize::MAX` keeps `seen` aligned with group ids.
                seen.push(k.unwrap_or(usize::MAX));
                next += 1;
                next - 1
            })
        })
        .collect()
}

// Hand-drawn layouts for the checker tests, drawn through `apply`.
#[cfg(test)]
pub(crate) mod fixtures;

#[cfg(test)]
mod tests {
    use super::fixtures::{blank, hero, pin, wire};
    use super::*;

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

    /// On the hero, the short bridges inputs `a` (row 5) and `b` (row 7):
    /// two M2 links, then a via on each pin, with the marker on row 6.
    #[test]
    fn short_bridges_the_first_two_inputs() {
        let (l, _) = hero();
        let m2 = |y| Edit::Link {
            x: 0,
            y,
            layer: Layer::M2,
            add: true,
        };
        let via = |y| Edit::Via { x: 0, y, add: true };
        assert_eq!(
            short_edits(&l),
            Some((vec![m2(5), m2(6), via(5), via(7)], (0, 6)))
        );
    }

    /// With one die input there is nothing to short. Pins on the east edge
    /// are die outputs and don't count as a second input.
    #[test]
    fn short_needs_two_inputs() {
        let mut l = blank(5, 5);
        l.placement.io = vec![pin(0, 1, 0), pin(4, 1, 1), pin(4, 3, 2)];
        assert_eq!(short_edits(&l), None);
    }

    /// On the hero, the first free link is on net `a`'s top-row wire: the
    /// link at (2,0)–(3,0) touches a via, so the cut lands one tile east.
    #[test]
    fn open_cuts_the_first_free_link() {
        let (l, _) = hero();
        let cut = Edit::Link {
            x: 3,
            y: 0,
            layer: Layer::M1,
            add: false,
        };
        assert_eq!(open_edit(&l), Some((cut, (3, 0))));
    }

    /// The M2 fallback when no M1 link is free, and `None` when every link
    /// touches a pin: a two-tile wire between two pins has nowhere to cut.
    #[test]
    fn open_falls_back_to_m2_then_gives_up() {
        let mut l = blank(2, 3);
        wire(&mut l, &[(0, 0), (0, 2)]);
        let cut = Edit::Link {
            x: 0,
            y: 0,
            layer: Layer::M2,
            add: false,
        };
        assert_eq!(open_edit(&l), Some((cut, (0, 0))));
        let mut l = blank(2, 1);
        wire(&mut l, &[(0, 0), (1, 0)]);
        l.placement.io = vec![pin(0, 0, 0), pin(1, 0, 0)];
        assert_eq!(open_edit(&l), None);
    }

    /// On the hero, `--break swap` picks cell 0, `ND2(a, b)`, and its edit
    /// exchanges exactly the nets on that cell's pins A and B: nothing else
    /// in the placement changes, and a second swap puts everything back.
    #[test]
    fn swap_relabels_the_first_two_input_cell() {
        let n = crate::place::fixtures::hero();
        let (cell, swap) = swap_edit(&n).unwrap();
        assert_eq!(cell, 0);
        let clean = crate::place::place(&n);
        let mut p = clean.clone();
        swap(&mut p);
        let nets: Vec<usize> = p.cells[0].pins.iter().map(|q| q.net.0).collect();
        assert_eq!(nets, [1, 0, 3]);
        assert_eq!(p.cells[1..], clean.cells[1..]);
        assert_eq!(p.io, clean.io);
        swap(&mut p);
        assert_eq!(p, clean);
    }

    /// The site is the first cell with two different inputs, wherever it
    /// is: in `a&~b|c^d` cell 0 is an inverter, so the site is cell 1. With
    /// no such cell at all, `~a` (one inverter) and `a&a` (a NAND reading
    /// `a` twice), there is nothing to swap (spec §5.3 item 34).
    #[test]
    fn swap_needs_two_different_inputs() {
        let built = |src| crate::synth::synth(&crate::parse::parse(src).unwrap()).unwrap();
        assert_eq!(swap_edit(&built("a&~b|c^d")).map(|s| s.0), Some(1));
        for src in ["~a", "a&a"] {
            assert!(swap_edit(&built(src)).is_none(), "{src}");
        }
    }

    /// The oracle and the extractor agree on which pins are connected, on
    /// every clean layout (the six examples, the adders, 200 random netlists)
    /// and, which matters more, on each of those layouts after a random
    /// edit: links and vias added or removed anywhere, broken layouts
    /// included. Two independent methods agreeing on thousands of damaged
    /// grids is the evidence that "proven harmless" in the sweep means
    /// something.
    #[test]
    fn oracle_partition_matches_extract() {
        use crate::extract::extract;
        use crate::place::fixtures;
        use crate::rng::Rng;
        let mut rng = Rng::new(0x5EED);
        let mut netlists = fixtures::all();
        netlists.extend((0..200).map(|_| fixtures::random(&mut rng)));
        let mut checked = 0;
        for n in &netlists {
            let clean = crate::layout(n);
            let (w, h) = (clean.grid.width(), clean.grid.height());
            for round in 0..20 {
                let mut l = clean.clone();
                if round > 0 {
                    let x = usize::try_from(rng.below(w as u64)).unwrap();
                    let y = usize::try_from(rng.below(h as u64)).unwrap();
                    let add = rng.below(2) == 0;
                    let edit = match rng.below(3) {
                        0 => Edit::Link {
                            x,
                            y,
                            layer: Layer::M1,
                            add,
                        },
                        1 => Edit::Link {
                            x,
                            y,
                            layer: Layer::M2,
                            add,
                        },
                        _ => Edit::Via { x, y, add },
                    };
                    apply(&mut l, &edit);
                }
                let e = extract(&l);
                assert_eq!(
                    oracle_partition(&l),
                    canonical_groups(&e.pin_component),
                    "netlist {n:?}, round {round}"
                );
                checked += 1;
            }
        }
        assert_eq!(checked, netlists.len() * 20);
    }

    /// Clearing one half of a link, on one tile only, always leaves a bit
    /// that no neighbour answers: DRC must report DANGLING (or BOUNDS at the
    /// edge). This is why the sweep never needs single-bit edits: the
    /// half-edge rule catches them by construction (spec §4.11, §7 Task 9b).
    /// I check the first 20 metal tiles of the routed hero, each on its own.
    #[test]
    fn half_edge_rule_catches_bit_toggles() {
        use crate::drc::{Rule, drc};
        use crate::extract::extract;
        let n = crate::place::fixtures::hero();
        let clean = crate::layout(&n);
        let w = clean.grid.width();
        let metal: Vec<(usize, usize)> = clean
            .grid
            .tiles()
            .iter()
            .enumerate()
            .filter(|(_, t)| t.m1 | t.m2 != 0)
            .map(|(i, _)| (i % w, i / w))
            .take(20)
            .collect();
        assert_eq!(metal.len(), 20);
        for (x, y) in metal {
            let mut l = clean.clone();
            let t = l.grid.at(x, y).unwrap();
            let (layer, bits) = if t.m1 != 0 {
                (Layer::M1, t.m1)
            } else {
                (Layer::M2, t.m2)
            };
            // `bits & bits.wrapping_neg()` isolates the lowest set bit.
            let bit = bits & bits.wrapping_neg();
            apply(&mut l, &Edit::SideBit { x, y, layer, bit });
            let rules: Vec<Rule> = drc(&l, &n, &extract(&l))
                .into_iter()
                .map(|v| v.rule)
                .collect();
            assert!(
                rules.contains(&Rule::Dangling) || rules.contains(&Rule::Bounds),
                "clearing bit {bit} at ({x}, {y}) gave {rules:?}"
            );
        }
    }

    /// `canonical_groups` numbers groups by first appearance and gives
    /// every `None` a group of its own, so two partitions compare equal
    /// exactly when they connect the same pins.
    #[test]
    fn canonical_groups_by_first_appearance() {
        let keys = [Some(5), Some(3), Some(5), None, None, Some(3)];
        assert_eq!(canonical_groups(&keys), [0, 1, 0, 2, 3, 1]);
        assert_eq!(canonical_groups(&[]), Vec::<usize>::new());
    }

    /// On a clean layout the oracle's groups are exactly the nets: pins
    /// share a group if and only if they carry the same net label. And a cut
    /// wire changes the partition, so "unchanged partition" really is a
    /// statement about connectivity.
    #[test]
    fn oracle_partition_is_the_nets_and_sees_a_cut() {
        let clean = crate::layout(&crate::place::fixtures::hero());
        let labels: Vec<Option<usize>> = pins(&clean.placement).map(|p| Some(p.net.0)).collect();
        let partition = oracle_partition(&clean);
        assert_eq!(partition, canonical_groups(&labels));
        let (cut, _) = open_edit(&clean).unwrap();
        let mut broken = clean.clone();
        apply(&mut broken, &cut);
        assert_ne!(oracle_partition(&broken), partition);
    }
}
