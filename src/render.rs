//! Rendering: the chip drawn in the terminal, and the report lines under it.
//!
//! This file grows in pieces. The report lines come first, because they are
//! plain text with exact wording; the drawing of the die follows. `render`
//! keeps its stub body until the pipeline's results reach [`Report`].

use crate::Report;
use crate::parse::{Design, eval};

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
    // `parse` allows at most 4 inputs, so this is at most 16 rows. A design
    // built in code with 32 or more inputs has no `u32` row for each
    // combination, so it gets no notes instead of a panic.
    let Some(rows) = u32::try_from(vars.len())
        .ok()
        .and_then(|k| 1u32.checked_shl(k))
    else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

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
}
