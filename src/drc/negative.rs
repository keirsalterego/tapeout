//! The negative tests: damage the hero on purpose, through the injector, and
//! check that DRC names the damage.
//!
//! Each test runs on both heroes ([`heroes`]): the one I drew by hand from
//! the rules, so DRC's tests don't lean on the router, and the one the
//! router draws. [`hand_drawn_layouts_match_the_router`] shows the two are
//! the same layout, tile for tile, so today the second run adds no case of
//! its own; it's there so that if the router ever changes, these tests
//! still check what `layout()` produces, alongside that test failing. The
//! exact locations below are the hero's, the ones `--break short` and
//! `--break open` print for `(a&b)|~c`.

use super::tests::{check, details, far_from_metal};
use super::*;
use crate::corrupt::fixtures::{hero, nor};
use crate::corrupt::{Edit, apply, open_edit, short_edits};
use crate::extract::extract;
use crate::layout;
use crate::place::fixtures;
use crate::route::Tile;

/// The hero twice: drawn by hand, then drawn by the router.
fn heroes() -> [(Layout, Netlist); 2] {
    let n = fixtures::hero();
    [hero(), (layout(&n), n)]
}

/// The router draws exactly the hero and `~(a|b)` I derived by hand from the
/// placement and routing rules: same placement, same metal on every tile. Two
/// derivations of one set of rules that agree are worth more than either.
// ANCHOR: hand_drawn_layouts_match_the_router
#[test]
fn hand_drawn_layouts_match_the_router() {
    for (mine, n) in [hero(), nor()] {
        assert_eq!(mine, layout(&n));
    }
}
// ANCHOR_END: hand_drawn_layouts_match_the_router

/// The `--break open` cut lands on net `a`'s top-row wire, as `--break open`
/// says, with the marker on its west tile, and DRC reports the OPEN on that
/// same tile: the gap between the piece the die input still reaches and the
/// piece that runs on to the cell pin.
#[test]
fn cut_wire_is_open() {
    for (mut l, n) in heroes() {
        let (cut, marker) = open_edit(&l).unwrap();
        let Edit::Link {
            x,
            y,
            layer: Layer::M1,
            ..
        } = cut
        else {
            panic!("not an M1 cut: {cut:?}");
        };
        assert_eq!(marker, (x, y));
        assert!(y < l.placement.top, "row {y} is not a top-margin row");
        let (e, w, a) = (extract(&l), l.grid.width(), l.placement.io[0]);
        assert_eq!(
            e.component[(y * w + x) * 2],
            e.component[(a.y * w + a.x) * 2]
        );
        apply(&mut l, &cut);
        assert_eq!(check(&l, &n), [(Rule::Open, x, y)]);
        assert_eq!(details(&l, &n), ["net a is broken into separate pieces"]);
    }
}

/// The `--break short` bridge is exactly one SHORT, reported where nets `a`
/// and `b` meet, which is the marker `--break short` draws: column 0, strictly
/// between the first two input pins. Before the short locator it was
/// reported at the merged piece's first tile, (2, 0), nowhere near the
/// bridge.
#[test]
fn bridge_is_short() {
    for (mut l, n) in heroes() {
        let (edits, (mx, my), _) = short_edits(&l).unwrap();
        let [a, b] = [l.placement.io[0], l.placement.io[1]];
        assert!(mx == 0 && a.y < my && my < b.y, "marker ({mx}, {my})");
        for e in &edits {
            apply(&mut l, e);
        }
        assert_eq!(check(&l, &n), [(Rule::Short, mx, my)]);
        assert_eq!(details(&l, &n), ["one piece of metal touches nets a and b"]);
    }
}

/// Removing the first via, where net `a` climbs onto its top row, leaves
/// two pieces that each still reach a pin: an OPEN, not a stub, reported on
/// the tile where the via was.
#[test]
fn remove_via_is_open() {
    for (mut l, n) in heroes() {
        let first = l.grid.tiles().iter().position(|t| t.via).unwrap();
        let (x, y) = (first % l.grid.width(), first / l.grid.width());
        apply(&mut l, &Edit::Via { x, y, add: false });
        assert_eq!(check(&l, &n), [(Rule::Open, x, y)]);
    }
}

/// A link drawn on empty tiles far from any wire is a piece of metal with no
/// pin: DANGLING at its first tile.
#[test]
fn stray_metal_is_dangling() {
    for (mut l, n) in heroes() {
        let (x, y) = far_from_metal(&l).unwrap();
        apply(
            &mut l,
            &Edit::Link {
                x,
                y,
                layer: Layer::M1,
                add: true,
            },
        );
        assert_eq!(check(&l, &n), [(Rule::Dangling, x, y)]);
        assert_eq!(details(&l, &n), [STUB]);
    }
}

/// A wire across a cell body is OBSTRUCTION on each body tile it covers,
/// and, reaching no pin, a stub; on the shared tile the rules sort in enum
/// order.
#[test]
fn wire_through_cell() {
    for (mut l, n) in heroes() {
        apply(
            &mut l,
            &Edit::Link {
                x: 8,
                y: 6,
                layer: Layer::M1,
                add: true,
            },
        );
        let found = [
            (Rule::Obstruction, 8, 6),
            (Rule::Dangling, 8, 6),
            (Rule::Obstruction, 9, 6),
        ];
        assert_eq!(check(&l, &n), found);
        assert_eq!(
            details(&l, &n)[0],
            "metal runs through the body of cell 0 (ND2)"
        );
    }
}

/// An off-die W bit on the first die input's pin tile is BOUNDS and nothing
/// else: not DANGLING too, and the pin stays connected.
#[test]
fn off_die_bit_is_bounds() {
    for (mut l, n) in heroes() {
        let io = l.placement.io[0];
        apply(
            &mut l,
            &Edit::OffDie {
                x: io.x,
                y: io.y,
                layer: Layer::M1,
            },
        );
        assert_eq!(check(&l, &n), [(Rule::Bounds, 0, 5)]);
        assert_eq!(details(&l, &n), ["a wire runs off the edge of the die"]);
    }
}

/// A via on the first M1-only tile is VIA and nothing else: it joins
/// nothing, so the connectivity is unchanged.
#[test]
fn via_without_m2_is_via() {
    for (mut l, n) in heroes() {
        let m1_only = |t: &Tile| t.m1 != 0 && t.m2 == 0 && !t.via;
        let i = l.grid.tiles().iter().position(m1_only).unwrap();
        let (x, y) = (i % l.grid.width(), i / l.grid.width());
        apply(&mut l, &Edit::Via { x, y, add: true });
        assert_eq!(check(&l, &n), [(Rule::Via, 3, 0)]);
        assert_eq!(details(&l, &n), ["a via is missing metal on one layer"]);
    }
}
