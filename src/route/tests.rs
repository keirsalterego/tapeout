//! Unit tests for `route.rs`. I keep them out of that file so it reads as
//! the router alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;
use crate::generate::{DEFAULT_SEED, EXAMPLES};
use crate::parse::parse;
use crate::place::{CELL_H, CELL_W, Cell, Pin, fixtures};
use crate::rng::Rng;
use crate::synth::{NetId, synth};
use crate::{layout, layout_with};

/// One step past the east edge is off the die, not the next row's first
/// tile: the row-major index of `(w, y)` is `(0, y + 1)`'s, so only the
/// bounds check tells them apart. Same for `at_mut`, and for the south
/// edge, where the index runs off the end of the tiles, so `get` already
/// says `None`; a row so large that `y * w` overflows is off the die too.
#[test]
fn at_is_none_one_past_each_edge() {
    let mut g = Grid::new(3, 2);
    g.at_mut(0, 1).unwrap().m1 = 1;
    assert_eq!(g.at(3, 0), None);
    assert!(g.at_mut(3, 0).is_none());
    assert_eq!(g.at(0, 2), None);
    assert!(g.at_mut(0, 2).is_none());
    assert_eq!(g.at(2, 1).map(|t| t.m1), Some(0));
    assert_eq!(g.at(0, 1).map(|t| t.m1), Some(1));
    assert_eq!(g.at(0, usize::MAX), None);
}

/// The side bits are four distinct single bits, M1 uses only E and W, M2
/// only N and S, and `opposite` pairs them up. Every later stage leans on
/// these four constants, so I pin them, and the three masks made of them.
#[test]
fn side_bits_are_distinct_and_paired() {
    assert_eq!((M1_SIDES, M2_SIDES, SIDES), (E | W, N | S, E | W | N | S));
    for d in [E, W, N, S] {
        assert_eq!(d.count_ones(), 1);
        assert_eq!(opposite(opposite(d)), d);
        assert_ne!(opposite(d), d);
    }
    assert_eq!(opposite(0), 0);
    assert_eq!(opposite(E | W), 0);
}

/// Neighbours step one tile in the named direction and stop at every edge
/// of the die, including the north and west edges, where a careless
/// `x - 1` would underflow.
#[test]
fn neighbours_stop_at_the_edges() {
    let g = Grid::new(3, 2);
    assert_eq!(g.neighbour(0, 0, E), Some((1, 0)));
    assert_eq!(g.neighbour(0, 0, S), Some((0, 1)));
    assert_eq!(g.neighbour(0, 0, W), None);
    assert_eq!(g.neighbour(0, 0, N), None);
    assert_eq!(g.neighbour(2, 1, E), None);
    assert_eq!(g.neighbour(2, 1, S), None);
    assert_eq!(g.neighbour(1, 1, 0), None);
    assert_eq!(g.at(2, 1), Some(Tile::default()));
    assert_eq!(g.at(3, 0), None);
    assert_eq!(g.at(0, 2), None);
}

/// One check on a routed netlist: `Some` describes the first problem it
/// finds. Every check reads only the grid and the placement's pin labels,
/// the information the extractor and DRC will have, never the router's
/// internals.
type Check = fn(&Netlist, &Layout) -> Option<String>;

/// Lays out every netlist in `netlists` and runs `check` on it. This is
/// the reusable form of each test below: `routes_examples` feeds it the
/// six `EXAMPLES` through `synth`, the rest the hand-derived fixtures
/// (which synthesis is tested to match).
fn assert_all(netlists: &[Netlist], check: Check) {
    for (i, n) in netlists.iter().enumerate() {
        assert_eq!(check(n, &layout(n)), None, "netlist {i}: {n:?}");
    }
}

