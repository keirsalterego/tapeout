//! Rendering: the chip drawn in the terminal, and the report lines under it.
//!
//! This file starts as a stub with its final signature, so the command line
//! can be built against it while the pipeline stages are still landing. The
//! drawing (one glyph per grid tile, the cells, the pin labels and colour)
//! and the report block (the key line, the notes, the factory test and the
//! verdict lines) replace the stub body.

use crate::Report;

/// Draws a report as the text tapeout prints on success.
///
/// `color` switches ANSI colour on; the CLI decides it from the terminal and
/// `NO_COLOR` (spec §5.8), so this function never looks at the environment.
#[must_use]
pub fn render(report: &Report, color: bool) -> String {
    // shortcut: nothing to draw until layout merges into `Report`.
    let _ = (report, color);
    String::new()
}
