//! Routing: drawing the wires, on a grid that stores only geometry.
//!
//! # Two layers of metal
//!
//! On a chip, wires are strips of metal laid down in layers stacked above the
//! transistors, separated by insulator. Where two wires on different layers
//! cross, nothing happens: they pass over each other. To connect two layers on
//! purpose you drill a **via**, a small plug of metal through the insulator.
//!
//! tapeout has two layers, and like most real processes, each layer has a
//! preferred direction:
//!
//! - **M1**, the lower layer, runs **horizontally** (east and west). Every pin
//!   is on M1.
//! - **M2**, the upper layer, runs **vertically** (north and south).
//!
//! So a wire that needs to turn a corner changes layer through a via, and two
//! wires can always cross at right angles without touching. The router relies
//! on exactly that.
//!
//! # How a tile records metal
//!
//! The die is a grid of [`Tile`]s. A tile does not say "net 3 runs here". It
//! records only **side bits**: for each layer, which of the tile's sides the
//! metal reaches. A horizontal M1 wire through a tile sets that tile's `E` and
//! `W` bits on M1; a wire that ends in the tile sets only one. Two neighbouring
//! tiles are connected on a layer only when **both** point at each other (the
//! east tile's `W` bit and the west tile's `E` bit), the "mutual" rule the
//! extractor and DRC use.
//!
//! # Why the grid stores no net ids
//!
//! This is the most important design decision in tapeout. If each tile
//! remembered which net it belonged to, the checkers could just read those
//! labels back, and a router bug that drew a wire to the wrong place would
//! come back labelled with the right net: the check would be agreeing with
//! itself. Instead, the grid holds only geometry, so the extractor has to
//! rediscover every connection from the metal alone, exactly as a layout
//! checker reads the shapes of a manufactured mask. The test
//! `grid_has_no_net_ids` pins this: it destructures a [`Tile`] field by field,
//! so adding a field stops the test suite from compiling.
//!
//! # Where routing sits
//!
//! Routing is the fourth stage of the pipeline, after placement and before
//! extraction. It takes the [`Placement`], where every pin carries the net it
//! belongs to, and draws metal so that pins with the same label are joined and
//! pins with different labels are not. It hands a [`Layout`], the placement
//! plus the drawn grid, to extraction, which flood-fills the metal to find out
//! what is really connected. Routing on a commercial chip is a search over
//! millions of wires
//! (<https://en.wikipedia.org/wiki/Routing_(electronic_design_automation)>);
//! mine is a construction, simple enough to prove it never fails.
//!
//! # Every net on private tracks
//!
//! Placement leaves a free band, a **gap**, between each pair of cell
//! columns, and a margin of free rows above the cells. In chip terms the gaps
//! are **channels**, and the columns and rows a wire can run along are
//! **tracks**. Classic channel routers pack many nets onto shared tracks. I
//! give every net its own: vertical M2 tracks in the gaps, and one horizontal
//! M1 row in the top margin (row j for the j-th net in net-id order), none of
//! which any other net uses. A net that leaves column g gets a **source
//! track** in gap g, and a net with pins in column g + 1 gets a **sink
//! track** there, so a net that does both gets two tracks in the same gap.
//! Every wire reaches its pin along the pin's own row, on M1, from the pin's
//! outward side.
//!
//! Follow input `c` through the hero, `(a&b)|~c`, drawn below exactly as the
//! router leaves it (`─` M1, `│` M2, `┼` M1 crossing M2 with no contact, `●`
//! a via, `▒` a cell body; rows down the left, the last digit of each column
//! across the top). From its die pin at (0, 9) it runs east on M1 to
//! its source track at x = 4; through a via and north on M2 to its own top
//! row, row 2; through a via and east along row 2, over the first NAND, to its
//! sink track in gap 1 at x = 15; through a via and south on M2 to row 7; and
//! through a last via east into the root's B pin at (16, 7).
//!
//! ```text
//!     01234567890123456789012
//!   0   ●──●
//!   1   │●─┼●
//!   2   ││●┼┼────────●
//!   3   │││││      ●●│
//!   4   │││││      │││
//!   5 ──●││●┼─▒▒▒▒ │●┼─▒▒▒▒
//!   6    ││ │▒ND2──● │▒ND2───
//!   7 ───●│ ●─▒▒▒▒   ●─▒▒▒▒
//!   8     │
//!   9 ────●
//!  10
//! ```
//!
//! # Why it cannot fail
//!
//! There is no "unroutable" error anywhere in tapeout, because there is no
//! case to report. The argument:
//!
//! 1. Every M2 track and every top-margin row belongs to one net, so a
//!    vertical wire never meets another net's vertical wire, and a top-row
//!    wire never meets another net's top-row wire.
//! 2. The only other M1 is on pin rows, between a pin and its track. On any
//!    row, a gap has at most one pin on its west side and one on its east
//!    side (a column holds one pin per row), and source tracks sit west of
//!    sink tracks, so the west pin's wire stops before the east pin's wire
//!    starts. The last gap is one tile wide and carries only root outputs,
//!    each on its own row.
//! 3. Everything else is a crossing of M1 over M2, and a crossing gets no
//!    via, so the two nets stay apart (`┼` above). Vias go only on a net's
//!    own track, at its own rows, where it owns both layers.
//! 4. No wire enters a cell: tracks run in the gaps, top rows run above the
//!    cells, and a pin-row wire ends at the pin.
//! 5. Placement made every gap exactly one column wider than its number of
//!    tracks, so every track has a column, and the last sink track lands on
//!    the column beside the east pins. That column is those pins' access tiles,
//!    which the pins reserve on M1 only, so the track crosses them (at (6, 5)
//!    in the hero).
//!
//! The property test in this module checks the construction on 500 random
//! netlists, with a shadow owner map that fails if any tile layer ever holds
//! two nets.
//!
//! # What I rejected
//!
//! A maze router (Lee, 1961: a breadth-first search per net,
//! <https://en.wikipedia.org/wiki/Lee_algorithm>) draws shorter wires and
//! smaller dies, but a net routed early can wall off a later one. Then it
//! needs rip-up and reroute, and "unroutable" becomes an error a user can
//! hit. The left-edge channel router (Hashimoto and Stevens, 1971) packs nets
//! onto shared tracks, but constraints between pins on opposite sides of a
//! channel can form cycles that need extra jogs, and its correctness turns on
//! getting all of that right. Private tracks cost area instead: my dies are
//! larger than a search router would draw. At 8 gates I'd rather pay in area
//! than own a failure path.
//!
//! # What the checkers rely on
//!
//! - M1 carries only `E` and `W` bits, M2 only `N` and `S`.
//! - Every pin tile holds M1 reaching only its outward side, with no M2 and no
//!   via, and the tile beside it on that side reaches back into it.
//! - No metal inside a cell except its own pin tiles.
//! - A via only where its net has metal on both layers.
//! - Each tile layer is used by at most one net, and the grid never says which.
//! - The same placement always gives the same grid: tracks and rows are
//!   assigned in a fixed order, with no hashing anywhere.