/// Every pin with its outward side: `E` for the pins that drive a net (die
/// inputs and cell outputs), `W` for the pins a net drives (cell inputs
/// and die outputs).
fn pins(n: &Netlist, l: &Layout) -> Vec<(Pin, u8)> {
    let (die_in, die_out) = l.placement.io.split_at(n.inputs.len());
    let cells = &l.placement.cells;
    let outputs = cells.iter().filter_map(Cell::output);
    let inputs = cells.iter().flat_map(Cell::inputs);
    let east = die_in.iter().chain(outputs).map(|&q| (q, E));
    east.chain(inputs.chain(die_out).map(|&q| (q, W))).collect()
}

/// Walks from each net's source pin, on M1, over every side bit its
/// neighbour answers and through every via, and returns the net with
/// the (tile, layer) nodes it reached, numbered `(y * w + x) * 2 + layer`.
/// It reads geometry only, the way the extractor will.
fn walks(n: &Netlist, l: &Layout) -> Vec<(NetId, Vec<bool>)> {
    let g = &l.grid;
    let sources = pins(n, l).into_iter().filter(|&(_, side)| side == E);
    let walk = |src: Pin| {
        let mut seen = vec![false; g.tiles().len() * 2];
        let mut todo = vec![(src.x, src.y, Layer::M1)];
        while let Some((x, y, layer)) = todo.pop() {
            let node = (y * g.width() + x) * 2 + layer as usize;
            if std::mem::replace(&mut seen[node], true) {
                continue;
            }
            let tile = g.at(x, y).unwrap();
            if tile.via {
                todo.push((x, y, [Layer::M2, Layer::M1][layer as usize]));
            }
            for d in [E, W, N, S] {
                let next = g.neighbour(x, y, d).filter(|&(a, b)| {
                    tile.connects(layer, d) && g.at(a, b).unwrap().connects(layer, opposite(d))
                });
                todo.extend(next.map(|(a, b)| (a, b, layer)));
            }
        }
        (src.net, seen)
    };
    sources.map(|(src, _)| walk(src)).collect()
}

/// The walk from each net's source pin reaches every pin labelled with
/// that net (no break) and no other pin (no short).
fn walk_reaches_exactly_its_pins(n: &Netlist, l: &Layout) -> Option<String> {
    let w = l.grid.width();
    walks(n, l).into_iter().find_map(|(net, seen)| {
        let pins = pins(n, l).into_iter();
        let mut wrong = pins.filter(|(q, _)| seen[(q.y * w + q.x) * 2] != (q.net == net));
        wrong
            .next()
            .map(|(q, _)| format!("net {}: walk vs the pin at {q:?}", net.0))
    })
}

/// M1 carries only E and W bits, M2 only N and S.
fn layers_keep_direction(_: &Netlist, l: &Layout) -> Option<String> {
    let mut tiles = l.grid.tiles().iter();
    let bad = tiles.position(|t| t.m1 & !(E | W) != 0 || t.m2 & !(N | S) != 0);
    bad.map(|i| format!("tile {i} has metal against its layer's direction"))
}

/// Every via sits on metal on both layers.
fn vias_have_both_layers(_: &Netlist, l: &Layout) -> Option<String> {
    let mut tiles = l.grid.tiles().iter();
    let bad = tiles.position(|t| t.via && (t.m1 == 0 || t.m2 == 0));
    bad.map(|i| format!("the via on tile {i} lacks a layer"))
}

/// Inside each cell's 5 × 3 rectangle, only the cell's own pin tiles hold
/// metal.
fn cell_bodies_are_empty(_: &Netlist, l: &Layout) -> Option<String> {
    l.placement.cells.iter().find_map(|c| {
        let body = (c.y..c.y + CELL_H).flat_map(|y| (c.x..c.x + CELL_W).map(move |x| (x, y)));
        let mut metal = body.filter(|&(x, y)| {
            !c.pins.iter().any(|q| (q.x, q.y) == (x, y)) && !l.grid.at(x, y).unwrap().is_empty()
        });
        metal
            .next()
            .map(|xy| format!("metal at {xy:?} inside cell {}", c.gate))
    })
}

