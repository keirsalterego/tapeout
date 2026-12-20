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
/// O(pins²) for the per-net scans of the pin table, with at most 36 pins (8
/// cells of 3, 4 inputs, 8 outputs).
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
mod tests {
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
}