use crate::place::{Cell, Pin, Placement};
use crate::synth::{NetId, Netlist};

// ANCHOR: side_bits
/// M1 side bit: the metal reaches this tile's east side.
pub const E: u8 = 1;
/// M1 side bit: the metal reaches this tile's west side.
pub const W: u8 = 2;
/// M2 side bit: the metal reaches this tile's north side.
pub const N: u8 = 4;
/// M2 side bit: the metal reaches this tile's south side.
pub const S: u8 = 8;
// ANCHOR_END: side_bits

// The three masks below are literals, not `E | W` and so on: cargo-mutants
// would turn that `|` into `^`, which gives the same mask for disjoint bits,
// and no test could ever tell. `side_bits_are_distinct_and_paired` pins
// each literal to the bits it stands for.

/// The sides M1 runs on, `E | W`.
pub const M1_SIDES: u8 = 0b0011;
/// The sides M2 runs on, `N | S`.
pub const M2_SIDES: u8 = 0b1100;
/// Every side bit, `E | W | N | S`: any other bit in a layer's byte is no
/// side at all.
pub const SIDES: u8 = 0b1111;

/// One of the two metal layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Layer {
    /// The lower, horizontal layer. All pins are on it.
    M1,
    /// The upper, vertical layer.
    M2,
}

// ANCHOR: tile
/// What one grid tile holds: side bits on each layer, and whether a via joins
/// the layers here. Nothing else. In particular, no net id (see the module
/// docs).
///
/// Invariants the router keeps and DRC checks: `m1` uses only [`E`] and
/// [`W`]; `m2` uses only [`N`] and [`S`]; a via sits only where both layers
/// carry metal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tile {
    /// M1 side bits ([`E`] | [`W`]).
    pub m1: u8,
    /// M2 side bits ([`N`] | [`S`]).
    pub m2: u8,
    /// A via joins M1 and M2 in this tile.
    pub via: bool,
}
// ANCHOR_END: tile

