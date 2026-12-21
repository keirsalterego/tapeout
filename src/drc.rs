//! DRC: checking the drawn wires against the wiring rules.
//!
//! # What design rule checking is
//!
//! A chip factory hands its customers a rule deck: the geometric conditions
//! every layout must meet for the factory to build it and for it to work
//! afterwards. Wires at least so wide, so far apart, vias fully covered by
//! metal on both layers, nothing past the edge of the die. Design rule
//! checking (DRC) is the program that measures a layout against every rule
//! and lists each place it breaks one. Commercial decks run to thousands of
//! rules, because real shapes are arbitrary polygons.
//!
//! tapeout's shapes are tiles, which settles most of those rules by
//! construction: every wire is exactly one tile wide, and two wires can't
//! overlap without being in the same tile. What the grid can still get wrong
//! comes down to six rules, the [`Rule`] variants:
//!
//! - **SHORT**: one piece of metal touches pins of two different nets. On
//!   silicon, two signals are tied together: two gate outputs fight each
//!   other, and every input on that wire sees whichever one wins.
//! - **OPEN**: one net is in two or more pieces, or a pin has no metal at
//!   all. A gate input that connects to nothing floats: on a CMOS chip it
//!   drifts to whatever voltage it picks up, so the gate's output is
//!   anyone's guess.
//! - **OBSTRUCTION**: metal crosses a cell's body. A standard cell's inside is
//!   already full of its own wiring, the connections between its
//!   transistors; a routed wire drawn over it would touch them. tapeout's
//!   cells are opaque boxes, so the rule keeps every layer out of a body
//!   except at the cell's own pins.
//! - **BOUNDS**: metal runs off the edge of the die. The edge is where the
//!   wafer is sawn into separate chips, and nothing drawn past it is made,
//!   so the wire ends somewhere nobody intended.
//! - **DANGLING**: a stub. Either a whole piece of metal that reaches no pin,
//!   or a side bit whose neighbour doesn't point back (half a link). Metal
//!   that connects to nothing does no harm by itself on a chip, but in a
//!   router's output it is the trace of a wire that was half drawn or half
//!   erased, so I treat it as a defect, never as decoration.
//! - **VIA**: a via without metal on both layers. A via is a plug through the
//!   insulator between the layers; with metal on one side only, it lands on
//!   nothing, and the wire it was meant to join is missing.
//!
//! In a commercial flow, shorts and opens usually come from the connectivity
//! checks that go with LVS (layout versus schematic, [`crate::lvs`]) rather
//! than from DRC. I check them here, against the router's own pin labels, so
//! that LVS keeps exactly one job: comparing what was asked for with the
//! formula.
//!
//! # The labels come from the placement
//!
//! Each pin in the [`Placement`](crate::place::Placement) carries the net the
//! router was told to connect it to, and DRC judges the metal against those
//! labels. The [`Netlist`] it also takes supplies display names (`a`, `n3`,
//! `out`) and nothing else. So DRC answers "did the router draw what it was
//! asked to draw?", and LVS answers "was that what the formula needs?". The
//! split is what lets `--break swap` work: exchange two pin labels before
//! routing, and the router faithfully wires the swapped labels, so DRC passes
//! the layout and only LVS can catch the swap.
//!
//! # Bits that point the wrong way
//!
//! M1 runs east-west and M2 north-south. A side bit that points the other
//! way, `N` on M1 say, is a shape the layer doesn't make in this process, so
//! the extractor never follows it ([`crate::extract`]). That must not make it
//! invisible, so here every set side bit that isn't half of a real link gets
//! reported: BOUNDS if it points off the die, DANGLING otherwise. A wrong-way
//! bit is never part of a real link, so it always lands in one of the two.
//! The same goes for any bit above the four sides, which names no direction
//! at all. That keeps the half-edge rule exact: the extractor and DRC share
//! one definition of a link (`extract::link`), and every bit is either in a
//! link or in a violation.
//!
//! # Where it sits, and what it promises
//!
//! DRC comes after extraction in the pipeline. [`drc`] takes the layout, the
//! netlist (for names) and the [`Extraction`], and returns every violation it
//! finds; an empty list means the layout meets every rule. DRC comes before
//! LVS in that order on purpose: LVS on a shorted layout would report the
//! short as "the output differs", which is true and useless, where DRC can say
//! which net touches which, and where.
//!
//! Every violation carries a tile and a fixed text, and the list is sorted
//! by row, then column, then rule in [`Rule`] order. So the first violation
//! is the one nearest the top-left corner of the die, and the same layout
//! always gives the same list.

