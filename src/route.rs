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
//! next two stages use: the extractor, which re-reads the metal, and DRC
//! (design rule checking), which judges it against the wiring rules.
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
//! larger than a search router would draw. At 15 gates I'd rather pay in area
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

    /// Where `(x, y)` sits in `tiles`, or `None` for a column off the die.
    /// A row off the die still gets an index, and that is safe: the tiles
    /// are one row-major `Vec`, so a column past the edge would wrap onto
    /// the next row, while a row at or past `h` lands past the end, where
    /// the callers' `get` already says `None`. I used to check the row too,
    /// and a mutation run showed that check could never change an answer.
    /// Checked arithmetic keeps a huge `y` from overflowing.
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
/// Assigns every track its column, in the fixed order described here.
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
mod tests;