impl Tile {
    /// The side bits on one layer.
    #[must_use]
    pub fn bits(self, layer: Layer) -> u8 {
        match layer {
            Layer::M1 => self.m1,
            Layer::M2 => self.m2,
        }
    }

    /// Whether this tile's metal on `layer` reaches the side `dir`
    /// (one of [`E`], [`W`], [`N`], [`S`]).
    #[must_use]
    pub fn connects(self, layer: Layer, dir: u8) -> bool {
        self.bits(layer) & dir != 0
    }

    /// Whether the tile holds any metal at all, on either layer, or a via.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.m1 == 0 && self.m2 == 0 && !self.via
    }
}

/// The opposite side: `E` ↔ `W`, `N` ↔ `S`. Used for the mutual-connection
/// rule (my `E` must meet my east neighbour's `W`). Any other value has no
/// opposite and maps to 0.
#[must_use]
pub fn opposite(dir: u8) -> u8 {
    match dir {
        E => W,
        W => E,
        N => S,
        S => N,
        _ => 0,
    }
}

/// The die as a `w` × `h` grid of tiles, stored row by row.
///
/// Coordinates are `(x, y)` with `x` growing east and `y` growing south, so
/// `(0, 0)` is the north-west corner, the same way the terminal draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    /// Width in tiles.
    w: usize,
    /// Height in tiles.
    h: usize,
    /// `w * h` tiles, row-major: tile `(x, y)` is at `y * w + x`.
    tiles: Vec<Tile>,
}

impl Grid {
    /// An empty grid: every tile without metal.
    #[must_use]
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            tiles: vec![Tile::default(); w * h],
        }
    }

    /// Width in tiles.
    #[must_use]
    pub fn width(&self) -> usize {
        self.w
    }

    /// Height in tiles.
    #[must_use]
    pub fn height(&self) -> usize {
        self.h
    }

    /// Where `(x, y)` sits in `tiles`, or `None` off the die. Only the column
    /// needs checking: the tiles are one row-major `Vec`, so a column past
    /// the edge would wrap onto the next row, while a row at or past `h`
    /// lands past the end, where `get` already says `None`. I used to check
    /// the row too, and a mutation run showed that check could never change
    /// an answer. Checked arithmetic keeps a huge `y` from overflowing.
    fn index(&self, x: usize, y: usize) -> Option<usize> {
        y.checked_mul(self.w)?.checked_add(x).filter(|_| x < self.w)
    }

    /// The tile at `(x, y)`, or `None` off the die.
    #[must_use]
    pub fn at(&self, x: usize, y: usize) -> Option<Tile> {
        self.tiles.get(self.index(x, y)?).copied()
    }

    /// Mutable access to the tile at `(x, y)`, or `None` off the die.
    ///
    /// Crate-private: only the router and the corruption injector may change a
    /// layout.
    pub(crate) fn at_mut(&mut self, x: usize, y: usize) -> Option<&mut Tile> {
        let i = self.index(x, y)?;
        self.tiles.get_mut(i)
    }

    /// All tiles, row-major, for scans that visit every tile in order.
    #[must_use]
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// The neighbouring tile position in direction `dir`, or `None` at the
    /// die's edge (or for a value that isn't a direction).
    #[must_use]
    pub fn neighbour(&self, x: usize, y: usize, dir: u8) -> Option<(usize, usize)> {
        let (nx, ny) = match dir {
            E => (x.checked_add(1)?, y),
            W => (x.checked_sub(1)?, y),
            N => (x, y.checked_sub(1)?),
            S => (x, y.checked_add(1)?),
            _ => return None,
        };
        (nx < self.w && ny < self.h).then_some((nx, ny))
    }
}

/// A finished layout: where the cells sit, and the metal drawn between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The placement the router was given, pin labels included.
    pub placement: Placement,
    /// The routed metal.
    pub grid: Grid,
}

/// One private vertical track: a column of M2 in one gap, owned by one net.
///
/// A **source track** carries a net up from the pin that drives it to the
/// net's top row; a **sink track** carries it down from the top row to the
/// pins it drives in the next column. A net driven from column g and read in
/// column g + 1 gets one of each in the same gap: it climbs on one and comes
/// down on the other, because outside its pin rows the only east–west wire a
/// net has is its top row.
#[derive(Debug)]
struct Track {
    /// The gap the track runs in.
    gap: usize,
    /// Whether this is a sink track. Source tracks come first in a gap.
    sink: bool,
    /// The highest row of the track's pins, which orders the tracks in a gap.
    first_row: usize,
    /// The net that owns the track.
    net: NetId,
    /// The track's column on the die, set once the gap's order is known.
    x: usize,
    /// The pins the track serves, all on the side of the gap it faces: one
    /// source pin west of a source track, one or more sink pins east of a
    /// sink track.
    pins: Vec<Pin>,
}