use std::collections::VecDeque;

use crate::extract::{Extraction, layer_of, link, node, pins, touching};
use crate::place::{CELL_H, CELL_W, Pin};
use crate::route::{E, Grid, Layer, Layout, N, S, SIDES, W};
use crate::synth::{NetId, Netlist};

/// One wiring rule. The variant order is the tie-break when two violations
/// sit on the same tile, so it is part of the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rule {
    /// One piece of metal touches pins carrying two or more different nets.
    Short,
    /// The pins of one net are in two or more pieces of metal, or a pin has
    /// no metal.
    Open,
    /// Metal (or a via) on a tile inside a cell that isn't one of its pins.
    Obstruction,
    /// A side bit points off the die.
    Bounds,
    /// A piece of metal with no pin, or a side bit that isn't half of a real
    /// link.
    Dangling,
    /// A via without metal on both layers.
    Via,
}

impl Rule {
    /// The rule's name as every report prints it: `SHORT`, `OPEN`,
    /// `OBSTRUCTION`, `BOUNDS`, `DANGLING`, `VIA`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Short => "SHORT",
            Self::Open => "OPEN",
            Self::Obstruction => "OBSTRUCTION",
            Self::Bounds => "BOUNDS",
            Self::Dangling => "DANGLING",
            Self::Via => "VIA",
        }
    }
}

/// One place where the layout breaks a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// The rule broken.
    pub rule: Rule,
    /// Column of the tile it's reported at.
    pub x: usize,
    /// Row of the tile it's reported at.
    pub y: usize,
    /// What's wrong, in fixed words, with nets by display name: `one piece
    /// of metal touches nets a and b`.
    pub detail: String,
}

/// The DANGLING text, shared by its two causes.
const STUB: &str = "a wire stub connects to nothing";

// ANCHOR: drc
/// Checks a layout against the six wiring rules and returns every
/// violation, sorted by `(y, x, rule)`. An empty list means it passes.
///
/// `e` must be the extraction of `l`; given another one, the list means
/// nothing, but no index read from `e` goes unchecked. The only panics are
/// `pieces`' two asserts, which stop an extraction that contradicts itself (a
/// bug in `extract`, whichever layout it came from). Pin nets come from
/// `l.placement`; `n` only names them. Time is O(w · h) for the fills plus
/// O(pins²) for the per-net scans of the pin table, with at most 64 pins (15
/// cells of 3, 4 inputs, 15 outputs).
#[must_use]
pub fn drc(l: &Layout, n: &Netlist, e: &Extraction) -> Vec<Violation> {
    let table: Vec<(&Pin, Option<usize>)> = pins(&l.placement)
        .enumerate()
        .map(|(i, p)| (p, e.pin_component.get(i).copied().flatten()))
        .collect();
    let mut found = pieces(l, n, e, &table);
    found.extend(opens(l, n, e, &table));
    found.extend(obstructions(l));
    found.extend(edges(&l.grid));
    found.sort_by_key(|v| (v.y, v.x, v.rule));
    // A `blind-drc` build reports nothing ([`crate::BLIND`]).
    found.retain(|_| !cfg!(feature = "blind-drc"));
    found
}
// ANCHOR_END: drc

