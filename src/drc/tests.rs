//! Unit tests for `drc.rs`. I keep them out of that file so it reads as
//! the design-rule check alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;
use crate::corrupt::fixtures::{blank, hero, nor, pin, wire};
use crate::corrupt::{Edit, apply};
use crate::extract::extract;
use crate::generate::DEFAULT_SEED;
use crate::layout;
use crate::place::fixtures;
use crate::rng::Rng;
use crate::route::Tile;

/// DRC on a layout as `(rule, x, y)` triples, which is what most tests
/// compare.
pub(super) fn check(l: &Layout, n: &Netlist) -> Vec<(Rule, usize, usize)> {
    drc(l, n, &extract(l))
        .iter()
        .map(|v| (v.rule, v.x, v.y))
        .collect()
}

/// The `detail` texts DRC reports, in order.
pub(super) fn details(l: &Layout, n: &Netlist) -> Vec<String> {
    drc(l, n, &extract(l))
        .into_iter()
        .map(|v| v.detail)
        .collect()
}

/// The first tile, in scan order, from which a two-tile M1 link would
/// sit with nothing around it: both tiles and every tile next to them
/// empty, and outside every cell.
pub(super) fn far_from_metal(l: &Layout) -> Option<(usize, usize)> {
    let g = &l.grid;
    let empty = |x, y| g.at(x, y).is_none_or(Tile::is_empty);
    let cells = &l.placement.cells;
    (0..g.height())
        .flat_map(|y| (0..g.width()).map(move |x| (x, y)))
        .find(|&(x, y)| {
            let around = (y.saturating_sub(1)..=y + 1)
                .all(|ny| (x.saturating_sub(1)..=x + 2).all(|nx| empty(nx, ny)));
            let inside = cells
                .iter()
                .any(|c| c.contains(x, y) || c.contains(x + 1, y));
            around && !inside && g.at(x + 1, y).is_some()
        })
}

/// Every layout the clean tests check: the two hand-drawn ones, then the
/// router's layout of every fixture netlist (the six examples and the
/// adders) and of the 500 random netlists the router's own tests use.
fn every_layout() -> Vec<(Layout, Netlist)> {
    let mut rng = Rng::new(DEFAULT_SEED);
    let random = (0..500).map(|_| fixtures::random(&mut rng));
    let routed = fixtures::all().into_iter().chain(random);
    let drawn = [hero(), nor()];
    drawn
        .into_iter()
        .chain(routed.map(|n| (layout(&n), n)))
        .collect()
}

/// The first routing track two nets share, if any: an M2 column, or an
/// M1 row in the top margin, whose metal is more than one piece.
fn shared_track(l: &Layout) -> Option<String> {
    let e = extract(l);
    let (w, h) = (l.grid.width(), l.grid.height());
    let pieces = |nodes: &mut dyn Iterator<Item = usize>| {
        let mut ids: Vec<usize> = nodes.filter_map(|i| e.component[i]).collect();
        ids.sort_unstable();
        ids.dedup();
        ids.len()
    };
    let column = (0..w).find(|&x| pieces(&mut (0..h).map(|y| (y * w + x) * 2 + 1)) > 1);
    let row = (0..l.placement.top).find(|&y| pieces(&mut (0..w).map(|x| (y * w + x) * 2)) > 1);
    column
        .map(|x| format!("M2 column {x}"))
        .or(row.map(|y| format!("top row {y}")))
}

/// Every clean layout meets every rule: the two hand-drawn ones (M2
/// crossing a pin's access tile included), and the router's layout of
/// every fixture and of 500 random netlists with one or two outputs.
#[test]
fn clean_layouts_pass() {
    for (i, (l, n)) in every_layout().iter().enumerate() {
        assert_eq!(drc(l, n, &extract(l)), [], "layout {i}: {n:?}");
    }
}

/// In every one of those layouts each M2 track and each top-margin row
/// is one piece of metal, so no two nets share a track.
#[test]
fn tracks_are_private() {
    for (i, (l, n)) in every_layout().iter().enumerate() {
        assert_eq!(shared_track(l), None, "layout {i}: {n:?}");
    }
}

/// A via on a tile with no metal at all is VIA too, and nothing else: a
/// via alone is not a piece of metal, so it is not also a stub.
#[test]
fn via_on_empty_tile_is_via() {
    let (mut l, n) = hero();
    let (x, y) = far_from_metal(&l).unwrap();
    apply(&mut l, &Edit::Via { x, y, add: true });
    assert_eq!(check(&l, &n), [(Rule::Via, x, y)]);
}

/// With three nets on one piece of metal, SHORT names the two lowest net
/// ids, not the first two it meets: the pins here carry nets 5, 9, 2.
#[test]
fn short_names_the_two_lowest_nets() {
    let (_, n) = hero();
    let mut l = blank(3, 1);
    wire(&mut l, &[(0, 0), (2, 0)]);
    l.placement.io = vec![pin(0, 0, 5), pin(1, 0, 9), pin(2, 0, 2)];
    assert_eq!(check(&l, &n), [(Rule::Short, 0, 0)]);
    assert_eq!(
        details(&l, &n),
        ["one piece of metal touches nets c and n5"]
    );
}

