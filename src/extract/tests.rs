//! Unit tests for `extract.rs`. I keep them out of that file so it reads as
//! the extractor alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;
use crate::corrupt::fixtures::{blank, hero};
use crate::corrupt::{Edit, apply};
use crate::synth::NetId;

/// Draws `len` links of `layer` starting at `(x0, y0)`: eastwards on M1,
/// southwards on M2, the way each layer runs.
fn draw(l: &mut Layout, layer: Layer, (x0, y0): (usize, usize), len: usize) {
    for i in 0..len {
        let (x, y) = match layer {
            Layer::M1 => (x0 + i, y0),
            Layer::M2 => (x0, y0 + i),
        };
        apply(
            l,
            &Edit::Link {
                x,
                y,
                layer,
                add: true,
            },
        );
    }
}

/// An M1 wire and an M2 wire crossing at a tile are two pieces of metal;
/// a via at the crossing makes them one. The numbering follows the scan:
/// the M2 wire starts on row 0, so it is component 0.
#[test]
fn crossing_needs_a_via() {
    let mut l = blank(3, 3);
    draw(&mut l, Layer::M1, (0, 1), 2);
    draw(&mut l, Layer::M2, (1, 0), 2);
    let e = extract(&l);
    assert_eq!(e.component_count, 2);
    let at = |e: &Extraction, x, y, layer| e.component[node(3, x, y, layer)];
    assert_eq!(at(&e, 1, 0, Layer::M2), Some(0));
    assert_eq!(at(&e, 0, 1, Layer::M1), Some(1));
    assert_eq!(at(&e, 1, 1, Layer::M2), Some(0));
    assert_eq!(at(&e, 0, 0, Layer::M1), None);
    apply(
        &mut l,
        &Edit::Via {
            x: 1,
            y: 1,
            add: true,
        },
    );
    let e = extract(&l);
    assert_eq!(e.component_count, 1);
    assert_eq!(at(&e, 2, 1, Layer::M1), Some(0));
}

/// A via joins nothing when one of its layers is empty, and a lone via
/// on an empty tile is not metal at all.
#[test]
fn via_needs_metal_on_both_layers() {
    let mut l = blank(3, 1);
    draw(&mut l, Layer::M1, (0, 0), 1);
    apply(
        &mut l,
        &Edit::Via {
            x: 0,
            y: 0,
            add: true,
        },
    );
    apply(
        &mut l,
        &Edit::Via {
            x: 2,
            y: 0,
            add: true,
        },
    );
    let e = extract(&l);
    assert_eq!(e.component_count, 1);
    assert_eq!(e.component.iter().flatten().count(), 2);
}

/// Half a link joins nothing, and neither do bits that point the wrong
/// way for their layer, even when the two tiles point at each other.
#[test]
fn half_links_and_wrong_way_bits_never_connect() {
    // (0,0) reaches east, but (1,0) doesn't reach back; (1,0)-(2,0) is a
    // real link.
    let mut l = blank(3, 2);
    apply(
        &mut l,
        &Edit::SideBit {
            x: 0,
            y: 0,
            layer: Layer::M1,
            bit: E,
        },
    );
    draw(&mut l, Layer::M1, (1, 0), 1);
    // M1 at (0,1) and M1 at (0,0) would meet north-south, which M1
    // doesn't run.
    apply(
        &mut l,
        &Edit::SideBit {
            x: 0,
            y: 0,
            layer: Layer::M1,
            bit: S,
        },
    );
    apply(
        &mut l,
        &Edit::SideBit {
            x: 0,
            y: 1,
            layer: Layer::M1,
            bit: N,
        },
    );
    let e = extract(&l);
    assert_eq!(e.component_count, 3);
    assert_ne!(
        e.component[node(3, 0, 0, Layer::M1)],
        e.component[node(3, 1, 0, Layer::M1)]
    );
    assert_eq!(
        e.component[node(3, 1, 0, Layer::M1)],
        e.component[node(3, 2, 0, Layer::M1)]
    );
}

/// Pins map to their tile's M1 component in pin order. A pin with no
/// metal, or off the die, gets `None`; in particular the pin at `x == w`
/// must not read the first tile of the next row, which has metal here.
#[test]
fn pins_land_on_their_own_tile_only() {
    let mut l = blank(2, 2);
    draw(&mut l, Layer::M1, (0, 1), 1);
    let pin = |x, y| Pin {
        x,
        y,
        net: NetId(0),
    };
    l.placement.io = vec![pin(1, 1), pin(0, 0), pin(2, 0), pin(9, 9)];
    assert_eq!(extract(&l).pin_component, [Some(0), None, None, None]);
}

/// One wire 100,000 tiles long, over a thousand times the widest die
/// tapeout draws, is still one component, labelled to its last tile. The
/// fill keeps its work list in a `Vec` on the heap, so a wire's length is
/// bounded by memory, not by the thread's stack.
#[test]
fn long_wire_fills_without_recursion() {
    let mut l = blank(100_000, 1);
    draw(&mut l, Layer::M1, (0, 0), 99_999);
    let e = extract(&l);
    assert_eq!(e.component_count, 1);
    assert!(e.component.iter().step_by(2).all(|c| *c == Some(0)));
}

/// The empty layout extracts to nothing, without dividing by its zero
/// width.
#[test]
fn empty_layout_has_no_components() {
    let e = extract(&blank(0, 0));
    assert_eq!(
        e,
        Extraction {
            component: vec![],
            pin_component: vec![],
            component_count: 0
        }
    );
}

/// On the hand-drawn hero every net is exactly one component, numbered
/// by where it first appears in the scan: `a` starts at (2,0), `b` at
/// (3,1), `c` at (4,2), `n3` at (13,3), `out` at (20,6). The pins map in
/// pin order: the two cells' A, B, Y, then the die pins a, b, c, out.
#[test]
fn hero_has_one_component_per_net() {
    let (l, _) = hero();
    let e = extract(&l);
    assert_eq!(e.component_count, 5);
    let ids = [0, 1, 3, 3, 2, 4, 0, 1, 2, 4].map(Some);
    assert_eq!(e.pin_component, ids);
}
