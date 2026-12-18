//! Rendering: the chip drawn in the terminal, and the report lines under it.
//!
//! # What we're drawing
//!
//! A chip's layout is a stack of drawings, one per layer, that the factory
//! turns into masks: where the metal of each wiring layer goes, where the
//! vias between layers go, where each cell sits. Chip designers look at it
//! in a layout viewer ([KLayout] and [Magic] are the free ones), which
//! paints each layer in its own colour so that a wire on the lower layer
//! can be told from one on the upper layer where the two cross. This module
//! is tapeout's layout viewer: it paints the routed die in the terminal, one
//! character per grid tile, and writes the report lines under it.
//!
//! It is the last stage of the pipeline, `parse → synth → place → route →
//! extract → drc → lvs → atpg → render`. It takes the netlist (for names),
//! the layout (the geometry) and the notes, and hands back one `String` that
//! the CLI writes to stdout unchanged. Nothing here decides whether the
//! chip passes: by the time anything is drawn, the checks have already run,
//! and the verdict lines only report what they found.
//!
//! # How a tile becomes a glyph
//!
//! The router's grid stores three things per tile: side bits on M1 (the
//! lower metal layer, which runs east-west), side bits on M2 (the upper
//! layer, which runs north-south) and a via flag. The drawing asks only
//! whether each of the three is there:
//!
//! | M1  | M2  | via | glyph | colour |
//! |-----|-----|-----|-------|--------|
//! | no  | no  | no  | space | none   |
//! | yes | no  | no  | `─`   | cyan   |
//! | no  | yes | no  | `│`   | yellow |
//! | yes | yes | no  | `┼`   | yellow |
//! | any | any | yes | `●`   | bold   |
//!
//! Because each layer runs one way only, a wire never bends on a layer:
//! every turn is a via, where the wire changes layer. So the picture needs
//! no corner glyphs for wires, and `┼` always means "two wires cross here
//! without touching", never a junction. Where they *do* join, there is a
//! `●`.
//!
//! A cell is drawn as a shaded block with its standard-cell name across the
//! middle row (`ND2` is a 2-input NAND, `NR2` a NOR, `XR2` an XOR, `INV` an
//! inverter). Its pin tiles keep their metal glyph, so every wire is seen
//! entering its cell. A double-line outline marks the die's edge, the input
//! names stand to its left and the output names to its right. Here is the
//! hero, `(a&b)|~c`: two NAND cells, and every net except the output
//! climbing to a row of its own above the cells, crossing the others there,
//! and dropping to the pins it feeds (the test `hero_picture` pins this
//! exact drawing):
//!
//! ```text
//!   ╔═══════════════════════╗
//!   ║  ●──●                 ║
//!   ║  │●─┼●                ║
//!   ║  ││●┼┼────────●       ║
//!   ║  │││││      ●●│       ║
//!   ║  │││││      │││       ║
//! a ║──●││●┼─▒▒▒▒ │●┼─▒▒▒▒  ║
//!   ║   ││ │▒ND2──● │▒ND2───║ out
//! b ║───●│ ●─▒▒▒▒   ●─▒▒▒▒  ║
//!   ║    │                  ║
//! c ║────●                  ║
//!   ║                       ║
//!   ╚═══════════════════════╝
//! ```
//!
//! # The picture is the checked geometry
//!
//! The rule that shapes this whole module: every character over the die is
//! computed from its own tile and nothing else. The grid stores no net ids
//! (the router's docs explain why), so the drawing couldn't colour wires by
//! net even if I wanted it to, and I don't. One colour per net is the
//! obvious alternative, and it's easier to follow by eye, but it would have
//! to come from the router's *intentions*, not from the metal: a short the
//! router drew by mistake would show up as two neatly coloured wires, when
//! on the die it is one piece of metal. Colour by layer shows what is
//! physically there, which is exactly what DRC and LVS read.
//!
//! Two rules follow from it. Labels sit outside the die, because a name
//! written over tiles would cover their metal. And cell art goes only on
//! cell-body tiles that hold no metal: if a broken layout runs metal through
//! a body, the metal shows instead of the art. The test `render_matches_grid`
//! holds the drawing to this. It reads every character back into M1, M2 and
//! via with a table of its own and compares the result with the grid, tile
//! by tile, on every fixture and on 300 random netlists. That is what lets
//! the README call the picture the checked geometry and not an illustration
//! of it.
//!
//! # Colour, and why every span closes on its line
//!
//! Terminals take colour as [ANSI escape codes]: `ESC[36m` switches the
//! text to cyan, and it stays cyan until `ESC[0m` resets it. That state
//! lives in the terminal, not in the text. If a colour were opened on one
//! line and closed on a later one, a Ctrl-C in between, or `| head` cutting
//! the output short, would hand the user back a cyan prompt. So every span
//! here is opened and closed within one line, and a whole run of
//! same-coloured tiles shares one span, which keeps the bytes down. Colour
//! is off unless the CLI asks for it, which it does only when stdout is a
//! terminal and nothing asks for plain text (`--no-color`, `NO_COLOR`,
//! `TERM=dumb`; spec §5.8), so anything piped to a file is plain text.
//!
//! # The report under the die
//!
//! Top to bottom (spec §4.10): the die; the key line; the notes; the tests
//! line; the redundant line, only if there is one; the verdict lines, always
//! last. Each line's wording is fixed by the spec, and each lives in one
//! function here with a test that compares it character for character.
//! [`render`] puts them together.
//!
//! The hero fits a classic 80 × 24 terminal, and every design the README
//! shows fits 80 × 40. A deep random design can be wider than 80 columns
//! (a die reaches 78 tiles, plus the labels); I don't shrink or fold the
//! drawing to hide that, it's one of the README's known limits.
//!
//! # What the rest of the crate can rely on
//!
//! - A function that returns a block of lines ends every line in `\n`; a
//!   function that returns one line (or one wrapped line) has no final
//!   newline.
//! - Row `y` of the die is line `y` of [`die`]'s output, and tile `x` is
//!   the character at `left + x`, where `left` is the longest input name
//!   plus one.
//! - No line ends in a space, and nothing above the key line contains a
//!   `:`.
//! - Every non-ASCII character is one of `─│┌┐└┘├┤┬┴┼●■░▒▓█`.
//! - With colour on, every line closes every span it opens.
//! - The same inputs give the same string, byte for byte, on every OS.
//!
//! [KLayout]: https://www.klayout.de/
//! [Magic]: http://opencircuitdesign.com/magic/
//! [ANSI escape codes]: https://en.wikipedia.org/wiki/ANSI_escape_code