/// A pin with no metal is OPEN at that pin, whether it is the net's
/// source (the die input) or a sink (the cell input).
#[test]
fn bare_pin_is_open() {
    for (x, found) in [(0, (Rule::Open, 0, 5)), (6, (Rule::Open, 7, 5))] {
        let (mut l, n) = hero();
        apply(
            &mut l,
            &Edit::Link {
                x,
                y: 5,
                layer: Layer::M1,
                add: false,
            },
        );
        assert_eq!(check(&l, &n), [found]);
    }
}

/// Metal off all four edges of the die is four BOUNDS, sorted by row,
/// then column, and nothing else.
#[test]
fn metal_off_every_edge_is_bounds() {
    let (_, n) = hero();
    let mut l = blank(3, 3);
    wire(&mut l, &[(0, 1), (2, 1)]);
    wire(&mut l, &[(1, 0), (1, 2)]);
    apply(
        &mut l,
        &Edit::Via {
            x: 1,
            y: 1,
            add: true,
        },
    );
    l.placement.io = vec![pin(0, 1, 0), pin(2, 1, 0)];
    for (x, y, layer) in [
        (0, 1, Layer::M1),
        (2, 1, Layer::M1),
        (1, 0, Layer::M2),
        (1, 2, Layer::M2),
    ] {
        apply(&mut l, &Edit::OffDie { x, y, layer });
    }
    let bounds = [(1, 0), (0, 1), (2, 1), (1, 2)].map(|(x, y)| (Rule::Bounds, x, y));
    assert_eq!(check(&l, &n), bounds);
}

/// Every side bit that isn't half of a real link is reported, never
/// skipped: half a link (a DANGLING bit, and the OPEN it causes, reported
/// at the gap it leaves), a pair of wrong-way bits that point at each
/// other (which must not short `b` to `c`), a bit that names no side, and
/// a wrong-way bit off the die, which is BOUNDS.
#[test]
fn stray_bits_are_reported() {
    let cases = [
        (
            vec![(3, 0, E)],
            vec![(Rule::Open, 3, 0), (Rule::Dangling, 4, 0)],
        ),
        (
            vec![(4, 1, S), (4, 2, N)],
            vec![(Rule::Dangling, 4, 1), (Rule::Dangling, 4, 2)],
        ),
        (vec![(3, 0, 16)], vec![(Rule::Dangling, 3, 0)]),
        (vec![(3, 0, N)], vec![(Rule::Bounds, 3, 0)]),
    ];
    for (flips, found) in cases {
        let (mut l, n) = hero();
        for (x, y, bit) in flips {
            apply(
                &mut l,
                &Edit::SideBit {
                    x,
                    y,
                    layer: Layer::M1,
                    bit,
                },
            );
        }
        assert_eq!(check(&l, &n), found);
    }
}

/// An empty die, and a die with nothing on it, pass without dividing by
/// a zero width.
#[test]
fn empty_layouts_are_clean() {
    let (_, n) = hero();
    assert_eq!(check(&blank(0, 0), &n), []);
    assert_eq!(check(&blank(4, 3), &n), []);
}

/// Taking out any one via on a routed fixture is OPEN at that via's own
/// tile, and nothing else. The via climbing out of a driver's M1 pin is
/// the case that matters: there the source's piece is the M1 side and the
/// cut-off piece is the M2 track, so [`gap`] only finds the tile by
/// looking from an M2 node down to its M1 twin (`n ^ 1`). Mutation
/// testing showed nothing pinned that direction: with `n | 1` an M2 node
/// looked at itself, missed the via, and the OPEN fell back to the far
/// pin.
#[test]
fn removed_via_is_open_at_the_via() {
    let mut vias = 0;
    for n in fixtures::all() {
        let clean = layout(&n);
        let g = &clean.grid;
        let tiles = (0..g.height()).flat_map(|y| (0..g.width()).map(move |x| (x, y)));
        for (x, y) in tiles.filter(|&(x, y)| g.at(x, y).is_some_and(|t| t.via)) {
            let mut l = clean.clone();
            apply(&mut l, &Edit::Via { x, y, add: false });
            assert_eq!(
                check(&l, &n),
                [(Rule::Open, x, y)],
                "via at x={x} y={y}: {n:?}"
            );
            vias += 1;
        }
    }
    // Not vacuous: the fixtures have vias to take out.
    assert!(vias > 20, "only {vias} vias");
}

/// The six names, as reports print them.
#[test]
fn rule_labels() {
    let rules = [
        Rule::Short,
        Rule::Open,
        Rule::Obstruction,
        Rule::Bounds,
        Rule::Dangling,
        Rule::Via,
    ];
    let labels = rules.map(Rule::label);
    assert_eq!(
        labels,
        ["SHORT", "OPEN", "OBSTRUCTION", "BOUNDS", "DANGLING", "VIA"]
    );
}
