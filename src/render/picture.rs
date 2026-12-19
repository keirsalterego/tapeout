//! The die-picture tests: what [`die`] draws, read back and measured.
//!
//! The text lines under the die are tested next to their formatters in
//! `render.rs`. These tests look at the picture itself: that every tile
//! shows exactly its own metal (`render_matches_grid`, the claim the README
//! makes), that it uses only the allowed glyphs and closes every colour
//! span, that the key sits right under it, that the showcase designs fit
//! their screens, and that a planted fault shows where it was planted.

use super::*;
use crate::corrupt::{Edit, apply};
use crate::generate::{DEFAULT_SEED, EXAMPLES};
use crate::layout;
use crate::place::{Pin, fixtures};
use crate::rng::Rng;
use crate::route::Layer;

/// Every glyph the drawing may use besides ASCII: box-drawing lines, the via
/// and shade glyphs, plus the double lines of the die's outline.
const GLYPHS: &str = "─│┌┐└┘├┤┬┴┼●■░▒▓█╔╗╚╝═║";

/// The key line, exactly as printed (75 columns).
const KEY: &str = "key  ─ lower wire  │ upper wire  ● via  ND2 NAND  NR2 NOR  XR2 XOR  INV NOT";

/// Every design the README builds: the full adder (also the GIF's), the
/// 2-bit comparator from "Why not test every input?", the built formulas
/// under Known limits and in Try to break it, and the smaller showcase
/// formulas `~(a&b)`, `a^b^c`, the mux and majority.
const SHOWCASE: [&str; 11] = [
    "~(a&b)",
    "y = s&a | ~s&b",
    "a^b^c",
    "y = a&b | a&c | b&c",
    "s = a^b^c; co = a&b | c&(a^b)",
    "eq = ~(a1^b1) & ~(a0^b0)",
    "~a&b | ~a&c",
    "a & ~a",
    "a & a",
    "a | ~a",
    "a | a&b",
];

/// The full exit-0 text for a formula, exactly as the CLI prints it.
fn rendered(src: &str, color: bool) -> String {
    render(&crate::run(src).unwrap(), color)
}

/// The fixtures plus the first 300 of the 500 random netlists the router's
/// own tests run on: 1 to 4 inputs, 1 to 8 gates, one or two outputs.
///
/// Every third random netlist gets long names, up to the 8-character limit
/// and of mixed lengths, so the label column, the outline's offset and the
/// output labels are checked with names wider than one letter. Names are
/// only labels: the layout is the same, the drawing must just make room.
fn netlists() -> Vec<Netlist> {
    const INPUTS: [&str; 4] = ["alpha_01", "b2", "carry_in", "dat"];
    const OUTPUTS: [&str; 2] = ["result_1", "co"];
    let mut rng = Rng::new(DEFAULT_SEED);
    let random = (0..300).map(|i| {
        let mut n = fixtures::random(&mut rng);
        if i % 3 == 0 {
            for ((name, _), long) in n.inputs.iter_mut().zip(INPUTS) {
                *name = long.to_owned();
            }
            for ((name, _), long) in n.outputs.iter_mut().zip(OUTPUTS) {
                *name = long.to_owned();
            }
        }
        n
    });
    fixtures::all().into_iter().chain(random).collect()
}

/// What a drawn character says about its tile, read back with a table
/// of its own, not with the renderer's code: `(m1, m2, via)`. A via
/// reads as both layers too, since a via sits only where both layers
/// carry its net. `None` for a character that isn't a metal glyph or a
/// blank (cell art, or anything unexpected).
fn decode(c: char) -> Option<(bool, bool, bool)> {
    match c {
        ' ' => Some((false, false, false)),
        '─' => Some((true, false, false)),
        '│' => Some((false, true, false)),
        '┼' => Some((true, true, false)),
        '●' => Some((true, true, true)),
        _ => None,
    }
}

/// Fails unless `text` has at most `rows` lines, each at most `cols`
/// characters (every glyph here is one column wide).
fn assert_fits(text: &str, rows: usize, cols: usize) {
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() <= rows, "{} lines:\n{text}", lines.len());
    for l in lines {
        assert!(l.chars().count() <= cols, "too wide: {l}");
    }
}