// ANCHOR: route
/// Draws every wire of a placed netlist, giving each net its own tracks.
///
/// Every pin's net comes from the placement's labels (`Pin.net`). The netlist
/// is read for one fact only: how many of `p.io` are die inputs. That is what
/// lets `--break swap` relabel pins before routing and be caught by LVS alone.
///
/// The steps: sort the pins into the ones that drive a net and the ones a net
/// drives; give every top-routed net (all but the outputs' own nets) a top
/// row, in net-id order; assign tracks in each gap in the fixed order of
/// `assign_tracks`; draw each top-routed net on its tracks and row
/// (`route_net`); then run each root's output straight east to its die pin.
///
/// It cannot fail, so there is no `Result` and no "unroutable" error: the
/// module docs give the argument, and the property test in this module checks
/// it on random netlists.
#[must_use]
pub fn route(n: &Netlist, p: Placement) -> Layout {
    // ANCHOR: pin_contract
    // Pins that drive a net (die inputs, cell outputs) open to the east;
    // pins a net drives (cell inputs, die outputs) open to the west. Every
    // wire reaches a pin along the pin's own row from that side, on M1.
    let (die_in, die_out) = p.io.split_at(n.inputs.len().min(p.io.len()));
    let outputs = p.cells.iter().filter_map(Cell::output);
    let sources: Vec<Pin> = die_in.iter().chain(outputs).copied().collect();
    let sinks: Vec<Pin> = p
        .cells
        .iter()
        .flat_map(Cell::inputs)
        .chain(die_out)
        .copied()
        .collect();
    // ANCHOR_END: pin_contract
    let mut routed: Vec<NetId> = sources.iter().chain(&sinks).map(|q| q.net).collect();
    routed.retain(|m| die_out.iter().all(|o| o.net != *m));
    routed.sort_unstable();
    routed.dedup();
    let tracks = assign_tracks(&p, &sources, &sinks, &routed);
    let mut grid = Grid::new(p.width, p.height);
    // Top-margin row j belongs to the j-th top-routed net in net-id order.
    for (row, net) in routed.iter().enumerate() {
        let own: Vec<&Track> = tracks.iter().filter(|t| t.net == *net).collect();
        route_net(&mut grid, row, &own);
    }
    // A root's output needs no track: its die pin is on the same row, and the
    // last gap holds nothing else.
    for out in die_out {
        for root in sources.iter().filter(|q| q.net == out.net) {
            m1(&mut grid, root.y, root.x, out.x);
        }
    }
    Layout { placement: p, grid }
}
// ANCHOR_END: route

// ANCHOR: assign_tracks
/// Assigns every track its column, in the fixed order described above.
///
/// A pin belongs to the gap that holds its **access tile**, the tile beside
/// it on its outward side. In each gap, offset 0 (the access tiles of the west
/// pins) holds no track. Then come the source tracks, one per net driven from
/// the west column, ordered by the row of the driving pin; then the sink
/// tracks, one per net with pins in the east column, ordered by that net's
/// highest pin there. The last sink track lands on the column beside the east
/// pins, their access tiles. Ties on a row can't happen (a column holds at
/// most one pin per row), and would go to the lower net id.
///
/// The order is what makes routing deterministic. Putting sources west of
/// sinks is what makes the pin rows safe: on any row, the wire from a west pin
/// stops at its source track and the wire to an east pin starts at its sink
/// track further east, so the two never overlap.
fn assign_tracks(p: &Placement, sources: &[Pin], sinks: &[Pin], routed: &[NetId]) -> Vec<Track> {
    let gap = |x: usize| p.gap_x.partition_point(|&gx| gx <= x).saturating_sub(1);
    let west = sources.iter().map(|q| (q, false, gap(q.x + 1)));
    let east = sinks.iter().map(|q| (q, true, gap(q.x.saturating_sub(1))));
    let mut tracks: Vec<Track> = Vec::new();
    for (q, sink, g) in west.chain(east).filter(|(q, ..)| routed.contains(&q.net)) {
        match tracks
            .iter_mut()
            .find(|t| (t.gap, t.sink, t.net) == (g, sink, q.net))
        {
            Some(t) => {
                t.first_row = t.first_row.min(q.y);
                t.pins.push(*q);
            }
            None => tracks.push(Track {
                gap: g,
                sink,
                first_row: q.y,
                net: q.net,
                x: 0,
                pins: vec![*q],
            }),
        }
    }
    tracks.sort_by_key(|t| (t.gap, t.sink, t.first_row, t.net));
    for in_gap in tracks.chunk_by_mut(|a, b| a.gap == b.gap) {
        for (i, t) in in_gap.iter_mut().enumerate() {
            t.x = p.gap_x.get(t.gap).copied().unwrap_or(0) + 1 + i;
        }
    }
    tracks
}
// ANCHOR_END: assign_tracks