use crate::Report;
use crate::atpg::coverage;
use crate::drc::Violation;
use crate::parse::{Design, Expr, eval};
use crate::place::Cell;
use crate::plant::Planted;
use crate::route::{Layout, Tile};
use crate::synth::{GateKind, Netlist};

// ANCHOR: render
/// Draws a report as the text tapeout prints on success, in spec §4.10's
/// order: the die, the key line, the notes, the tests line, the redundant
/// line (only if some stuck wire can never change an output), and the three
/// verdict lines, always last. Every line ends in `\n`, so the CLI prints
/// the string as is.
///
/// A [`Report`] only exists once DRC and LVS have passed (`run` returns an
/// error otherwise), so the pass lines are earned by the type, not assumed.
/// The factory-test lines read the *extracted* netlist: the test set is for
/// the chip as drawn.
///
/// `color` switches ANSI colour on; the CLI decides it from the terminal and
/// `NO_COLOR` (spec §5.8), so this function never looks at the environment.
#[must_use]
pub fn render(report: &Report, color: bool) -> String {
    let (n, a) = (&report.extracted, &report.atpg);
    let redundant: Vec<String> = (a.redundant.iter())
        .filter_map(|&i| a.faults.get(i))
        .map(|f| f.name(n))
        .collect();
    let (detected, _) = coverage(a);
    let mut lines = vec![key(color)];
    lines.extend(report.notes.iter().cloned());
    lines.push(tests_line(n, &a.tests));
    lines.extend(redundant_line(&redundant, a.faults.len()));
    lines.push(verdict("DRC", DRC_PASS));
    lines.push(verdict("LVS", &lvs_pass(n)));
    lines.push(verdict("ATPG", &atpg_pass(a.tests.len(), detected)));
    let mut out = die(&report.netlist, &report.layout, None, color);
    for line in lines {
        out.push_str(&line);
        out.push('\n');
    }
    out
}
// ANCHOR_END: render

// ANCHOR: render_break
/// Draws the result of `--break` (spec §5.6): the damaged chip with an `X`
/// on the tile where the fault was planted, then the `planted:` line, the
/// three check lines and the `caught:` line (for `stuck`, the test rows come
/// first). Every line ends in `\n`.
#[must_use]
pub fn render_break(p: &Planted, color: bool) -> String {
    let mut out = die(&p.netlist, &p.layout, Some(p.mark), color);
    for line in &p.lines {
        out.push_str(line);
        out.push('\n');
    }
    out
}
// ANCHOR_END: render_break

/// The colour of the lower metal layer, M1: cyan.
const M1: &str = "\x1b[36m";
/// The colour of the upper metal layer, M2: yellow. Crossings use it too.
const M2: &str = "\x1b[33m";
/// Vias are bold, in the terminal's own foreground colour.
const VIA: &str = "\x1b[1m";
/// Cells are dim, so the wires stand in front of them.
const CELL: &str = "\x1b[2m";
/// The `--break` marker: an `X` on a red background.
const MARK: &str = "\x1b[41m";
/// Ends every span: back to the terminal's defaults.
const RESET: &str = "\x1b[0m";

/// The fill of a cell body, everywhere the label isn't.
const BODY: char = '▒';