/// The README's claim that the picture *is* the checked geometry. For every
/// tile of every layout, the character drawn there, decoded by [`decode`],
/// equals that tile's M1, M2 and via occupancy, everywhere except the cell
/// bodies; a body tile shows cell art only while it holds no metal. Pin tiles
/// count as outside the body, so the wire is seen entering each cell. The
/// label columns hold exactly each pin's net name, and nothing else.
#[test]
fn render_matches_grid() {
    for (i, n) in netlists().iter().enumerate() {
        let l = layout(n);
        let text = die(n, &l, None, false);
        let all: Vec<Vec<char>> = text.lines().map(|s| s.chars().collect()).collect();
        let (w, h) = (l.grid.width(), l.grid.height());
        assert_eq!(all.len(), h + 2, "netlist {i}");
        // The outline: a top and a bottom row of double lines, and one `║`
        // on each side of every row, outside the tiles.
        let left_w = 1 + n.inputs.iter().map(|(s, _)| s.len()).max().unwrap();
        let rule: String = std::iter::repeat_n('═', w).collect();
        let pad = " ".repeat(left_w);
        assert_eq!(all[0].iter().collect::<String>(), format!("{pad}╔{rule}╗"));
        assert_eq!(
            all[h + 1].iter().collect::<String>(),
            format!("{pad}╚{rule}╝")
        );
        for (y, framed) in all[1..=h].iter().enumerate() {
            assert_eq!(framed.get(left_w), Some(&'║'), "netlist {i} row {y}");
            assert_eq!(
                framed.get(left_w + w + 1),
                Some(&'║'),
                "netlist {i} row {y}"
            );
            let line: Vec<char> = framed[..left_w]
                .iter()
                .chain(&framed[left_w + 1..left_w + 1 + w])
                .chain(framed.get(left_w + w + 2..).unwrap_or(&[]))
                .copied()
                .collect();
            let line = &line;
            let at = |x: usize| line.get(x).copied().unwrap_or(' ');
            for x in 0..w {
                let (c, t) = (at(left_w + x), l.grid.at(x, y).unwrap());
                let cells = &l.placement.cells;
                let pins = cells.iter().flat_map(|cell| &cell.pins);
                let pin = pins.chain(&l.placement.io).any(|p| (p.x, p.y) == (x, y));
                let body = !pin && cells.iter().any(|cell| cell.contains(x, y));
                let held = (t.m1 != 0, t.m2 != 0, t.via);
                if body && t.is_empty() {
                    assert!(c != ' ' && decode(c).is_none(), "{i}: art {c:?} at {x},{y}");
                } else {
                    assert_eq!(decode(c), Some(held), "netlist {i} tile {x},{y}");
                }
            }
            let label = |p: &Pin| (p.y == y).then(|| n.net_name(p.net));
            let io = &l.placement.io;
            let name_in = io.iter().filter(|p| p.x == 0).find_map(label);
            let name_out = io.iter().filter(|p| p.x == w - 1).find_map(label);
            let left: String = (0..left_w).map(at).collect();
            let right: String = line.iter().skip(left_w + w).collect();
            let want_left = format!("{:>1$} ", name_in.unwrap_or_default(), left_w - 1);
            assert_eq!(left, want_left, "netlist {i} row {y}");
            assert_eq!(right, name_out.map(|s| format!(" {s}")).unwrap_or_default());
        }
    }
}

/// Every non-ASCII character of the full report is one of the allowed glyphs,
/// so the picture looks the same in any font with the box-drawing block.
#[test]
fn render_uses_allowed_glyphs() {
    for src in EXAMPLES.iter().chain(&SHOWCASE) {
        let text = rendered(src, false);
        assert!(text.contains('─'), "no metal drawn:\n{text}");
        for c in text.chars().filter(|c| !c.is_ascii()) {
            assert!(GLYPHS.contains(c), "{c:?} is not an allowed glyph");
        }
    }
}

/// The line right after the die's last row is the exact key line, and nothing
/// above it has a `:` (the notes, tests and verdicts all do, so none of them
/// crept above the key).
#[test]
fn key_line_under_die() {
    let r = crate::run(EXAMPLES[0]).unwrap();
    let text = render(&r, false);
    let lines: Vec<&str> = text.lines().collect();
    // The die's rows plus the top and bottom of its outline.
    let h = r.layout.grid.height() + 2;
    assert_eq!(key(false), KEY);
    assert_eq!(KEY.chars().count(), 75);
    assert_eq!(lines[h], KEY);
    assert!(lines[..h].iter().all(|s| !s.contains(':')));
}

