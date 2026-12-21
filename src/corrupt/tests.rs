//! Unit tests for `corrupt.rs`. I keep them out of that file so it reads as
//! the edit injector alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::fixtures::{blank, hero, pin, wire};
use super::*;

/// Adding a link that's already there, or removing one that isn't,
/// changes nothing: an edit sets or clears its bits, it never toggles
/// them. The sweep only proposes adds where a link is missing, so only
/// this test sees the difference.
#[test]
fn link_edits_are_idempotent() {
    for add in [true, false] {
        let mut l = blank(3, 3);
        let link = Edit::Link {
            x: 0,
            y: 1,
            layer: Layer::M1,
            add,
        };
        apply(&mut l, &link);
        let once = l.grid.clone();
        apply(&mut l, &link);
        assert_eq!(l.grid, once, "add: {add}");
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
        Some((
            vec![m2(5), m2(6), via(5), via(7)],
            (0, 6),
            [NetId(0), NetId(1)]
        ))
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

/// On the hero, `swap_edit` picks cell 0, `ND2(a, b)`, and its edit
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
/// `a` twice), there is nothing to swap.
#[test]
fn swap_needs_two_different_inputs() {
    let built = |src| crate::synth::synth(&crate::parse::parse(src).unwrap()).unwrap();
    assert_eq!(swap_edit(&built("a&~b|c^d")).map(|s| s.0), Some(1));
    for src in ["~a", "a&a"] {
        assert!(swap_edit(&built(src)).is_none(), "{src}");
    }
}

/// Clearing one half of a link, on one tile only, leaves a bit that no
/// neighbour answers, and DANGLING (or BOUNDS at the edge) fires on any
/// such bit by construction. That argument is why the sweep never needs
/// `SideBit` toggles (its one single-bit edit is the off-die one). This
/// test spot-checks it: the lowest set bit of each of the first 20 metal
/// tiles of the routed hero, cleared one at a time.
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