/// The pin contract: a pin tile holds M1 reaching only its outward side,
/// no M2 and no via, and its access tile's M1 reaches back into it.
fn pins_face_outward(n: &Netlist, l: &Layout) -> Option<String> {
    pins(n, l).into_iter().find_map(|(q, side)| {
        let pin = l.grid.at(q.x, q.y).unwrap();
        let access = l
            .grid
            .neighbour(q.x, q.y, side)
            .and_then(|(x, y)| l.grid.at(x, y));
        let entered = access.is_some_and(|t| t.connects(Layer::M1, opposite(side)));
        let ok = entered
            && pin
                == Tile {
                    m1: side,
                    ..Tile::default()
                };
        (!ok).then(|| format!("the pin {q:?} breaks the contract: {pin:?}"))
    })
}

/// Track privacy, with a shadow owner map: every (tile, layer) a net's
/// walk reaches belongs to that net alone, and no metal is left over that
/// no net reaches.
fn nets_own_their_metal(n: &Netlist, l: &Layout) -> Option<String> {
    let mut owner: Vec<Option<NetId>> = vec![None; l.grid.tiles().len() * 2];
    for (net, seen) in walks(n, l) {
        for (i, _) in seen.iter().enumerate().filter(|(_, s)| **s) {
            if let Some(other) = owner[i].replace(net) {
                return Some(format!("nets {} and {} share node {i}", other.0, net.0));
            }
        }
    }
    let mut stray = l.grid.tiles().iter().enumerate().filter(|(i, t)| {
        (t.m1 != 0 && owner[2 * i].is_none()) || (t.m2 != 0 && owner[2 * i + 1].is_none())
    });
    stray
        .next()
        .map(|(i, _)| format!("metal on tile {i} belongs to no net"))
}

/// Placement and routing agree on every gap: its first column (beside the
/// west pins) holds no track, and every other column holds one, so the
/// gap is exactly as wide as the router needs.
fn gaps_are_compact(_: &Netlist, l: &Layout) -> Option<String> {
    let p = &l.placement;
    p.gap_x.iter().find_map(|&gx| {
        let end = p.cells.iter().map(|c| c.x).filter(|&x| x > gx).min();
        let mut columns = gx..end.unwrap_or(p.width - 1);
        let track = |x| (0..p.height).any(|y| l.grid.at(x, y).unwrap().m2 != 0);
        let bad = columns.find(|&x| track(x) != (x > gx));
        bad.map(|x| format!("column {x} of the gap at {gx}"))
    })
}

/// On each of the six examples, parsed and synthesised the way `run`
/// does it, each net's walk reaches exactly the pins labelled with it.
/// This is the router's whole job, read back from the geometry.
#[test]
fn routes_examples() {
    let examples = EXAMPLES.map(|src| synth(&parse(src).unwrap()).unwrap());
    assert_all(&examples, walk_reaches_exactly_its_pins);
}

/// M1 runs only east–west and M2 only north–south.
#[test]
fn layers_respect_direction() {
    assert_all(&fixtures::all(), layers_keep_direction);
}

/// A via only joins two layers that both carry metal.
#[test]
fn vias_only_where_both_layers() {
    assert_all(&fixtures::all(), vias_have_both_layers);
}

/// Wires never cross a cell body; a cell holds metal only on
/// its pins.
#[test]
fn no_metal_in_cell_bodies() {
    assert_all(&fixtures::all(), cell_bodies_are_empty);
}

/// Every pin is entered on M1 from its outward side only, and no pin
/// tile has M2.
#[test]
fn pins_entered_from_outward_side() {
    assert_all(&fixtures::all(), pins_face_outward);
}

/// A [`Tile`] is side bits and a via, nothing else; a [`Grid`] is its
/// size and its tiles; a [`Layout`] is the placement it was given and
/// the grid. The patterns have no `..`, so adding any field, a net id
/// above all, to any of the three stops this test from compiling.
// ANCHOR: grid_has_no_net_ids
#[test]
fn grid_has_no_net_ids() {
    let Tile { m1, m2, via } = Tile::default();
    assert_eq!((m1, m2, via), (0, 0, false));
    let Grid { w, h, tiles } = Grid::new(2, 1);
    assert_eq!((w, h, tiles), (2, 1, vec![Tile::default(); 2]));
    let _only_these = |l: Layout| {
        let Layout { placement, grid } = l;
        (placement, grid)
    };
}
// ANCHOR_END: grid_has_no_net_ids

