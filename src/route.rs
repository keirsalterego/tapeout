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
//! so adding a field breaks the build.
//!
//! The router itself (a channel router where every net gets its own private
//! tracks, so it cannot fail) arrives with the routing task; this file starts
//! with the grid it draws on.

use crate::place::Placement;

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

    /// The tile at `(x, y)`, or `None` off the die.
    #[must_use]
    pub fn at(&self, x: usize, y: usize) -> Option<Tile> {
        if x < self.w && y < self.h {
            self.tiles.get(y * self.w + x).copied()
        } else {
            None
        }
    }

    /// Mutable access to the tile at `(x, y)`, or `None` off the die.
    ///
    /// Crate-private, like [`Grid::tiles_mut`]: only the router and the
    /// corruption injector may change a layout.
    #[expect(
        dead_code,
        reason = "the router and the corruption injector use it; they land next"
    )]
    pub(crate) fn at_mut(&mut self, x: usize, y: usize) -> Option<&mut Tile> {
        if x < self.w && y < self.h {
            self.tiles.get_mut(y * self.w + x)
        } else {
            None
        }
    }

    /// All tiles, row-major, for scans that visit every tile in order.
    #[must_use]
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// All tiles, mutably. Crate-private: tests change a finished layout only
    /// through the corruption injector, so every deliberate fault goes through
    /// one audited path.
    #[expect(
        dead_code,
        reason = "the corruption injector uses it; it lands with DRC"
    )]
    pub(crate) fn tiles_mut(&mut self) -> &mut [Tile] {
        &mut self.tiles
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The side bits are four distinct single bits, M1 uses only E and W, M2
    /// only N and S, and `opposite` pairs them up. Every later stage leans on
    /// these four constants, so I pin them.
    #[test]
    fn side_bits_are_distinct_and_paired() {
        assert_eq!(E | W | N | S, 0b1111);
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
}
