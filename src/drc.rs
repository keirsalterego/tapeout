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
//! checks that go with LVS (layout versus schematic: re-reading the drawn
//! wires to check they compute the formula) rather than from DRC. I check
//! them here, against the router's own pin labels, so that LVS keeps exactly
//! one job: comparing what was asked for with the formula.
//!
//! # The labels come from the placement
//!
//! Each pin in the [`Placement`] carries the net the router was told to
//! connect it to, and DRC judges the metal against those labels. The
//! [`Netlist`] it also takes supplies display names (`a`, `n3`, `out`) and
//! nothing else. So DRC answers "did the router draw what it was asked to
//! draw?", and LVS answers "was that what the formula needs?". The split
//! is what lets `--break swap` work: exchange two pin labels before routing,
//! and the router faithfully wires the swapped labels, so DRC passes the
//! layout and only LVS can catch the swap.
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
//! one definition of a link (`extract::link`), and every bit is
//! either in a link or in a violation.
//!
//! # Where it sits, and what it promises
//!
//! The pipeline is `parse → synth → place → route → extract → drc → lvs →
//! atpg → render`. [`drc`] takes the layout, the netlist (for names) and the
//! [`Extraction`], and returns every violation it finds; an empty list means
//! the layout meets every rule. DRC comes before LVS in that order on
//! purpose: LVS on a shorted layout would report the short as "the output
//! differs", which is true and useless, where DRC can say which net touches
//! which, and where.
//!
//! Every violation carries a tile and a fixed text (BUILD.md §4.7), and the
//! list is sorted by row, then column, then rule in [`Rule`] order. So the
//! first violation is the one nearest the top-left corner of the die, and
//! the same layout always gives the same list.

use crate::extract::{Extraction, link, pins};
use crate::place::{CELL_H, CELL_W, Pin, Placement};
use crate::route::{E, Grid, Layer, Layout, N, S, W};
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
    /// What's wrong, in the words of BUILD.md §4.7, with nets by display
    /// name: `one piece of metal touches nets a and b`.
    pub detail: String,
}

/// The DANGLING text, shared by its two causes.
const STUB: &str = "a wire stub connects to nothing";

// ANCHOR: drc
/// Checks a layout against the six wiring rules and returns every
/// violation, sorted by `(y, x, rule)`. An empty list means it passes.
///
/// `e` must be the extraction of `l`; given another one, the list means
/// nothing, but it still never panics, because every index read from `e` is
/// checked. Pin nets come from `l.placement`; `n` only names them. Time is
/// O(w · h + pins²), with at most 36 pins (8 cells of 3, 4 inputs, 8
/// outputs).
#[must_use]
pub fn drc(l: &Layout, n: &Netlist, e: &Extraction) -> Vec<Violation> {
    let table: Vec<(&Pin, Option<usize>)> = pins(&l.placement)
        .enumerate()
        .map(|(i, p)| (p, e.pin_component.get(i).copied().flatten()))
        .collect();
    let mut found = pieces(l, n, e, &table);
    found.extend(opens(&l.placement, n, &table));
    found.extend(obstructions(l));
    found.extend(edges(&l.grid));
    found.sort_by_key(|v| (v.y, v.x, v.rule));
    found
}
// ANCHOR_END: drc