// ANCHOR: rule_short
/// SHORT and the first half of DANGLING, both judged per component: a
/// component whose pins carry two or more nets is a short, reported where
/// two of its nets meet (see [`meeting`]) and naming its two lowest net ids;
/// a component with no pin at all is a stub, reported at its first tile in
/// scan order.
fn pieces(
    l: &Layout,
    n: &Netlist,
    e: &Extraction,
    table: &[(&Pin, Option<usize>)],
) -> Vec<Violation> {
    // The extractor numbers components 0..component_count and gives each at
    // least one node. Every `get` below quietly skips an id outside that, so
    // an extractor that broke the promise would make a component vanish from
    // SHORT and DANGLING instead of failing. These asserts make that bug loud
    // in the shipped binary too, where a panic becomes the exit-2 bug block:
    // one pass over a few thousand nodes costs nothing next to extraction.
    // `None`, a pin on no metal, sorts below every `Some`, so it passes.
    assert!(e.component.iter().flatten().all(|&c| c < e.component_count));
    assert!(table.iter().all(|&(_, c)| c < Some(e.component_count)));
    let mut nets: Vec<Vec<NetId>> = vec![Vec::new(); e.component_count];
    for (p, c) in table {
        if let Some(list) = c.and_then(|c| nets.get_mut(c)) {
            list.push(p.net);
        }
    }
    // Components are numbered in scan order, so the first node that carries
    // a component's id is its first tile in scan order.
    let mut first = vec![None; e.component_count];
    for (node, c) in e.component.iter().enumerate() {
        if let Some(slot @ None) = c.and_then(|c| first.get_mut(c)) {
            *slot = Some(node);
        }
    }
    let w = l.grid.width();
    let mut found = Vec::new();
    for (c, (mut list, node)) in nets.into_iter().zip(first).enumerate() {
        // A component always has a node; skipping the impossible case
        // beats an unwrap.
        let Some(node) = node else {
            continue;
        };
        list.sort();
        list.dedup();
        // A short is reported where its nets' fronts meet (`meeting`), not at
        // the component's first tile: the first tile can be anywhere on a long
        // wire, and a report that says "x=2 y=0" while the damage is at the far
        // end of the die sends the reader to the wrong place. The fallback
        // can't happen (a component with two nets has two pins, so the fill
        // meets), but it still names a tile of the right component.
        let at = match list.as_slice() {
            [_, _, ..] => meeting(&l.grid, table, c).unwrap_or(node),
            _ => node,
        };
        // A node means the grid is at least one tile wide, so neither
        // division can fail; checking them beats a panic if one ever did.
        let (Some(x), Some(y)) = ((at / 2).checked_rem(w), (at / 2).checked_div(w)) else {
            continue;
        };
        let (rule, detail) = match list.as_slice() {
            [] => (Rule::Dangling, STUB.to_string()),
            [a, b, ..] => {
                let (a, b) = (n.net_name(*a), n.net_name(*b));
                (
                    Rule::Short,
                    format!("one piece of metal touches nets {a} and {b}"),
                )
            }
            [_] => continue,
        };
        found.push(Violation { rule, x, y, detail });
    }
    found
}
// ANCHOR_END: rule_short

