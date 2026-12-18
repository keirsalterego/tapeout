//! Hand-drawn layouts for the checker tests.
//!
//! The checkers must be tested without the router: if both were wrong in the
//! same way, a test that routes a layout and then checks it would pass. So
//! the layouts here are drawn by hand, tile by tile, from the rules in the
//! spec, and every piece of metal goes through [`apply`], the same injector
//! the negative tests use to damage them.

use crate::place::Placement;
use crate::route::{Grid, Layout};

/// An empty `w` × `h` layout with no cells and no pins: the canvas for the
/// small hand-made cases (and, at 0 × 0, the empty layout itself).
pub(crate) fn blank(w: usize, h: usize) -> Layout {
    Layout {
        placement: Placement {
            cells: vec![],
            io: vec![],
            width: w,
            height: h,
            top: 0,
            gap_x: vec![],
        },
        grid: Grid::new(w, h),
    }
}
