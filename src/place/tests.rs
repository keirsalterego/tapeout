//! Unit tests for `place.rs`. I keep them out of that file so it reads as
//! the placer alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::fixtures::*;
use super::*;
use crate::generate::DEFAULT_SEED;
use crate::rng::Rng;

/// A two-input cell's pins split into inputs A, B and output Y, and its
/// rectangle covers exactly 5 × 3 tiles from its corner.
#[test]
fn cell_pins_and_extent() {
    let pin = |x, y, n| Pin {
        x,
        y,
        net: NetId(n),
    };
    let cell = Cell {
        gate: 0,
        kind: GateKind::Nand2,
        x: 4,
        y: 3,
        pins: vec![pin(4, 3, 0), pin(4, 5, 1), pin(8, 4, 3)],
    };
    assert_eq!(cell.inputs().len(), 2);
    assert_eq!(cell.output().map(|p| p.net), Some(NetId(3)));
    assert_eq!(cell.pin_names(), ["A", "B", "Y"]);
    assert!(cell.contains(4, 3) && cell.contains(8, 5));
    assert!(!cell.contains(9, 4) && !cell.contains(4, 6) && !cell.contains(3, 3));
}

/// No two cells overlap, and every cell keeps a free tile on all four
/// sides inside the die, on every fixture. The router counts on both: a
/// wire may never cross a cell body, and the edges hold only the die pins.
#[test]
fn no_overlap_and_in_bounds() {
    for n in all() {
        let p = place(&n);
        for (i, a) in p.cells.iter().enumerate() {
            assert!(a.x >= 1 && a.y >= 1, "cell {i} touches the edge: {p:?}");
            assert!(
                a.x + CELL_W < p.width && a.y + CELL_H < p.height,
                "cell {i}: {p:?}"
            );
            for (j, b) in p.cells.iter().enumerate().skip(i + 1) {
                let apart = a.x + CELL_W <= b.x
                    || b.x + CELL_W <= a.x
                    || a.y + CELL_H <= b.y
                    || b.y + CELL_H <= a.y;
                assert!(apart, "cells {i} and {j} overlap: {p:?}");
            }
        }
    }
}

/// Input pins sit on a cell's west edge (A on row 0 and B on row 2, or an
/// inverter's A on row 1), the output on its east edge on row 1, and each
/// pin carries the net its gate reads or drives, in pin order.
#[test]
fn pins_on_cell_edges() {
    for n in all() {
        for c in place(&n).cells {
            let gate = &n.gates[c.gate];
            let rows: Vec<usize> = c.inputs().iter().map(|q| q.y - c.y).collect();
            let want: &[usize] = if c.kind == GateKind::Inv {
                &[1]
            } else {
                &[0, 2]
            };
            assert_eq!(rows, want, "cell {}", c.gate);
            assert!(c.inputs().iter().all(|q| q.x == c.x), "cell {}", c.gate);
            let nets: Vec<NetId> = c.inputs().iter().map(|q| q.net).collect();
            assert_eq!(nets, gate.inputs, "cell {}", c.gate);
            let y = c.output().map(|q| (q.x, q.y, q.net));
            assert_eq!(y, Some((c.x + 4, c.y + 1, gate.output)), "cell {}", c.gate);
        }
    }
}

/// The half adder's roots (`XR2 → s` is shallower than `INV → co`) both go
/// in the last column, `s` above `co` because the formula names it first,
/// and each die output pin sits on the east edge, on its root's `Y` row.
#[test]
fn roots_in_last_column() {
    let p = place(&half_adder());
    let last = p.cells.iter().map(|c| c.x).max();
    let (s, co) = (&p.cells[0], &p.cells[2]);
    assert_eq!((Some(s.x), Some(co.x)), (last, last));
    assert!(s.y < co.y);
    let outs: Vec<(usize, usize)> = p.io[2..].iter().map(|q| (q.x, q.y)).collect();
    assert_eq!(outs, [(p.width - 1, s.y + 1), (p.width - 1, co.y + 1)]);
}

/// Die sizes I worked out by hand from the placement and routing rules,
/// before this code existed. Agreeing with a count made without the code,
/// on five designs, pins the demand count and the height rule.
#[test]
fn die_sizes_match_model() {
    let size = |n: Netlist| {
        let p = place(&n);
        (p.width, p.height)
    };
    assert_eq!(size(hero()), (23, 11));
    assert_eq!(size(mux()), (33, 15));
    assert_eq!(size(majority()), (43, 21));
    assert_eq!(size(adder6()), (36, 20));
    assert_eq!(size(adder8()), (46, 26));
}

/// The hero placed by hand from the rules above. Four top-routed nets (`a
/// b c n3`) make `top` 5. Gap 0 carries a, b, c out and a, b in (demand 5,
/// 6 wide); gap 1 carries n3 out and n3, c in (demand 3, 4 wide); the last
/// gap only passes the root's output (1 wide).
#[test]
fn hero_placement_by_hand() {
    let p = place(&hero());
    assert_eq!((p.top, &p.gap_x[..]), (5, &[1, 12, 21][..]));
    let corners: Vec<(usize, usize)> = p.cells.iter().map(|c| (c.x, c.y)).collect();
    assert_eq!(corners, [(7, 5), (16, 5)]);
    let io: Vec<(usize, usize, usize)> = p.io.iter().map(|q| (q.x, q.y, q.net.0)).collect();
    assert_eq!(io, [(0, 5, 0), (0, 7, 1), (0, 9, 2), (22, 6, 4)]);
}

/// The barycenter sweep reorders a column. In the 6-gate adder, column 1
/// holds `XR2 → n3`, `ND2 → n5` and `XR2 → n6`, all reading a and b, and
/// their sinks differ: n3 feeds the `s` root's A (row 8), n6 feeds the
/// column-2 NAND's B (row 10), n5 feeds the `co` root's A (row 12). So the
/// backward sweep stacks gates 0, 3, 2, where gate order alone would give
/// 0, 2, 3.
#[test]
fn barycenter_orders_by_sink_rows() {
    let p = place(&adder6());
    let y = |g: usize| p.cells[g].y;
    assert_eq!((y(0), y(3), y(2)), (8, 12, 16));
}

/// Every column between the first and the last is stacked in the order
/// of its gates' sinks, and each of those gates has exactly one sink,
/// as [`barycenter`] assumes. The adder above has sinks in different
/// cells, two rows apart; random netlists also put two gates on the A
/// and B pins of one cell (rows 0 and 2 of that cell, also two apart),
/// where an off-by-one in the comparison would swap them.
#[test]
fn every_column_follows_its_sinks() {
    let mut rng = Rng::new(DEFAULT_SEED);
    let randoms = (0..300).map(|_| random(&mut rng));
    for (i, n) in all().into_iter().chain(randoms).enumerate() {
        let p = place(&n);
        let mut stacks = columns(&n);
        for stack in &mut stacks {
            stack.sort_by_key(|&g| p.cells[g].y);
        }
        let sink = sink_rows(&n, &stacks);
        let last = stacks.len().saturating_sub(1);
        for stack in stacks.iter().take(last).skip(1) {
            let rows: Vec<usize> = stack
                .iter()
                .map(|&g| match sink[n.gates[g].output.0][..] {
                    [row] => row,
                    ref rows => panic!("netlist {i}: gate {g} has sinks {rows:?}"),
                })
                .collect();
            assert!(rows.is_sorted(), "netlist {i}: {rows:?}");
        }
    }
}