// ANCHOR: meeting
/// Where the nets of shorted component `c` meet: the node, of the two on
/// either side of the first link where two different nets' metal touches,
/// that comes first in scan order (the north or west one).
///
/// It's a flood fill from every pin on the component at once, each front
/// carrying its pin's net, one step per round (a queue, so breadth first).
/// Where a front steps onto a node another net's front already holds, the
/// two nets have met, and that's the place I report. For a bridge between
/// two wires the fronts meet in the middle of the bridge, which is where
/// `--break short` puts its `X`. For a short that isn't balanced between
/// the nets' pins, such as one stray via where two wires cross, the fronts
/// meet where the distances from the nearest pins even out, which can be
/// several tiles from the via; the rule and the two nets are still exact,
/// and the tile is still on the shorted metal. A real DRC tool's "short
/// locator" does the same job; without it, a short on a long wire is
/// reported at whatever tile of the wire happens to come first.
///
/// `None` only if no two nets' fronts ever touch, which a component with
/// two nets' pins on it can't do. Time and memory are O(w · h).
fn meeting(g: &Grid, table: &[(&Pin, Option<usize>)], c: usize) -> Option<usize> {
    let w = g.width();
    let mut net_at: Vec<Option<NetId>> = vec![None; g.tiles().len() * 2];
    let mut queue = VecDeque::new();
    // A pin on this component is on the die (extraction checked), so its
    // node number names its own tile.
    for (p, _) in table.iter().filter(|(_, comp)| *comp == Some(c)) {
        let start = node(w, p.x, p.y, Layer::M1);
        if let Some(slot @ None) = net_at.get_mut(start) {
            *slot = Some(p.net);
            queue.push_back(start);
        }
    }
    while let Some(n) = queue.pop_front() {
        let here = net_at.get(n).copied().flatten();
        for next in touching(g, n).into_iter().flatten() {
            match net_at.get_mut(next) {
                Some(slot @ None) => {
                    *slot = here;
                    queue.push_back(next);
                }
                Some(Some(other)) if here != Some(*other) => return Some(n.min(next)),
                _ => {}
            }
        }
    }
    None
}
// ANCHOR_END: meeting

// ANCHOR: gap
/// Where piece `piece` of a broken net comes closest to the source's piece
/// `home`: the first node of `piece`, in scan order, whose other layer on
/// the same tile, or whose neighbour along its layer's direction, is on
/// `home` without being linked to it. For a neighbour, the tile returned is
/// the north or west one of the pair, which for a cut wire is the tile
/// `--break open` marks.
///
/// That's where a via was left out, or a wire cut. `None` when the pieces
/// are nowhere next to each other (a whole stretch of wire is missing), and
/// then the caller reports at the broken pin instead. Time O(w · h).
fn gap(g: &Grid, e: &Extraction, home: usize, piece: usize) -> Option<(usize, usize)> {
    let w = g.width();
    let on = |n: usize, c: usize| e.component.get(n) == Some(&Some(c));
    for n in (0..e.component.len()).filter(|&n| on(n, piece)) {
        let (x, y, layer) = ((n / 2) % w, n / 2 / w, layer_of(n));
        // Two layers of one tile in different pieces: a missing via. I look
        // for this before the sideways neighbours because the router can
        // draw two vias of one net side by side (`●●` where a track turns),
        // and with the east one pulled out, its M1 also sits next to the
        // west one's M1, unlinked. Checking sideways first reported that
        // OPEN a tile west of the hole. On a clean layout a tile with both
        // layers of one net always has its via, so a cut wire never reaches
        // this branch and its mark doesn't move.
        if on(n ^ 1, home) {
            return Some((x, y));
        }
        let dirs = match layer {
            Layer::M1 => [E, W],
            Layer::M2 => [N, S],
        };
        for dir in dirs {
            let across = g.neighbour(x, y, dir);
            if let Some((nx, ny)) = across.filter(|&(nx, ny)| on(node(w, nx, ny, layer), home)) {
                // The earlier of the two tiles in scan order, row first.
                return Some(std::cmp::min_by_key((x, y), (nx, ny), |&(x, y)| (y, x)));
            }
        }
    }
    None
}
// ANCHOR_END: gap