/// The hero's vias, derived by hand from the fixed track order.
/// Gap 0 holds the source tracks of a, b, c (x = 2, 3, 4, by pin row) and
/// the sink tracks of a, b (x = 5, 6, by topmost sink row); gap 1 holds
/// n3's source track (x = 13) and the sink tracks of n3 and c (x = 14,
/// 15). Top rows 0 to 3 belong to a, b, c, n3; row 4 stays empty. Each
/// track has one via on its top row and one on its pin row.
#[test]
fn hero_tracks_follow_the_fixed_order() {
    let g = layout(&fixtures::hero()).grid;
    let all = (0..g.height()).flat_map(|y| (0..g.width()).map(move |x| (x, y)));
    let vias: Vec<String> = all
        .filter(|&(x, y)| g.at(x, y).unwrap().via)
        .map(|(x, y)| format!("{x},{y}"))
        .collect();
    // In scan order (row by row). Per net, as (track, row): a is (2, 5)
    // (2, 0) (5, 0) (5, 5); b is (3, 7) (3, 1) (6, 1) (6, 7); c is (4, 9)
    // (4, 2) (15, 2) (15, 7); n3 is (13, 6) (13, 3) (14, 3) (14, 5).
    let want = "2,0 5,0 3,1 6,1 4,2 15,2 13,3 14,3 2,5 5,5 14,5 13,6 3,7 6,7 15,7 4,9";
    assert_eq!(vias.join(" "), want);
    assert!(
        (0..g.width()).all(|x| g.at(x, 4).unwrap().m1 == 0),
        "row 4 stays empty"
    );
    assert_eq!(
        g.at(21, 6).unwrap().m1,
        E | W,
        "the root runs straight to its die pin"
    );
}

/// The router wires pins by their placement labels, never by the
/// netlist. The label swaps rely on it: with the A and B labels of the
/// hero's first NAND exchanged, the wiring changes, and every labelled
/// pin is still connected to exactly its own net.
#[test]
fn router_follows_pin_labels() {
    let n = fixtures::hero();
    let swapped = layout_with(&n, |p| {
        let pins = &mut p.cells[0].pins;
        let a = pins[0].net;
        pins[0].net = pins[1].net;
        pins[1].net = a;
    });
    assert_eq!(walk_reaches_exactly_its_pins(&n, &swapped), None);
    assert_ne!(swapped.grid, layout(&n).grid);
}

/// Every check above, together, for `random_netlists_route_cleanly`.
const CHECKS: [Check; 7] = [
    walk_reaches_exactly_its_pins,
    layers_keep_direction,
    vias_have_both_layers,
    cell_bodies_are_empty,
    pins_face_outward,
    nets_own_their_metal,
    gaps_are_compact,
];

/// "Cannot fail", checked on 500 random netlists: 1 or 2 outputs, up to
/// 4 inputs and 8 gates, any gate kinds, no shared gates. Synthesis can
/// also build 3 to 8 outputs (`x = ~a; y = ~b; z = ~c`), which this
/// generator never draws. Every check above must pass on every one. The
/// last line makes sure the generator really reached its largest shapes.
#[test]
fn random_netlists_route_cleanly() {
    let mut rng = Rng::new(DEFAULT_SEED);
    let (mut two_outputs, mut eight_gates) = (0, 0);
    for case in 0..500 {
        let n = fixtures::random(&mut rng);
        let l = layout(&n);
        for check in CHECKS {
            if let Some(e) = check(&n, &l) {
                panic!("case {case}: {e}\n{n:?}");
            }
        }
        two_outputs += usize::from(n.outputs.len() == 2);
        eight_gates += usize::from(n.gates.len() == 8);
    }
    assert!(
        two_outputs > 0 && eight_gates > 0,
        "{two_outputs} {eight_gates}"
    );
}