// ANCHOR: glyph
/// The glyph and colour of one tile, from its metal alone.
///
/// The mapping is spec §4.10's: a via is `●`, both layers without a via
/// cross as `┼`, M1 alone is `─`, M2 alone is `│`, and nothing is a space.
/// It looks only at *whether* each layer holds metal, never at which sides
/// it reaches, so a wire's end tile draws the same as its middle. I
/// considered end caps and corners, but every bend in this router is a via
/// (each layer runs one way), so there is no corner to draw, and an end
/// cap would need a glyph outside the allowed set. One glyph per occupancy
/// is also what lets a test read the picture back into the grid.
///
/// A crossing is yellow, the colour of M2, because M2 is the upper layer:
/// seen from above, as the drawing is, the upper wire covers the lower one
/// where they cross. The vertical line stays one colour, and the cyan line
/// visibly passes under it.
fn glyph(t: Tile) -> (char, &'static str) {
    match (t.via, t.m1 != 0, t.m2 != 0) {
        (true, _, _) => ('●', VIA),
        (false, true, true) => ('┼', M2),
        (false, true, false) => ('─', M1),
        (false, false, true) => ('│', M2),
        (false, false, false) => (' ', ""),
    }
}
// ANCHOR_END: glyph

// ANCHOR: tile
/// What the drawing shows at tile `(x, y)`: the `X` marker if it's there,
/// cell art on an empty cell-body tile, and otherwise the tile's metal.
///
/// Cell art goes only where a cell's body holds no metal. A pin tile is
/// never art, so its `─` shows the wire entering the cell; and if a broken
/// layout puts metal inside a body (DRC's OBSTRUCTION), the metal glyph
/// replaces the art, so the picture never hides what a checker reports.
fn tile(l: &Layout, x: usize, y: usize, mark: Option<(usize, usize)>) -> (char, &'static str) {
    if mark == Some((x, y)) {
        return ('X', MARK);
    }
    let t = l.grid.at(x, y).unwrap_or_default();
    let pin = |c: &&Cell| c.pins.iter().any(|p| (p.x, p.y) == (x, y));
    let body = l
        .placement
        .cells
        .iter()
        .find(|c| c.contains(x, y) && !pin(c));
    match body {
        Some(c) if t.is_empty() => (art(c, x - c.x, y - c.y), CELL),
        _ => glyph(t),
    }
}
// ANCHOR_END: tile

// ANCHOR: art
/// The cell art at offset `(dx, dy)` inside cell `c`: the cell's 3-letter
/// name across the middle row, and [`BODY`] around it.
///
/// A two-input cell and an inverter, 5 × 3 tiles each, with their pin
/// tiles showing the `─` of the wire that enters them:
///
/// ```text
/// ─▒▒▒▒   ▒▒▒▒▒
/// ▒ND2─   ─INV─
/// ─▒▒▒▒   ▒▒▒▒▒
/// ```
///
/// I fill the body with a shade, not a frame: a box needs `─` along its top,
/// and `─` already means "M1 is here", so a framed cell would look as if a
/// wire ran over it. A shade is never metal, it reads as a solid block
/// beside thin wires, and the label sits in it like a part number on a
/// package. `▒` rather than `░` because colour mode dims the cells, and a
/// dimmed light shade all but disappears.
fn art(c: &Cell, dx: usize, dy: usize) -> char {
    let label = c.kind.label().as_bytes();
    match (dy, dx.checked_sub(1).and_then(|i| label.get(i))) {
        (1, Some(&b)) => char::from(b),
        _ => BODY,
    }
}
// ANCHOR_END: art

