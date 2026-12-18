//! Rendering: the chip drawn in the terminal, and the report lines under it.
//!
//! This file grows in pieces. The report lines come first, because they are
//! plain text with exact wording; the drawing of the die follows. `render`
//! keeps its stub body until the pipeline's results reach [`Report`].

use crate::Report;
use crate::drc::Violation;
use crate::parse::{Design, eval};
use crate::synth::{GateKind, Netlist};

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
/// 16 rows per check, so I evaluate the tree directly instead of caching a
/// table; the whole function does at most 4 · 2 · 16 · 2 evaluations.
///
/// The order is fixed, so the output is the same on every run: first one
/// line per (input, output) pair, inputs in sorted order and outputs in
/// formula order within each input, then one line per constant output. A
/// constant output gets both kinds of line, because both statements are
/// true and the spec lists them as independent rules. With one output the
/// lines say "the output"; with two or more they name it.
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
        for (name, e) in &d.outputs {
            if (0..rows).all(|r| eval(e, &vars, r) == eval(e, &vars, r ^ bit)) {
                out.push(if named {
                    format!("note: input {input} does not affect output {name}")
                } else {
                    format!("note: input {input} does not affect the output")
                });
            }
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

    /// With two outputs each note names its output, and the pairs come
    /// inputs first, then outputs in formula order: `b` (only in `s`) before
    /// `c` (only in `co`), and a constant `z` gets its own line last.
    #[test]
    fn two_output_notes_name_the_output() {
        let d = design(&["s = a ^ c", "co = a & b", "z = b & ~b"]);
        assert_eq!(
            notes(&d),
            [
                "note: input a does not affect output z",
                "note: input b does not affect output s",
                "note: input b does not affect output z",
                "note: input c does not affect output co",
                "note: input c does not affect output z",
                "note: output z is always 0, so some stuck wires can never change it",
            ]
        );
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
