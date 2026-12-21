//! Extraction: rediscovering every electrical connection from the metal
//! alone.
//!
//! # What extraction is
//!
//! Once a layout is drawn, nobody on a chip team believes the drawing tool
//! about what it connected. The masks that go to the factory are only
//! shapes: rectangles of metal on each layer, and the vias between layers.
//! So before anything is checked, a tool called an **extractor** reads those
//! shapes and works out which of them touch. Every set of shapes that touch
//! each other, directly or through other shapes, is one piece of conducting
//! metal, one electrical node. Which pins land on which node is the circuit
//! the layout really builds, whatever the router meant to build.
//!
//! tapeout's shapes are tiles. A tile records, for each of its two metal
//! layers, which of its sides the metal reaches (its side bits), and whether
//! a via joins the layers there ([`crate::route`] explains the encoding). The
//! grid stores no net ids at all. That's the point of this module: the router
//! can't tell the checker what it meant, so the checker has to find out what
//! it drew. "The checker never trusts the router" rests on this file.
//!
//! # The rule for "touching"
//!
//! Two neighbouring tiles touch on a layer only when **both** point at each
//! other: the west tile's metal reaches its east side and the east tile's
//! metal reaches its west side. Think of each tile's metal as a strip that
//! stops at the tile edge unless its side bit says it reaches across. If only
//! one strip reaches the shared edge, there is still a gap between them, and
//! no current crosses a gap.
//!
//! I could have said "either side bit is enough". That would make one stray
//! bit a connection: a single corrupted bit could silently join two nets,
//! and the checker would report the result as wired, not as damaged. With
//! the mutual rule, a lone bit joins nothing, and DRC (design rule checking,
//! the next stage) reports it as a stub (its DANGLING rule).
//!
//! Each layer also has a direction. M1 runs east and west, M2 north and
//! south. A side bit pointing the other way (`N` on M1, say) describes a
//! shape the layer doesn't make in tapeout's process, so I never follow it,
//! even if the neighbour points back. DRC reports it instead of ignoring it.
//!
//! Vias are the third way metal connects. A via in a tile where both layers
//! carry metal joins that tile's M1 to its M2. A via with metal on only one
//! layer joins nothing, because there's nothing on the other end to land on.
//!
//! # How it works: flood fill
//!
//! Every (tile, layer) pair with metal is a **node**, numbered
//! `(y * w + x) * 2 + layer` (M1 is 0, M2 is 1). We scan the nodes in that
//! order, which is the order (y, x, layer). At the first node that has metal
//! and no component yet, we start a new component and flood-fill from it:
//! keep a stack of nodes to visit, pop one, push every node it touches that
//! isn't labelled yet, until the stack is empty. Then the scan continues.
//!
//! A node touches at most three others: one or two neighbours along its
//! layer's direction, and the other layer of its own tile through a via.
//! Treating the via as one more edge of the same fill gives exactly the
//! components you would get by filling each layer on its own and then
//! merging through the vias, in one pass and without a merge step.
//!
//! The fill uses an explicit stack, never recursion. A recursive fill can go
//! one call deeper for every tile of a component, and a deep enough
//! recursion overflows the thread's stack (1 MB on Windows' main thread),
//! which is a crash no test of a small die would show. An explicit `Vec`
//! grows on the heap instead, so its only limit is memory.
//!
//! I rejected union-find for this file, although it is the other textbook way
//! to label components. Union-find is the independent oracle instead: the
//! corruption sweep uses it to judge every edit the checks pass, and
//! `oracle_partition_matches_extract` compares it with this extractor on
//! thousands of damaged layouts. Two different algorithms that agree there
//! is evidence; the same algorithm written twice is not.
//!
//! # Where it sits, and what it promises
//!
//! Extraction comes after routing in the pipeline, and reads only the
//! [`Layout`] (the grid and the pin positions) and hands an [`Extraction`] to
//! DRC, which judges the connections against the wiring rules, and to LVS,
//! which rebuilds a netlist from the components the pins landed on. The
//! invariants they rely on:
//!
//! - `component[i]` is `Some` exactly when node `i` has metal, that is, when
//!   the tile has side bits on that layer.
//! - Component ids are `0..component_count` with no gaps, numbered in the
//!   scan order of each component's first node, so the same metal always gets
//!   the same numbers.
//! - `pin_component` follows [`pins`] order, and a pin's component is the one
//!   of its tile's M1 node (every pin is on M1).

use crate::place::{Pin, Placement};
use crate::route::{E, Grid, Layer, Layout, M1_SIDES, M2_SIDES, N, S, W, opposite};

/// The connectivity of a layout: which piece of metal every node belongs to,
/// and which piece every pin landed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extraction {
    /// The component of each node, indexed `(y * w + x) * 2 + layer` with M1
    /// as 0 and M2 as 1; `None` where that layer of that tile has no metal.
    /// Length `2 * w * h`.
    pub component: Vec<Option<usize>>,
    /// The component of each pin's M1 node, in [`pins`] order (cell pins in
    /// cell order, then the die's io pins); `None` for a pin with no metal
    /// under it or a pin off the die.
    pub pin_component: Vec<Option<usize>>,
    /// How many components there are. Ids run `0..component_count`.
    pub component_count: usize,
}

