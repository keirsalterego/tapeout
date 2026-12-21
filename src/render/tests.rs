//! Unit tests for `render.rs`. I keep them out of that file so it reads as
//! the renderer alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;
use crate::drc::Rule;
use crate::place::fixtures;

/// A line may end exactly at column 80, the first line and a
/// continuation alike; a line that ends at 79 has no room for one more
/// ` x`; and the next word then starts a new line indented 2. Only these
/// near-misses catch an off-by-one in the column count: with words of one
/// length, a count one too high or too low rarely moves a break.
#[test]
fn wrap_fills_lines_to_exactly_80() {
    for (lead, width) in [("bbbb", WIDTH), ("bbb", WIDTH - 1)] {
        let mut words = vec!["a".repeat(77), lead.to_owned()];
        words.extend(std::iter::repeat_n("x".to_owned(), 38));
        let text = wrap("h:", &words, 2);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert_eq!((lines[0].len(), lines[1].len()), (WIDTH, width));
        assert_eq!(lines[1], format!("  {lead}{}", " x".repeat(37)));
        assert_eq!(lines[2], "  x");
    }
}

/// The exit-0 verdict lines, word for word: the check name padded to 6
/// columns, `pass`, two spaces, the message. LVS counts rows over the
/// *drawn* inputs, and switches to the k-output wording.
#[test]
fn verdict_lines_word_for_word() {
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
        "LVS   pass  the drawn chip computes both formulas (pins + 4/4 rows each)"
    );
}

/// The ATPG verdict in all its grammatical forms, plus the two widths
/// that matter: the full adder's line is 78 columns, and the
/// worst case (16 tests, 56 faults) is exactly 80.
#[test]
fn atpg_verdict_word_for_word() {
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
        "factory test: 2 tests catch the 1 catchable stuck wire; no 1 can"
    );
    let adder = verdict("ATPG", &atpg_pass(6, 34));
    assert_eq!(
        adder,
        "ATPG  pass  factory test: 6 tests catch all 34 catchable stuck wires; no 5 can"
    );
    assert_eq!(adder.chars().count(), 78);
    assert_eq!(verdict("ATPG", &atpg_pass(16, 56)).chars().count(), 80);
}

/// The `--break` blocks: the status padded to 7 columns plus 2 spaces,
/// so `pass`, `FAIL` and `not run` line up, and the DRC message built
/// from the first violation.
#[test]
fn break_lines_word_for_word() {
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

/// A test pattern prints `inputs[0]` leftmost, and the patterns come in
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

/// A line that would pass 80 columns breaks between words, and the rest
/// continues on lines indented by 2 spaces. All 16 rows of a 4-input
/// design take 96 columns, so they wrap after 12 patterns.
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

/// In colour, a check line's status is green for `pass` and red for
/// `FAIL`; `not run` and every line that isn't a check line stay plain,
/// even one that has `pass` in the same columns, and with colour off
/// nothing changes at all.
#[test]
fn status_words_are_green_and_red_in_colour() {
    let lines = [
        "DRC   pass  wiring rules: 0 violations",
        "LVS   FAIL     structural: cell 0 (ND2) pin A: expected net a, found net b",
        "ATPG  not run  the layout failed LVS",
        "ATPG  pass  factory test: 4 tests catch all 14 catchable stuck wires",
        "tests passing: every row",
    ];
    let paint = |color| {
        let mut out = String::new();
        for line in lines {
            push_line(&mut out, line, color);
        }
        out
    };
    assert_eq!(paint(false), lines.map(|l| format!("{l}\n")).concat());
    assert_eq!(
        paint(true),
        "DRC   \x1b[32mpass\x1b[0m  wiring rules: 0 violations\n\
             LVS   \x1b[31mFAIL\x1b[0m     structural: cell 0 (ND2) pin A: expected net a, found net b\n\
             ATPG  not run  the layout failed LVS\n\
             ATPG  \x1b[32mpass\x1b[0m  factory test: 4 tests catch all 14 catchable stuck wires\n\
             tests passing: every row\n"
    );
}

/// Each kind of tile draws one glyph in its layer's colour: the lower
/// wire in M1's, the upper wire and a crossing in M2's (seen from above,
/// the upper layer covers the lower one), a via in its own, and an
/// empty tile nothing. The legend and the picture use these same pairs.
#[test]
fn each_tile_draws_one_glyph_in_its_layers_colour() {
    use crate::route::{M1_SIDES, M2_SIDES};
    let tile = |m1, m2, via| Tile { m1, m2, via };
    assert_eq!(glyph(tile(0, 0, false)), (' ', ""));
    assert_eq!(glyph(tile(M1_SIDES, 0, false)), ('─', M1));
    assert_eq!(glyph(tile(0, M2_SIDES, false)), ('│', M2));
    assert_eq!(glyph(tile(M1_SIDES, M2_SIDES, false)), ('┼', M2));
    assert_eq!(glyph(tile(M1_SIDES, M2_SIDES, true)), ('●', VIA));
    assert!(M1 != M2 && M2 != VIA && M1 != VIA);
}

/// The real `--break` block, not just the helper: a short on the hero
/// fails DRC in red, and the `X` line under the key says how to count
/// to the tile that the DRC line names. A swap names pins, not tiles,
/// so its `X` line stops at what the mark is.
#[test]
fn break_block_colours_fail_and_explains_the_frame() {
    let key = " the planted fault (x=0 y=0 is the top-left tile; x grows right, y down)";
    let p = crate::plant::plant("(a&b)|~c", crate::plant::Kind::Short).unwrap();
    let text = render_break(&p, true);
    assert!(
        text.contains("\nDRC   \x1b[31mFAIL\x1b[0m     SHORT at "),
        "{text}"
    );
    assert!(
        text.contains(&format!("\n     \x1b[41mX\x1b[0m{key}\n")),
        "{text}"
    );
    let plain = render_break(&p, false);
    assert!(!plain.contains('\x1b'), "{plain}");
    assert!(plain.contains(&format!("\n     X{key}\n")), "{plain}");
    assert!(plain.lines().all(|l| l.chars().count() <= WIDTH), "{plain}");
    let swap = crate::plant::plant("(a&b)|~c", crate::plant::Kind::Swap).unwrap();
    let text = render_break(&swap, false);
    assert!(text.contains("\n     X the planted fault\n"), "{text}");
}
