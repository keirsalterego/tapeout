//! The corruption sweep: thousands of small edits to good layouts, each one
//! caught by a check or proven harmless.
//!
//! # Checking the checkers
//!
//! DRC and LVS saying "pass" on every layout the router draws proves very
//! little on its own: a checker that looked at nothing would say the same.
//! The negative tests show that a few hand-picked faults are caught. The
//! sweep goes further and asks the question a chip team asks of its own rule
//! decks: **is there any small edit to this layout that the checks miss?**
//!
//! For one layout it makes every edit of a few simple kinds near the metal
//! (add or remove each link, add or remove each via, and push a wire off the
//! edge of the die), plus a handful of random edits far away. Every edit
//! starts from the clean layout, so each one is a single fault. Then each
//! edited layout goes through the same signoff a real run uses, and lands in
//! exactly one bucket:
//!
//! - **caught by DRC**, counted under the rule of the first violation;
//! - **caught by LVS only**: the wiring is legal, but the chip no longer
//!   computes the formula;
//! - **proven harmless**: it passes every check, *and* an independent
//!   extractor ([`crate::corrupt::oracle_partition`]) confirms that which pins
//!   are connected to which didn't change. A legal stub of wire hanging off a
//!   net, or a via between two wires of the same net, really is harmless.
//! - **missed**: it passes every check, but the pins are connected
//!   differently. That would be a hole in the checkers, so it must be 0.
//!
//! The edits are links and vias, never single side bits: flipping one half
//! of a link always leaves a bit that no neighbour answers, which DRC's
//! DANGLING rule catches by construction (the test
//! `half_edge_rule_catches_bit_toggles` shows it), so sweeping them would
//! only inflate the count.

use crate::corrupt::Edit;
use crate::rng::{Rng, splitmix64};
use crate::route::{Layer, Layout, N, S};

/// How many random edits anywhere on the die each layout gets, on top of the
/// systematic ones near the metal. They cover the far-away cases the
/// neighbourhood rule skips (an isolated via in an empty corner, a stray
/// wire in the top margin) without multiplying the edit count by the die area.
const FAR_EDITS: usize = 64;

// ANCHOR: sweep_edits
/// Every edit the sweep makes to one layout, in a fixed order.
///
/// - For every tile within one tile (in any direction, diagonals included)
///   of a tile with metal or a via: toggle its M1 link to the east, its M2
///   link to the south, and its via. "Toggle" means remove what is there or
///   add what isn't, so every edit changes the layout.
/// - For every such tile on the edge of the die: one wire end pushed off the
///   die (M1 on the west and east edges, M2 on the north and south ones).
/// - 64 random toggles anywhere (`FAR_EDITS`), seeded
///   `splitmix64(0x5EED ^ index)`, so layout `index` always gets the same ones.
///
/// Links that would leave the die (east of the last column, south of the
/// last row) are skipped here rather than made into no-op edits, so every
/// counted edit really changes something.
#[must_use]
pub fn sweep_edits(l: &Layout, index: u64) -> Vec<Edit> {
    let g = &l.grid;
    let (w, h) = (g.width(), g.height());
    let busy = |x: usize, y: usize| g.at(x, y).is_some_and(|t| !t.is_empty());
    let near_metal = |x: usize, y: usize| {
        (y.saturating_sub(1)..=y + 1).any(|ny| (x.saturating_sub(1)..=x + 1).any(|nx| busy(nx, ny)))
    };
    let mut edits = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if near_metal(x, y) {
                edits.extend(toggles(l, x, y));
                if let Some(layer) = edge_layer(w, h, x, y) {
                    edits.push(Edit::OffDie { x, y, layer });
                }
            }
        }
    }
    let mut rng = Rng::new(splitmix64(0x5EED ^ index));
    for _ in 0..FAR_EDITS {
        let x = usize::try_from(rng.below(w as u64)).unwrap_or(0);
        let y = usize::try_from(rng.below(h as u64)).unwrap_or(0);
        let mut here = toggles(l, x, y);
        // Pick one of the (up to three) toggles at the random tile.
        let pick = usize::try_from(rng.below(here.len() as u64)).unwrap_or(0);
        if pick < here.len() {
            edits.push(here.swap_remove(pick));
        }
    }
    edits
}
// ANCHOR_END: sweep_edits

/// The toggles at one tile: its east M1 link and south M2 link (when the
/// neighbour is on the die), and its via. Each removes what's there or adds
/// what isn't.
fn toggles(l: &Layout, x: usize, y: usize) -> Vec<Edit> {
    let g = &l.grid;
    let Some(t) = g.at(x, y) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(3);
    if g.at(x + 1, y).is_some() {
        let linked = t.m1 & crate::route::E != 0
            && g.at(x + 1, y).is_some_and(|e| e.m1 & crate::route::W != 0);
        out.push(Edit::Link {
            x,
            y,
            layer: Layer::M1,
            add: !linked,
        });
    }
    if g.at(x, y + 1).is_some() {
        let linked = t.m2 & S != 0 && g.at(x, y + 1).is_some_and(|s| s.m2 & N != 0);
        out.push(Edit::Link {
            x,
            y,
            layer: Layer::M2,
            add: !linked,
        });
    }
    out.push(Edit::Via { x, y, add: !t.via });
    out
}

/// The layer whose wire can be pushed off the die at an edge tile: M1 on the
/// west and east edges (it runs east-west), M2 on the north and south edges,
/// `None` away from the edges. A corner counts as west or east.
fn edge_layer(w: usize, h: usize, x: usize, y: usize) -> Option<Layer> {
    if x == 0 || x + 1 == w {
        Some(Layer::M1)
    } else if y == 0 || y + 1 == h {
        Some(Layer::M2)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corrupt::apply;
    use crate::place::fixtures;

    /// Every edit the sweep generates changes the layout: no edit is a no-op
    /// that would pad the count. And the list is the same every time for the
    /// same layout index.
    #[test]
    fn sweep_edits_all_change_the_layout() {
        for (i, n) in fixtures::all().iter().enumerate() {
            let clean = crate::layout(n);
            let index = u64::try_from(i).unwrap();
            let edits = sweep_edits(&clean, index);
            assert!(edits.len() > 100, "only {} edits", edits.len());
            assert_eq!(edits, sweep_edits(&clean, index));
            for e in &edits {
                let mut l = clean.clone();
                apply(&mut l, e);
                assert_ne!(l, clean, "{e:?} changed nothing");
            }
        }
    }
}