/// Every pin of a placement in the one order the checkers share: each
/// cell's pins in cell order (`A`, `B`, `Y`), then the die's io pins (inputs,
/// then outputs).
///
/// [`Extraction::pin_component`] is aligned with this order, and DRC walks
/// pins in it, so it lives in one place.
pub fn pins(p: &Placement) -> impl Iterator<Item = &Pin> {
    p.cells.iter().flat_map(|c| &c.pins).chain(&p.io)
}

/// The node number of `layer` at `(x, y)` on a grid `w` tiles wide.
///
/// The caller makes sure `(x, y)` is on the die: with `x >= w`, the formula
/// would quietly name a tile on the next row.
pub(crate) fn node(w: usize, x: usize, y: usize, layer: Layer) -> usize {
    let layer = match layer {
        Layer::M1 => 0,
        Layer::M2 => 1,
    };
    (y * w + x) * 2 + layer
}

/// The layer a node number is on: even nodes are M1, odd ones M2.
pub(crate) fn layer_of(node: usize) -> Layer {
    if node.is_multiple_of(2) {
        Layer::M1
    } else {
        Layer::M2
    }
}

// ANCHOR: link
/// The tile that `layer`'s metal at `(x, y)` reaches through side `dir`, if
/// the two really touch: `dir` is a direction this layer runs, and both tiles
/// point at each other. `None` otherwise, including off the die.
///
/// This is the one definition of "two tiles touch" that the extractor and
/// DRC share (the oracle in `oracle.rs` writes its own on purpose). The
/// flood fill follows exactly these links, and DRC reports every side bit
/// that isn't one, so a bit can never be both ignored by the extractor and
/// accepted by the rules.
pub(crate) fn link(g: &Grid, x: usize, y: usize, layer: Layer, dir: u8) -> Option<(usize, usize)> {
    let runs = match layer {
        Layer::M1 => M1_SIDES,
        Layer::M2 => M2_SIDES,
    };
    let (nx, ny) = g.neighbour(x, y, dir)?;
    let mutual = g.at(x, y)?.connects(layer, dir) && g.at(nx, ny)?.connects(layer, opposite(dir));
    (runs & dir != 0 && mutual).then_some((nx, ny))
}
// ANCHOR_END: link

// ANCHOR: touching
/// The nodes that node `n` touches: its layer's two neighbours, when linked,
/// and the other layer of its own tile, when a via joins two layers that
/// both carry metal.
///
/// The caller only passes nodes of a non-empty grid, so the width is at
/// least 1 and the divisions are safe.
pub(crate) fn touching(g: &Grid, n: usize) -> [Option<usize>; 3] {
    let w = g.width();
    let (x, y, layer) = ((n / 2) % w, n / 2 / w, layer_of(n));
    let (ahead, behind) = match layer {
        Layer::M1 => (E, W),
        Layer::M2 => (N, S),
    };
    let along = |dir| link(g, x, y, layer, dir).map(|(nx, ny)| node(w, nx, ny, layer));
    // A node's two layers differ only in the lowest bit of its number, so
    // flipping that bit (`n ^ 1`) crosses the via to the other layer.
    let via = g
        .at(x, y)
        .filter(|t| t.via && t.m1 != 0 && t.m2 != 0)
        .map(|_| n ^ 1);
    [along(ahead), along(behind), via]
}
// ANCHOR_END: touching

// ANCHOR: extract
/// Finds every component of connected metal in a layout and the component
/// each pin landed on.
///
/// It reads only the grid and the pin positions, never a net label. Time and
/// memory are O(w · h): every node is labelled once and pushed on the stack
/// at most once.
pub fn extract(l: &Layout) -> Extraction {
    let g = &l.grid;
    let mut component = vec![None; g.tiles().len() * 2];
    let mut count = 0;
    let mut stack = Vec::new();
    for start in 0..component.len() {
        let metal = g
            .tiles()
            .get(start / 2)
            .is_some_and(|t| t.bits(layer_of(start)) != 0);
        if !metal || component[start].is_some() {
            continue;
        }
        // Every node before `start` is either empty or already in an
        // earlier component, so `start` is the first node of a new one.
        // Numbering components as the scan meets them is numbering them in
        // scan order, whatever order the fill visits nodes in.
        component[start] = Some(count);
        stack.push(start);
        while let Some(n) = stack.pop() {
            for next in touching(g, n).into_iter().flatten() {
                // Labelling a node when it's pushed, not when it's popped,
                // keeps it from being pushed twice by two neighbours.
                if let Some(slot @ None) = component.get_mut(next) {
                    *slot = Some(count);
                    stack.push(next);
                }
            }
        }
        count += 1;
    }
    let w = g.width();
    let pin_component = pins(&l.placement)
        .map(|p| {
            // Checking the tile first keeps a pin off the die from reading
            // some other tile's node through `node`'s row wrap-around.
            g.at(p.x, p.y)?;
            component
                .get(node(w, p.x, p.y, Layer::M1))
                .copied()
                .flatten()
        })
        .collect();
    Extraction {
        component,
        pin_component,
        component_count: count,
    }
}
// ANCHOR_END: extract

#[cfg(test)]
mod tests;