// ANCHOR: rule_open
/// OPEN, judged per net: every pin of a net must sit on its source pin's
/// component, and the source itself must have one.
///
/// The source is the pin that drives the net: a cell's output `Y` if one
/// carries the label, else a die pin (a die input; a die output always
/// shares its net with the cell that drives it), else, for a label only
/// inputs carry, its first pin. Reported at the source when it has no metal;
/// else, for the first pin in pin order that isn't on the source's
/// component, at the gap between its piece and the source's ([`gap`]), or
/// at the pin itself when it has no metal or the pieces aren't adjacent.
/// One violation per broken net.
fn opens(
    l: &Layout,
    n: &Netlist,
    e: &Extraction,
    table: &[(&Pin, Option<usize>)],
) -> Vec<Violation> {
    let p = &l.placement;
    let drives = |q: &Pin| p.io.contains(q) || p.cells.iter().any(|c| c.output() == Some(q));
    let mut nets: Vec<NetId> = table.iter().map(|(q, _)| q.net).collect();
    nets.sort();
    nets.dedup();
    let mut found = Vec::new();
    for net in nets {
        let of_net = || table.iter().filter(move |(q, _)| q.net == net);
        // `min_by_key` keeps the first of equal keys, so among drivers the
        // earliest in pin order wins, and cells come before die pins.
        let Some(&(source, home)) = of_net().min_by_key(|(q, _)| !drives(q)) else {
            continue;
        };
        let broken = match home {
            None => Some((source.x, source.y)),
            Some(h) => of_net()
                .find(|(_, c)| *c != home)
                .map(|&(q, c)| c.and_then(|c| gap(&l.grid, e, h, c)).unwrap_or((q.x, q.y))),
        };
        if let Some((x, y)) = broken {
            let name = n.net_name(net);
            let detail = format!("net {name} is broken into separate pieces");
            found.push(Violation {
                rule: Rule::Open,
                x,
                y,
                detail,
            });
        }
    }
    found
}
// ANCHOR_END: rule_open

// ANCHOR: rule_obstruction
/// OBSTRUCTION: any metal, on either layer, or a via, on a tile of a cell's
/// 5 × 3 rectangle that isn't one of that cell's pins. One violation per
/// tile, naming the cell by index and kind.
fn obstructions(l: &Layout) -> Vec<Violation> {
    let mut found = Vec::new();
    for (i, c) in l.placement.cells.iter().enumerate() {
        // Saturating, so a cell placed at the far end of `usize` gives a
        // shorter range instead of an overflow.
        for y in c.y..c.y.saturating_add(CELL_H) {
            for x in c.x..c.x.saturating_add(CELL_W) {
                let pin = c.pins.iter().any(|p| (p.x, p.y) == (x, y));
                if !pin && l.grid.at(x, y).is_some_and(|t| !t.is_empty()) {
                    let detail = format!(
                        "metal runs through the body of cell {i} ({})",
                        c.kind.label()
                    );
                    found.push(Violation {
                        rule: Rule::Obstruction,
                        x,
                        y,
                        detail,
                    });
                }
            }
        }
    }
    found
}
// ANCHOR_END: rule_obstruction

// ANCHOR: rule_edges
/// BOUNDS, the second half of DANGLING, and VIA: the rules one tile can
/// break on its own.
///
/// Every set side bit must be half of a real link. One that points off the
/// die is BOUNDS and nothing else; one whose neighbour doesn't point back,
/// or that points the wrong way for its layer, is DANGLING; so is a bit that
/// names no side. A via needs metal on both layers.
fn edges(g: &Grid) -> Vec<Violation> {
    let mut found = Vec::new();
    for y in 0..g.height() {
        for x in 0..g.width() {
            let Some(t) = g.at(x, y) else {
                continue;
            };
            let mut flag = |rule, detail: &str| {
                found.push(Violation {
                    rule,
                    x,
                    y,
                    detail: detail.to_string(),
                });
            };
            for layer in [Layer::M1, Layer::M2] {
                let bits = t.bits(layer);
                for dir in [E, W, N, S] {
                    if bits & dir == 0 {
                        continue;
                    }
                    if g.neighbour(x, y, dir).is_none() {
                        flag(Rule::Bounds, "a wire runs off the edge of the die");
                    } else if link(g, x, y, layer, dir).is_none() {
                        flag(Rule::Dangling, STUB);
                    }
                }
                if bits & !SIDES != 0 {
                    flag(Rule::Dangling, STUB);
                }
            }
            if t.via && (t.m1 == 0 || t.m2 == 0) {
                flag(Rule::Via, "a via is missing metal on one layer");
            }
        }
    }
    found
}
// ANCHOR_END: rule_edges

// The negative tests: every rule broken on purpose, over the hand-drawn and
// the routed hero.
#[cfg(test)]
mod negative;

#[cfg(test)]
mod tests;
