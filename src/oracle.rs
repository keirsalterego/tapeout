//! The referee: a second, independent answer to "which pins are connected?".
//!
//! # Why a referee needs its own file
//!
//! The corruption sweep ([`crate::sweep`]) damages good layouts thousands of
//! times with the edits in [`crate::corrupt`]. Most edits are caught by DRC or
//! LVS. The ones that pass every check are only acceptable if I can show they
//! changed nothing electrical, and the extractor can't be the one to say so: a
//! bug in [`crate::extract`] would then vouch for itself. So this module works
//! out connectivity again, a different way (a union-find over the grid instead
//! of a flood fill), and shares nothing with the extractor except the four
//! side-bit constants.
//!
//! It used to live in `corrupt.rs`, next to the edits it judges. A reviewer
//! pointed out that the saboteur and the referee shouldn't share a file: the
//! whole value of the oracle is that nothing else can lean on it or bend it,
//! and that is easier to see, and to keep true, when it depends on nothing but
//! the grid and the placement. The tests that pin it down moved with it.

use crate::route::{E, Layout, N, S, W};

// ANCHOR: partition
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
pub fn partition(l: &Layout) -> Vec<usize> {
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
// ANCHOR_END: partition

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corrupt::{Edit, apply, open_edit};
    use crate::extract::pins;
    use crate::route::Layer;

    /// The oracle and the extractor agree on which pins are connected, on
    /// every clean layout (the six examples, the adders, 200 random netlists)
    /// and, which matters more, on each of those layouts after a random
    /// edit: links and vias added or removed anywhere, broken layouts
    /// included. Two independent methods agreeing on thousands of damaged
    /// grids is the evidence that "proven harmless" in the sweep means
    /// something.
    ///
    /// A quarter of the edits flip a single side bit, which leaves half a
    /// link: the tile says it connects east, its neighbour doesn't say west.
    /// That's the only edit where the mutual-link rule decides anything, so
    /// without it the rule could be weakened to "either side says so" and
    /// this test would still pass.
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
                    let edit = match rng.below(4) {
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
                        2 => Edit::Via { x, y, add },
                        _ => Edit::SideBit {
                            x,
                            y,
                            layer: if add { Layer::M1 } else { Layer::M2 },
                            bit: 1 << rng.below(4),
                        },
                    };
                    apply(&mut l, &edit);
                }
                let e = extract(&l);
                assert_eq!(
                    partition(&l),
                    canonical_groups(&e.pin_component),
                    "netlist {n:?}, round {round}"
                );
                checked += 1;
            }
        }
        assert_eq!(checked, netlists.len() * 20);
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
        let groups = partition(&clean);
        assert_eq!(groups, canonical_groups(&labels));
        let (cut, _) = open_edit(&clean).unwrap();
        let mut broken = clean.clone();
        apply(&mut broken, &cut);
        assert_ne!(partition(&broken), groups);
    }
}
