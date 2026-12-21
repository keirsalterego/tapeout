//! Unit tests for `oracle.rs`. I keep them out of that file so it reads as
//! the union-find oracle alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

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
/// A quarter of the edits flip a single side bit. When the bit runs the
/// layer's way, that leaves half a link: the tile says it connects east,
/// its neighbour doesn't say west. Otherwise it is a bit pointing the
/// wrong way for its layer. Only these edits can leave half a link, so
/// without them the mutual-link rule could be weakened to "either side
/// says so" and this test would still pass.
#[test]
fn oracle_partition_matches_extract() {
    use crate::extract::extract;
    use crate::place::fixtures;
    use crate::rng::Rng;
    let mut rng = Rng::new(0x5EED);
    let mut netlists = fixtures::all();
    netlists.extend((0..200).map(|_| fixtures::random(&mut rng)));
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
        }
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
    let groups = partition(&clean);
    assert_eq!(groups, canonical_groups(&labels));
    let (cut, _) = open_edit(&clean).unwrap();
    let mut broken = clean.clone();
    apply(&mut broken, &cut);
    assert_ne!(partition(&broken), groups);
}