/// With colour on, every line that opens an SGR span closes it before its end,
/// so a Ctrl-C between two lines never leaves the terminal coloured. It runs
/// with an `X` marker too, and checks that each colour really appears.
#[test]
fn color_spans_reset() {
    let mut all = String::new();
    for src in EXAMPLES.iter().chain(&SHOWCASE) {
        all += &rendered(src, true);
    }
    for n in netlists() {
        let l = layout(&n);
        all += &die(&n, &l, Some((0, l.placement.top)), true);
    }
    for line in all.lines() {
        let mut open = false;
        let mut rest = line;
        while let Some(i) = rest.find('\x1b') {
            let end = rest[i..].find('m').expect("an SGR sequence ends in m");
            open = &rest[i..=i + end] != "\x1b[0m";
            rest = &rest[i + end + 1..];
        }
        assert!(!open, "line ends inside a colour span: {line:?}");
    }
    for sgr in [
        "\x1b[36m─",
        "\x1b[33m│",
        "\x1b[1m●",
        "\x1b[2m",
        "\x1b[41mX\x1b[0m",
        "\x1b[32mpass\x1b[0m",
    ] {
        assert!(all.contains(sgr), "{sgr:?} never drawn");
    }
}

/// The hero's whole exit-0 output fits 80 × 24: the 11-row die inside its
/// outline, the key, the tests line and the three verdicts.
#[test]
fn hero_fits_one_screen() {
    let text = rendered(EXAMPLES[0], false);
    assert_eq!(text.lines().count(), 11 + 2 + 5, "{text}");
    assert_fits(&text, 24, 80);
}

/// Every design in [`SHOWCASE`], and every example (the hero among them),
/// fits 80 × 40 with everything printed, notes included.
#[test]
fn showcase_fits_80x40() {
    for src in EXAMPLES.iter().chain(&SHOWCASE) {
        assert_fits(&rendered(src, false), 40, 80);
    }
}

/// The `X` of `--break` replaces exactly one tile, and in colour it sits
/// on a red background. Metal that crosses a cell body (an OBSTRUCTION)
/// shows through the cell art, so the art never hides an obstruction.
#[test]
fn faults_show_on_the_die() {
    let n = fixtures::hero();
    let mut l = layout(&n);
    // The hero's labels are one letter plus a space; the outline adds one
    // more column on the left and one row on top.
    let left_w = 3;
    let c = &l.placement.cells[0];
    let (bx, by) = (c.x + 1, c.y + 1);
    let plain = die(&n, &l, None, false);
    let marked = die(&n, &l, Some((bx, by)), false);
    let row = |text: &str| {
        text.lines()
            .nth(by + 1)
            .unwrap()
            .chars()
            .collect::<Vec<_>>()
    };
    let (before, after) = (row(&plain), row(&marked));
    assert_eq!(after[left_w + bx], 'X');
    let changed = (0..after.len()).filter(|&i| after[i] != before[i]).count();
    assert_eq!(changed, 1);
    assert!(die(&n, &l, Some((bx, by)), true).contains("\x1b[41mX\x1b[0m"));
    apply(
        &mut l,
        &Edit::Link {
            x: bx,
            y: by,
            layer: Layer::M1,
            add: true,
        },
    );
    let through = row(&die(&n, &l, None, false));
    assert_eq!(&through[left_w + bx..left_w + bx + 2], ['─', '─']);
}

// ANCHOR: hero_picture
/// The hero's die, exactly: the picture the module docs and the book show
/// (the README shows the full adder instead). This is a regression guard,
/// not evidence (the evidence is `render_matches_grid`); if a change to
/// placement or routing moves it, update this and the module docs together.
#[test]
fn hero_picture() {
    let hero = concat!(
        "  ╔═══════════════════════╗\n",
        "  ║  ●──●                 ║\n",
        "  ║  │●─┼●                ║\n",
        "  ║  ││●┼┼────────●       ║\n",
        "  ║  │││││      ●●│       ║\n",
        "  ║  │││││      │││       ║\n",
        "a ║──●││●┼─▒▒▒▒ │●┼─▒▒▒▒  ║\n",
        "  ║   ││ │▒ND2──● │▒ND2───║ out\n",
        "b ║───●│ ●─▒▒▒▒   ●─▒▒▒▒  ║\n",
        "  ║    │                  ║\n",
        "c ║────●                  ║\n",
        "  ║                       ║\n",
        "  ╚═══════════════════════╝\n",
    );
    let n = fixtures::hero();
    assert_eq!(die(&n, &layout(&n), None, false), hero);
}
// ANCHOR_END: hero_picture