// ANCHOR: die
/// Draws the die: one line per grid row, one glyph per tile, inside a
/// double-line outline, with the input names on the left and the output
/// names on the right. Every line ends in `\n`.
///
/// The outline is the die's edge. Without it the drawing read to a
/// reviewer as a wiring diagram rather than a chip; with it the input and
/// output pins sit on the edge the way pads do on a real die. It's drawn in
/// double lines (`╔═╗║╚╝`) because single lines already mean metal here, and
/// it's dimmed in colour mode so it frames the wires without competing with
/// them. It is not part of the grid: no tile lies under it.
///
/// `mark` puts `--break`'s `X` on one tile. `color` wraps each run of
/// same-coloured tiles in an ANSI span that is closed on the same line.
///
/// The labels sit outside the die, never on it: the left column is as wide
/// as the longest input name plus one space, names right-aligned so each
/// ends one space from its pin; each output name follows its pin after one
/// space. Drawing a name over tiles would cover metal and break the rule
/// that every tile of the die shows exactly its own geometry. Each label is
/// the display name of the net its pin is labelled with in the placement,
/// so it names what the router was asked to connect there.
///
/// Every row ends at the outline or at an output name, so no line carries
/// trailing spaces into a README or a snapshot file.
///
/// Each tile looks through the cells once, so the time is O(w · h · cells):
/// a die is at most 78 tiles wide and a few dozen tall, with at most 8
/// cells, so a drawing takes well under a millisecond.
#[must_use]
pub fn die(n: &Netlist, l: &Layout, mark: Option<(usize, usize)>, color: bool) -> String {
    let (w, h) = (l.grid.width(), l.grid.height());
    let mut left = vec![String::new(); h];
    let mut right = vec![String::new(); h];
    for p in &l.placement.io {
        let side = if p.x == 0 { &mut left } else { &mut right };
        if let Some(label) = side.get_mut(p.y) {
            *label = n.net_name(p.net);
        }
    }
    let left_w = left.iter().map(|s| s.chars().count()).max().unwrap_or(0);
    let pad = " ".repeat(left_w + 1);
    let edge = |out: &mut String, text: &str| span(out, text.chars(), CELL, color);
    let mut out = pad.clone();
    edge(&mut out, &format!("╔{}╗", "═".repeat(w)));
    out.push('\n');
    for (y, (name_in, name_out)) in left.iter().zip(&right).enumerate() {
        let mut line = format!("{name_in:>left_w$} ");
        edge(&mut line, "║");
        let tiles: Vec<_> = (0..w).map(|x| tile(l, x, y, mark)).collect();
        // One span per run of equal colour, not per tile: a 40-tile wire is
        // one escape pair instead of forty.
        for run in tiles.chunk_by(|a, b| a.1 == b.1) {
            let style = run.first().map_or("", |t| t.1);
            span(&mut line, run.iter().map(|t| t.0), style, color);
        }
        edge(&mut line, "║");
        if !name_out.is_empty() {
            line.push(' ');
            line.push_str(name_out);
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str(&pad);
    edge(&mut out, &format!("╚{}╝", "═".repeat(w)));
    out.push('\n');
    out
}
// ANCHOR_END: die

// ANCHOR: span
/// Appends `text` to `out`, wrapped in `style` and a reset when colour is
/// on and the style isn't empty.
///
/// Every span closes itself before the function returns, so no colour can
/// leak past the text it was meant for: not into the next tile, not past
/// the end of the line, and not into the user's prompt if they press Ctrl-C
/// halfway through the output.
fn span(out: &mut String, text: impl Iterator<Item = char>, style: &str, color: bool) {
    let on = color && !style.is_empty();
    if on {
        out.push_str(style);
    }
    out.extend(text);
    if on {
        out.push_str(RESET);
    }
}
// ANCHOR_END: span

// ANCHOR: key
/// The key line under the die (spec §4.10), 75 columns: what each glyph and
/// each cell name means. In colour, the three glyphs take the colours they
/// have in the drawing, so the key also explains the colours.
#[must_use]
pub fn key(color: bool) -> String {
    let mut k = String::from("key  ");
    for (c, style, words) in [
        ('─', M1, " lower wire  "),
        ('│', M2, " upper wire  "),
        ('●', VIA, " via  "),
    ] {
        span(&mut k, [c].into_iter(), style, color);
        k.push_str(words);
    }
    k.push_str("ND2 NAND  NR2 NOR  XR2 XOR  INV NOT");
    k
}
// ANCHOR_END: key

// ANCHOR: notes
/// The notes under the die: every input that can't change an output, and
/// every output that never changes at all, worked out from the formula's
/// truth table (BUILD.md §4.1).
///
/// A user who types `a & 0 | b & c` gets a chip with two input pins, not
/// three, and deserves to know why. Synthesis folded `a` away, so the
/// netlist no longer mentions it, which is why I compute the notes from the
/// *formula*, over every name the user typed (`Design::inputs`), before any
/// folding. The same test catches inputs that cancel by logic rather than by
/// a constant: in `a & (b|~b)`, `b` survives synthesis as a real pin, yet no
/// value of it ever changes the answer.
///
/// The test for "input i doesn't matter to output k" is the textbook one:
/// flip bit i of every row and see whether the output ever changes, that is
/// `f(row) == f(row ^ bit)` on every row. An output is constant when every
/// row gives the same value as row 0. With at most 4 inputs that is at most
/// 16 rows per check, so I evaluate the tree directly each time instead of
/// building and caching a truth table first.
///
/// With two or more outputs, an input gets a note only when it changes
/// *none* of them. My first version wrote one line per (input, output)
/// pair, as the spec said, and a reviewer counted 24 notes for eight
/// inverters: it's normal for one output of several to ignore some inputs,
/// so those lines were noise around the one fact worth telling, an input
/// nothing uses.
///
/// The order is fixed, so the output is the same on every run: the inputs in
/// sorted order, then one line per constant output, in formula order. An
/// input of a constant output can get both kinds of line, because both
/// statements are true.
///
/// Notes never change the exit code: a design with notes still passes.
///
/// # Examples
///
/// ```
/// use tapeout::parse::parse;
/// use tapeout::render::notes;
///
/// let d = parse("a & 0 | b & c")?;
/// assert_eq!(notes(&d), ["note: input a does not affect the output"]);
/// # Ok::<(), tapeout::error::Error>(())
/// ```
#[must_use]
pub fn notes(d: &Design) -> Vec<String> {
    let vars = d.inputs();
    // `parse` allows at most 4 inputs, so this is at most 16 rows.
    let Some(rows) = row_count(vars.len()) else {
        return Vec::new();
    };
    let named = d.outputs.len() > 1;
    let mut out = Vec::new();
    for (i, input) in vars.iter().enumerate() {
        // `i` is below `vars.len()`, which is below 32 once `rows` exists,
        // so this shift can't overflow.
        let bit = 1u32 << i;
        let ignored = |e: &Expr| (0..rows).all(|r| eval(e, &vars, r) == eval(e, &vars, r ^ bit));
        if d.outputs.iter().all(|(_, e)| ignored(e)) {
            out.push(if named {
                format!("note: input {input} does not affect any output")
            } else {
                format!("note: input {input} does not affect the output")
            });
        }
    }
    for (name, e) in &d.outputs {
        let first = eval(e, &vars, 0);
        if (0..rows).all(|r| eval(e, &vars, r) == first) {
            let v = u8::from(first);
            out.push(if named {
                format!(
                    "note: output {name} is always {v}, so some stuck wires can never change it"
                )
            } else {
                format!("note: the output is always {v}, so some stuck wires can never change it")
            });
        }
    }
    out
}
// ANCHOR_END: notes

/// The number of truth-table rows over `k` inputs, 2^k, or `None` when a
/// `u32` row number can't hold them (32 inputs or more). Every design that
/// gets past `parse` has at most 4 inputs, so `None` only reaches code that
/// built an impossible design by hand, which then gets a harmless answer
/// instead of an overflow panic.
fn row_count(k: usize) -> Option<u32> {
    u32::try_from(k).ok().and_then(|k| 1u32.checked_shl(k))
}

/// The widest line the report wraps to: the classic 80-column terminal the
/// hero must fit (spec §4.10, §7 `hero_fits_one_screen`).
const WIDTH: usize = 80;

// ANCHOR: verdicts
/// The DRC message on a pass. It's a constant because a pass *means* zero
/// violations: there is no other number it could print.
pub const DRC_PASS: &str = "wiring rules: 0 violations";

// ANCHOR: atpg_pass
/// The ATPG message on a pass: how many test rows the factory needs, how
/// many stuck wires they catch, and the proof that one fewer can't.
///
/// `tests` is the size k of the minimum test set (the rows on the `tests`
/// line just above) and `detected` the number d of stuck wires that some
/// row can catch (the redundant ones, which no row can catch, get their own
/// line instead): `4 tests catch all 10 catchable stuck wires; no 3 can`.
///
/// The wording is the second I tried. The first, `4 inputs catch all 10
/// catchable stuck wires, 3 can't`, read to a reviewer as "3 wires can't be
/// caught", since the nearest noun to "3" was "wires", and "inputs" also
/// collided with the formula's inputs. "Tests" matches the line above, and
/// "no 3 can" can only mean "no 3 tests can". The words follow the counts
/// ("1 test catches", "1 catchable stuck wire"), and with one test there is
/// no smaller set to rule out, so the clause is left off. The worst case,
/// 16 tests and 56 wires, is exactly 80 columns with the `ATPG  pass  `
/// prefix.
///
/// # Examples
///
/// ```
/// use tapeout::render::atpg_pass;
/// assert_eq!(
///     atpg_pass(4, 10),
///     "factory test: 4 tests catch all 10 catchable stuck wires; no 3 can"
/// );
/// assert_eq!(atpg_pass(1, 1), "factory test: 1 test catches all 1 catchable stuck wire");
/// ```
#[must_use]
pub fn atpg_pass(tests: usize, detected: usize) -> String {
    let wires = if detected == 1 { "wire" } else { "wires" };
    if tests == 1 {
        format!("factory test: 1 test catches all {detected} catchable stuck {wires}")
    } else {
        let fewer = tests.saturating_sub(1);
        format!(
            "factory test: {tests} tests catch all {detected} catchable stuck {wires}; no {fewer} can"
        )
    }
}
// ANCHOR_END: atpg_pass

/// The LVS message on a pass: what was compared, and over how many rows.
///
/// LVS (layout versus schematic) checks the extracted chip two ways: its
/// pins and gates against the netlist ("pins"), and its truth table against
/// the formula, row by row. The rows are the chip's own: 2 to the number of
/// inputs it was *drawn* with, after folding, so `a & 0 | b & c` reports
/// `4/4`, not `8/8`. With two or more outputs every output is checked on
/// every row, and the line says so.
#[must_use]
pub fn lvs_pass(n: &Netlist) -> String {
    // A netlist from `synth` has at most 4 inputs; one built in code with 32
    // or more would print `0/0`, which is obviously wrong, rather than a
    // plausible count that isn't true.
    let rows = row_count(n.inputs.len()).unwrap_or(0);
    match n.outputs.len() {
        1 => format!("the drawn chip computes your formula (pins + {rows}/{rows} rows)"),
        k => format!("the drawn chip computes all {k} formulas (pins + {rows}/{rows} rows each)"),
    }
}

/// One exit-0 verdict line (spec §5.5): the check name padded to 6 columns,
/// `pass`, two spaces, the message.
///
/// The verdict is a word, never a `✓`: a word survives every font, a pipe
/// into a file and a screen reader, and `grep pass` finds it.
#[must_use]
pub fn verdict(check: &str, msg: &str) -> String {
    format!("{check:<6}pass  {msg}")
}

/// One status line of a `--break` run (spec §5.6): the check name padded to
/// 6 columns, the status padded to 7 plus 2 spaces, the message.
///
/// The extra padding is there because a `--break` block mixes `pass`,
/// `FAIL` and `not run`, and 7 is the width of `not run`: with it, every
/// message in the block starts in the same column, so the eye reads down
/// one edge to find the check that fired.
///
/// # Examples
///
/// ```
/// use tapeout::render::status_line;
///
/// assert_eq!(
///     status_line("LVS", "not run", "the layout failed DRC"),
///     "LVS   not run  the layout failed DRC"
/// );
/// ```
#[must_use]
pub fn status_line(check: &str, status: &str, msg: &str) -> String {
    format!("{check:<6}{status:<7}  {msg}")
}

/// How a `DRC   FAIL` line names a violation: the rule, the tile, and the
/// rule's own words, `SHORT at x=2 y=0: one piece of metal touches nets a
/// and b`. The coordinates are tiles, x east and y south from the die's
/// top-left corner, the same frame the drawing uses, so a reader can count
/// to the spot.
#[must_use]
pub fn violation(v: &Violation) -> String {
    format!("{} at x={} y={}: {}", v.rule.label(), v.x, v.y, v.detail)
}
// ANCHOR_END: verdicts

// ANCHOR: planted
/// The `planted:` line for `--break short`: which two nets were tied, and
/// the tile the `X` marks (the middle of the bridge).
#[must_use]
pub fn planted_short(a: &str, b: &str, (x, y): (usize, usize)) -> String {
    format!("planted: a short between nets {a} and {b} at x={x} y={y}")
}

/// The `planted:` line for `--break open`: the net that was cut, and the
/// tile the `X` marks (the west or north end of the cut link).
#[must_use]
pub fn planted_open(net: &str, (x, y): (usize, usize)) -> String {
    format!("planted: a cut in net {net} at x={x} y={y}")
}

/// The `planted:` line for `--break swap`: the two nets whose labels were
/// exchanged, on which cell, by its index and cell name.
#[must_use]
pub fn planted_swap(a: &str, b: &str, cell: usize, kind: GateKind) -> String {
    format!(
        "planted: nets {a} and {b} swapped on cell {cell} ({}) pins A and B",
        kind.label()
    )
}

/// The `planted:` line for `--break stuck`: the net and the value it is
/// stuck at.
#[must_use]
pub fn planted_stuck(net: &str, value: bool) -> String {
    format!("planted: net {net} stuck at {}", u8::from(value))
}

/// The last line of a `--break` run whose fault was found: `what` is the
/// fault as the line names it (`short`, or `stuck wire n3/0`), `by` the
/// check that found it (`DRC`, `LVS (structural)`, `the factory test`).
#[must_use]
pub fn caught(what: &str, by: &str) -> String {
    format!("caught: the planted {what} was found by {by}")
}

/// The last line of a `--break` run whose fault slipped past every check.
/// The CLI follows it with an exit-2 error, because a planted fault that
/// passes is a bug in a checker.
#[must_use]
pub fn not_caught(kind: &str) -> String {
    format!("caught: NO, the planted {kind} passed every check")
}
// ANCHOR_END: planted

// ANCHOR: test_lines
/// One truth-table row as the inputs' values, `inputs[0]` leftmost: row 1
/// of `(a b)` is `10`, a=1 b=0.
///
/// That is the reverse of how the row number is written in binary (bit 0 is
/// the rightmost digit of `01`), and it's on purpose: the pattern lines up
/// under the names in `tests (a b c):`, so a reader can read each column as
/// one input. Only the first `n` bits print; past bit 31 a row has no bits,
/// and those inputs read 0, the same rule `eval` uses.
#[must_use]
pub fn bits(row: u32, n: usize) -> String {
    (0..n)
        .map(|i| {
            let on = u32::try_from(i)
                .ok()
                .and_then(|i| row.checked_shr(i))
                .is_some_and(|b| b & 1 == 1);
            if on { '1' } else { '0' }
        })
        .collect()
}

/// The factory-test line (spec §4.10): the chip's input names, then each
/// test pattern, in ascending row order, wrapped at 80 columns.
///
/// ATPG (automatic test pattern generation) picks the smallest set of input
/// patterns that catches every stuck wire that can change an output; this
/// is that set, the list a tester would apply to each chip off the line. I
/// sort the rows here rather than trusting the caller's order, so the line
/// is the same however the set was found. The names are the netlist's own
/// inputs, the ones that have pins, in pin order, so each column of a
/// pattern is the pin drawn at that position on the die's left edge.
#[must_use]
pub fn tests_line(n: &Netlist, rows: &[u32]) -> String {
    let names: Vec<&str> = n.inputs.iter().map(|(s, _)| s.as_str()).collect();
    let mut rows = rows.to_vec();
    rows.sort_unstable();
    let patterns = rows.iter().map(|&r| bits(r, names.len()));
    wrap(&format!("tests ({}):", names.join(" ")), patterns)
}

/// The redundant line (spec §4.10): how many stuck wires no test can ever
/// see, out of all of them, and their names, wrapped like the tests line.
/// `None` when there are none, because the line appears only if any.
///
/// A redundant fault is not a hole in the test. It's a wire whose stuck
/// value can't change any output on any row, so no test *could* catch it,
/// on this chip or any other. Listing them keeps the factory-test claim
/// honest: "all catchable" means all but these.
#[must_use]
pub fn redundant_line(faults: &[String], total: usize) -> Option<String> {
    (!faults.is_empty()).then(|| {
        let head = format!(
            "redundant: {} of {total} stuck wires can never change an output:",
            faults.len()
        );
        wrap(&head, faults)
    })
}

/// Joins `head` and `words` with single spaces, breaking before any word
/// that would end past column 80 and starting each continuation with a
/// 2-space indent. Returns the lines joined by `\n`, with no final newline.
///
/// Greedy filling is enough here: the words are short (a pattern is at most
/// 4 characters, a fault name at most 10, an 8-letter net name and `/0`)
/// and all the same kind, so there is no better break to look ahead for. I count characters, not bytes, though
/// every word today is ASCII, so the count stays right if a name ever
/// isn't.
fn wrap<S: AsRef<str>>(head: &str, words: impl IntoIterator<Item = S>) -> String {
    let mut out = head.to_string();
    let mut col = head.chars().count();
    for w in words {
        let w = w.as_ref();
        let len = w.chars().count();
        if col + 1 + len <= WIDTH {
            out.push(' ');
            col += 1 + len;
        } else {
            out.push_str("\n  ");
            col = 2 + len;
        }
        out.push_str(w);
    }
    out
}
// ANCHOR_END: test_lines

#[cfg(test)]
mod picture;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drc::Rule;
    use crate::parse::parse;
    use crate::place::fixtures;

    /// Joins single-output parses into one design, the way the `;` grammar
    /// will once the one-output guard lifts. `parse` still refuses a second
    /// output, and the two-output wording needs a test now.
    fn design(outputs: &[&str]) -> Design {
        let outputs = outputs.iter().flat_map(|s| parse(s).unwrap().outputs);
        Design {
            outputs: outputs.collect(),
        }
    }

    /// Spec row `unused_input_note`: a constant switched `a` off, so the
    /// chip has no pin for it, and the note says why.
    #[test]
    fn folded_input_note() {
        let d = parse("a & 0 | b & c").unwrap();
        assert_eq!(notes(&d), ["note: input a does not affect the output"]);
    }

    /// Spec row `semantic_dont_care_note`: `b | ~b` is always 1, so `b` has a
    /// pin but can't change the answer. No constant appears in the formula,
    /// so only the truth table can find this.
    #[test]
    fn cancelled_input_note() {
        let d = parse("a & (b|~b)").unwrap();
        assert_eq!(notes(&d), ["note: input b does not affect the output"]);
    }

    /// A formula where every input matters gets no notes at all, so the
    /// hero's output has no note lines between the key and the verdicts.
    #[test]
    fn hero_has_no_notes() {
        assert!(notes(&parse("(a&b)|~c").unwrap()).is_empty());
    }

    /// `a | ~a` is always 1 (synthesis has no tautology check, so it reaches
    /// the drawing). Both rules fire: `a` can't change the output, and the
    /// output never changes; the input line comes first.
    #[test]
    fn constant_output_note() {
        assert_eq!(
            notes(&parse("a | ~a").unwrap()),
            [
                "note: input a does not affect the output",
                "note: the output is always 1, so some stuck wires can never change it",
            ]
        );
    }

    /// With two or more outputs, an input that some output ignores is
    /// normal and gets no note; only an input that no output uses does
    /// (`d` here, which cancels in `s` and is absent from `co`). A constant
    /// output still gets its own line, naming it.
    #[test]
    fn two_output_notes_name_the_output() {
        let d = design(&["s = a & (d | ~d)", "co = a & b", "z = b & ~b"]);
        assert_eq!(
            notes(&d),
            [
                "note: input d does not affect any output",
                "note: output z is always 0, so some stuck wires can never change it",
            ]
        );
        assert!(notes(&design(&["s = a ^ c", "co = a & b"])).is_empty());
    }

    /// The exit-0 verdict lines of spec §5.5, word for word: the check name
    /// padded to 6 columns, `pass`, two spaces, the message. LVS counts
    /// rows over the *drawn* inputs, and switches to the k-output wording.
    #[test]
    fn verdict_lines_match_the_spec() {
        assert_eq!(
            verdict("DRC", DRC_PASS),
            "DRC   pass  wiring rules: 0 violations"
        );
        assert_eq!(
            verdict("LVS", &lvs_pass(&fixtures::hero())),
            "LVS   pass  the drawn chip computes your formula (pins + 8/8 rows)"
        );
        assert_eq!(
            verdict("LVS", &lvs_pass(&fixtures::folded())),
            "LVS   pass  the drawn chip computes your formula (pins + 4/4 rows)"
        );
        assert_eq!(
            verdict("LVS", &lvs_pass(&fixtures::half_adder())),
            "LVS   pass  the drawn chip computes all 2 formulas (pins + 4/4 rows each)"
        );
    }

    /// The ATPG verdict of spec §5.5 in all its grammatical forms, plus the
    /// two widths the spec pins: the full adder's line is 78 columns, and the
    /// worst case (16 tests, 56 faults) is exactly 80.
    #[test]
    fn atpg_verdict_matches_the_spec() {
        assert_eq!(
            verdict("ATPG", &atpg_pass(4, 10)),
            "ATPG  pass  factory test: 4 tests catch all 10 catchable stuck wires; no 3 can"
        );
        assert_eq!(
            verdict("ATPG", &atpg_pass(1, 2)),
            "ATPG  pass  factory test: 1 test catches all 2 catchable stuck wires"
        );
        assert_eq!(
            atpg_pass(2, 1),
            "factory test: 2 tests catch all 1 catchable stuck wire; no 1 can"
        );
        let adder = verdict("ATPG", &atpg_pass(6, 34));
        assert_eq!(
            adder,
            "ATPG  pass  factory test: 6 tests catch all 34 catchable stuck wires; no 5 can"
        );
        assert_eq!(adder.chars().count(), 78);
        assert_eq!(verdict("ATPG", &atpg_pass(16, 56)).chars().count(), 80);
    }

    /// The `--break` blocks of spec §5.6: the status padded to 7 columns
    /// plus 2 spaces, so `pass`, `FAIL` and `not run` line up, and the DRC
    /// message built from the first violation.
    #[test]
    fn break_lines_match_the_spec() {
        let short = Violation {
            rule: Rule::Short,
            x: 2,
            y: 0,
            detail: "one piece of metal touches nets a and b".into(),
        };
        let lvs = "structural: cell 0 (ND2) pin A: expected net a, found net b \
                   (functional check passes: NAND is symmetric)";
        let block = [
            status_line("DRC", "FAIL", &violation(&short)),
            status_line("LVS", "not run", "the layout failed DRC"),
            status_line("DRC", "pass", DRC_PASS),
            status_line("LVS", "FAIL", lvs),
            status_line("ATPG", "not run", "the layout failed LVS"),
        ];
        assert_eq!(
            block,
            [
                "DRC   FAIL     SHORT at x=2 y=0: one piece of metal touches nets a and b",
                "LVS   not run  the layout failed DRC",
                "DRC   pass     wiring rules: 0 violations",
                "LVS   FAIL     structural: cell 0 (ND2) pin A: expected net a, found net b \
                 (functional check passes: NAND is symmetric)",
                "ATPG  not run  the layout failed LVS",
            ]
        );
    }

    /// The `planted:` and `caught:` lines of spec §5.6, one per kind, and
    /// the line for a fault no check caught.
    #[test]
    fn planted_and_caught_lines_match_the_spec() {
        assert_eq!(
            [
                planted_short("a", "b", (0, 5)),
                planted_open("a", (3, 1)),
                planted_swap("a", "b", 0, GateKind::Nand2),
                planted_stuck("n3", false),
                caught("short", "DRC"),
                caught("swap", "LVS (structural)"),
                caught("stuck wire n3/0", "the factory test"),
                not_caught("open"),
            ],
            [
                "planted: a short between nets a and b at x=0 y=5",
                "planted: a cut in net a at x=3 y=1",
                "planted: nets a and b swapped on cell 0 (ND2) pins A and B",
                "planted: net n3 stuck at 0",
                "caught: the planted short was found by DRC",
                "caught: the planted swap was found by LVS (structural)",
                "caught: the planted stuck wire n3/0 was found by the factory test",
                "caught: NO, the planted open passed every check",
            ]
        );
    }

    /// Spec rows `hero_atpg_vectors` and `atpg_prints_inputs_in_order`: a
    /// test pattern prints `inputs[0]` leftmost, and the patterns come in
    /// ascending row order whatever order they arrive in.
    #[test]
    fn tests_line_orders_rows_and_bits() {
        assert_eq!(bits(1, 2), "10");
        assert_eq!(bits(6, 3), "011");
        assert_eq!(
            tests_line(&fixtures::hero(), &[7, 0, 6, 5]),
            "tests (a b c): 000 101 011 111"
        );
    }

    /// Spec §4.10: a line that would pass 80 columns breaks between words,
    /// and the rest continues on lines indented by 2 spaces. All 16 rows of
    /// a 4-input design take 96 columns, so they wrap after 12 patterns.
    #[test]
    fn long_lines_wrap_at_80_columns() {
        let n = fixtures::mixed();
        let rows: Vec<u32> = (0..16).collect();
        let line = tests_line(&n, &rows);
        assert_eq!(
            line,
            "tests (a b c d): 0000 1000 0100 1100 0010 1010 0110 1110 0001 1001 0101 1101\n  \
             0011 1011 0111 1111"
        );
        assert!(line.lines().all(|l| l.chars().count() <= 80));
        let faults = ["a/0", "a/1", "n1/0", "out/1", "c0.A/1", "c1.B/0"];
        let faults: Vec<String> = faults.map(String::from).to_vec();
        assert_eq!(
            redundant_line(&faults, 10).as_deref(),
            Some(
                "redundant: 6 of 10 stuck wires can never change an output: \
                 a/0 a/1 n1/0 out/1\n  c0.A/1 c1.B/0"
            )
        );
        assert_eq!(redundant_line(&[], 10), None);
    }
}