// ANCHOR: route_net
/// Draws one top-routed net on its own tracks and its own top row.
///
/// On each track: M2 from the top row down to the track's lowest pin row, a
/// via on the top row, and at each pin row a via and an M1 run along the row
/// into the pin. Then one M1 run along the top row from the westmost track
/// (the source) to the eastmost, which joins them all.
///
/// Every tile layer this draws on is the net's alone: the track columns and
/// the top row belong to it, and a pin-row run covers only the tiles between
/// the pin and its track, which no other net's run reaches (point 2 of the
/// module docs). Where a run crosses another net's track it is M1 over M2
/// with no via, so the two stay apart. Each via sits where this net has metal
/// on both layers: its track, on its top row or on one of its pin rows.
fn route_net(grid: &mut Grid, row: usize, tracks: &[&Track]) {
    for t in tracks {
        let lowest = t.pins.iter().map(|q| q.y).max().unwrap_or(row);
        m2(grid, t.x, row, lowest);
        via(grid, t.x, row);
        for q in &t.pins {
            via(grid, t.x, q.y);
            m1(grid, q.y, q.x, t.x);
        }
    }
    let xs = tracks.iter().map(|t| t.x);
    m1(
        grid,
        row,
        xs.clone().min().unwrap_or(0),
        xs.max().unwrap_or(0),
    );
}
// ANCHOR_END: route_net

/// Draws M1 along row `y` between columns `x0` and `x1`, in either order:
/// every tile but the east end reaches east, every tile but the west end
/// reaches west, so neighbours point at each other and the two ends stop
/// there. Equal ends draw nothing. Tiles off the die are skipped: a
/// placement from [`place`](crate::place::place) never asks for one, and if
/// one did, the missing tile would leave a break that extraction finds.
fn m1(grid: &mut Grid, y: usize, x0: usize, x1: usize) {
    for x in x0.min(x1)..x0.max(x1) {
        if let Some(t) = grid.at_mut(x, y) {
            t.m1 |= E;
        }
        if let Some(t) = grid.at_mut(x + 1, y) {
            t.m1 |= W;
        }
    }
}

/// Draws M2 down column `x` between rows `y0` and `y1`, in either order, the
/// same way [`m1`] draws along a row.
fn m2(grid: &mut Grid, x: usize, y0: usize, y1: usize) {
    for y in y0.min(y1)..y0.max(y1) {
        if let Some(t) = grid.at_mut(x, y) {
            t.m2 |= S;
        }
        if let Some(t) = grid.at_mut(x, y + 1) {
            t.m2 |= N;
        }
    }
}

/// Drills a via at `(x, y)`, joining M1 and M2 there.
fn via(grid: &mut Grid, x: usize, y: usize) {
    if let Some(t) = grid.at_mut(x, y) {
        t.via = true;
    }
}

#[cfg(test)]
mod tests {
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
    /// edge, where the index would run off the end of the tiles.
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

    /// One column past the right edge is off the die, and so is one row
    /// past the bottom. The tiles are one flat row-major `Vec`, so without
    /// the `x < w` check `(w, 0)` would land on the first tile of row 1
    /// instead of returning `None`; the row needs no check of its own, and a
    /// row so large that `y * w` overflows is off the die too.
    #[test]
    fn one_past_the_right_edge_is_off_the_die() {
        let mut g = Grid::new(2, 2);
        assert_eq!((g.at(2, 0), g.at(0, 2)), (None, None));
        assert!(g.at_mut(2, 0).is_none() && g.at_mut(0, 2).is_none());
        assert_eq!(g.at(1, 1), Some(Tile::default()));
        assert_eq!(g.at(0, usize::MAX), None);
    }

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

    /// The router wires pins by their placement labels, never by the netlist
    ///. `--break swap` relies on it: with the A and B labels of the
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
}