// ANCHOR: rule_short
/// SHORT and the first half of DANGLING, both judged per component: a
/// component whose pins carry two or more nets is a short, reported at its
/// first tile in scan order and naming its two lowest net ids; a component
/// with no pin at all is a stub, reported at the same tile.
fn pieces(
    l: &Layout,
    n: &Netlist,
    e: &Extraction,
    table: &[(&Pin, Option<usize>)],
) -> Vec<Violation> {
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
    for (mut list, node) in nets.into_iter().zip(first) {
        // A component always has a node, and then the grid is at least one
        // tile wide; skipping the impossible case beats dividing by zero.
        let Some(node) = node.filter(|_| w > 0) else {
            continue;
        };
        let (x, y) = ((node / 2) % w, node / 2 / w);
        list.sort();
        list.dedup();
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

// ANCHOR: rule_open
/// OPEN, judged per net: every pin of a net must sit on its source pin's
/// component, and the source itself must have one.
///
/// The source is the pin that drives the net: a cell's output `Y` if one
/// carries the label, else a die pin (a die input; a die output always
/// shares its net with the cell that drives it), else, for a label only
/// inputs carry, its first pin. Reported at the source when it has no metal,
/// else at the first pin, in pin order, that isn't on the source's
/// component: one violation per broken net.
fn opens(p: &Placement, n: &Netlist, table: &[(&Pin, Option<usize>)]) -> Vec<Violation> {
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
            None => Some(source),
            Some(_) => of_net().find(|(_, c)| *c != home).map(|(q, _)| *q),
        };
        if let Some(q) = broken {
            let name = n.net_name(net);
            let detail = format!("net {name} is broken into separate pieces");
            found.push(Violation {
                rule: Rule::Open,
                x: q.x,
                y: q.y,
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
                if bits & !(E | W | N | S) != 0 {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corrupt::fixtures::{blank, hero, nor, pin, wire};
    use crate::corrupt::{Edit, apply, open_edit, short_edits};
    use crate::extract::extract;
    use crate::route::Tile;

    /// DRC on a layout as `(rule, x, y)` triples, which is what most tests
    /// compare.
    fn check(l: &Layout, n: &Netlist) -> Vec<(Rule, usize, usize)> {
        drc(l, n, &extract(l))
            .iter()
            .map(|v| (v.rule, v.x, v.y))
            .collect()
    }

    /// The `detail` texts DRC reports, in order.
    fn details(l: &Layout, n: &Netlist) -> Vec<String> {
        drc(l, n, &extract(l))
            .into_iter()
            .map(|v| v.detail)
            .collect()
    }

    /// The first tile, in scan order, from which a two-tile M1 link would
    /// sit with nothing around it: both tiles and every tile next to them
    /// empty, and outside every cell.
    fn far_from_metal(l: &Layout) -> Option<(usize, usize)> {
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

    /// Panics unless every column's M2 metal is at most one piece, and every
    /// top-margin row's M1 metal too: no two nets share a routing track.
    fn assert_tracks_private(l: &Layout) {
        let e = extract(l);
        let (w, h) = (l.grid.width(), l.grid.height());
        let pieces = |nodes: &mut dyn Iterator<Item = usize>| {
            let mut ids: Vec<usize> = nodes.filter_map(|i| e.component[i]).collect();
            ids.sort_unstable();
            ids.dedup();
            ids.len()
        };
        for x in 0..w {
            let column = pieces(&mut (0..h).map(|y| (y * w + x) * 2 + 1));
            assert!(column <= 1, "M2 column {x} holds {column} pieces");
        }
        for y in 0..l.placement.top {
            let row = pieces(&mut (0..w).map(|x| (y * w + x) * 2));
            assert!(row <= 1, "top row {y} holds {row} pieces");
        }
    }

    /// Both hand-drawn layouts meet every rule: the checker accepts what the
    /// router is specified to draw, including M2 crossing a pin's access tile.
    #[test]
    fn clean_layouts_pass() {
        for (l, n) in [hero(), nor()] {
            assert_eq!(drc(&l, &n, &extract(&l)), []);
        }
    }

    /// Every M2 track and every top-margin row of the hand-drawn layouts is
    /// one piece of metal, so no two nets share a track.
    #[test]
    fn tracks_are_private() {
        for (l, _) in [hero(), nor()] {
            assert_tracks_private(&l);
        }
    }

    /// The `--break open` cut on the hero splits net `a`'s top-row wire. The
    /// source is the die input, so the break shows at the cell pin it no
    /// longer reaches.
    #[test]
    fn cut_wire_is_open() {
        let (mut l, n) = hero();
        let (cut, _) = open_edit(&l).unwrap();
        apply(&mut l, &cut);
        assert_eq!(check(&l, &n), [(Rule::Open, 7, 5)]);
        assert_eq!(details(&l, &n), ["net a is broken into separate pieces"]);
    }

    /// The `--break short` bridge on the hero is exactly one SHORT, at the
    /// merged piece's first tile, with the text §5.6 shows for it.
    #[test]
    fn bridge_is_short() {
        let (mut l, n) = hero();
        let (edits, _) = short_edits(&l).unwrap();
        for e in &edits {
            apply(&mut l, e);
        }
        assert_eq!(check(&l, &n), [(Rule::Short, 2, 0)]);
        assert_eq!(details(&l, &n), ["one piece of metal touches nets a and b"]);
    }

    /// Removing the hero's first via, where net `a` climbs onto its top row,
    /// leaves two pieces that each still reach a pin: an OPEN, not a stub.
    #[test]
    fn remove_via_is_open() {
        let (mut l, n) = hero();
        let first = l.grid.tiles().iter().position(|t| t.via).unwrap();
        let (x, y) = (first % l.grid.width(), first / l.grid.width());
        apply(&mut l, &Edit::Via { x, y, add: false });
        assert_eq!(check(&l, &n), [(Rule::Open, 7, 5)]);
    }

    /// A link drawn on empty tiles far from any wire is a piece of metal with
    /// no pin: DANGLING at its first tile.
    #[test]
    fn stray_metal_is_dangling() {
        let (mut l, n) = hero();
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

    /// A wire across a cell body is OBSTRUCTION on each body tile it covers,
    /// and, reaching no pin, a stub; on the shared tile the rules sort in
    /// enum order.
    #[test]
    fn wire_through_cell() {
        let (mut l, n) = hero();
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

    /// An off-die W bit on the first die input's pin tile is BOUNDS and
    /// nothing else: not DANGLING too, and the pin stays connected.
    #[test]
    fn off_die_bit_is_bounds() {
        let (mut l, n) = hero();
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

    /// A via on the first M1-only tile is VIA and nothing else: it joins
    /// nothing, so the connectivity is unchanged.
    #[test]
    fn via_without_m2_is_via() {
        let (mut l, n) = hero();
        let i = l
            .grid
            .tiles()
            .iter()
            .position(|t| t.m1 != 0 && t.m2 == 0 && !t.via)
            .unwrap();
        let (x, y) = (i % l.grid.width(), i / l.grid.width());
        apply(&mut l, &Edit::Via { x, y, add: true });
        assert_eq!(check(&l, &n), [(Rule::Via, 3, 0)]);
        assert_eq!(details(&l, &n), ["a via is missing metal on one layer"]);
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
    /// skipped: half a link, a pair of wrong-way bits that point at each
    /// other (which must not short `b` to `c`), a bit that names no side, and
    /// a wrong-way bit off the die, which is BOUNDS.
    #[test]
    fn stray_bits_are_reported() {
        let cases = [
            (
                vec![(3, 0, E)],
                vec![(Rule::Dangling, 4, 0), (Rule::Open, 7, 5)],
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
