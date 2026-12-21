//! Unit tests for `lib.rs`. I keep them out of that file so it reads as
//! the pipeline alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;
use crate::parse::parse;

/// Joins single-output parses into one design, as the `;` grammar does.
fn design(outputs: &[&str]) -> Design {
    let outputs = outputs.iter().flat_map(|s| parse(s).unwrap().outputs);
    Design {
        outputs: outputs.collect(),
        bare_name: false,
    }
}

/// A constant switched `a` off, so the chip has no pin for it, and the
/// note says why.
#[test]
fn folded_input_note() {
    let d = parse("a & 0 | b & c").unwrap();
    assert_eq!(notes(&d), ["note: input a does not affect the output"]);
}

/// `b | ~b` is always 1, so `b` has a pin but can't change the answer. No
/// constant appears in the formula, so only the truth table can find this.
/// What's left is `a & 1`, so the output is just `a`, and says so,
/// naming it when the formula did.
#[test]
fn cancelled_input_note() {
    let d = parse("a & (b|~b)").unwrap();
    assert_eq!(
        notes(&d),
        [
            "note: input b does not affect the output",
            "note: the output always equals input a: the gates simplify to a wire",
        ]
    );
    // Named by the user, the output is named in the note too.
    assert_eq!(
        notes(&parse("y = a & (b|~b)").unwrap())[1],
        "note: output y always equals input a: its gates simplify to a wire"
    );
}

/// `a & a` and `a | a&b` are just `a` by logic, though nothing folds
/// away, so they're built; the note says the chip amounts to a wire. An
/// output that equals an input inverted is a real inverter and gets none.
#[test]
fn wire_by_logic_note() {
    for f in ["a & a", "a | a&b", "b & (a | b)"] {
        assert!(run(f).is_ok(), "{f} is built, not refused");
        let want = if f.starts_with('b') { "b" } else { "a" };
        assert_eq!(
            notes(&parse(f).unwrap()).last().map(String::as_str),
            Some(
                format!(
                    "note: the output always equals input {want}: the gates simplify to a wire"
                )
                .as_str()
            ),
            "{f}"
        );
    }
    assert!(notes(&parse("~(a & a)").unwrap()).is_empty());
}

/// A formula where every input matters gets no notes at all, so the
/// hero's output has no note lines between the key and the verdicts.
#[test]
fn hero_has_no_notes() {
    assert!(notes(&parse("(a&b)|~c").unwrap()).is_empty());
}

/// `a | ~a` is always 1 (synthesis has no tautology check, so `run`
/// draws it; only the command line refuses it). Both rules fire: `a` can't change the output, and the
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
    // The contradiction is built too, and gets the always-0 note.
    assert!(run("a & ~a").is_ok());
    assert_eq!(
        notes(&parse("a & ~a").unwrap()),
        [
            "note: input a does not affect the output",
            "note: the output is always 0, so some stuck wires can never change it",
        ]
    );
}

/// The command line's refusal by truth table: `a | ~a` gets the error
/// `a | 1` gets, `a & ~a` the one `a & 0` gets, and `a & a` and `a | a&b`
/// the one `a & 1` gets, naming the output when the user did. That
/// includes `out` beside a second output, where only the count of outputs
/// says to name it (a mutation run found nothing checked that). An output
/// that needs a gate passes, even with an input that can't change it.
#[test]
fn refuse_trivial_by_truth_table() {
    let refused = |src: &str| refuse_trivial(&parse(src).unwrap());
    let folded = |src: &str| synth::synth(&parse(src).unwrap()).map(|_| ());
    for (by_logic, by_folding) in [
        ("a | ~a", "a | 1"),
        ("a & ~a", "a & 0"),
        ("a & a", "a & 1"),
        ("a | a&b", "a & 1"),
        ("x = b & (a | b); y = a & c", "x = b & 1; y = a & c"),
        ("out = a | ~a; y = a & b", "out = a | 1; y = a & b"),
    ] {
        assert!(folded(by_folding).is_err(), "{by_folding}");
        assert_eq!(refused(by_logic), folded(by_folding), "{by_logic}");
    }
    for f in ["(a&b)|~c", "a & 0 | b & c", "~(a & a)", "a | ~a&b"] {
        assert_eq!(refused(f), Ok(()), "{f}");
    }
}

/// Whatever synthesis refuses for folding, `refuse_trivial` refuses with
/// the identical error, hints and all: the bare `a` still gets the
/// shell-quoting hint and `(a)` the one asking for a gate. So at the
/// command line it never shows which of the two got there first.
#[test]
fn refuse_trivial_agrees_with_synth_on_folds() {
    for f in [
        "1",
        "~0",
        "a & 0",
        "a",
        "(a)",
        "y = a",
        "out = a",
        "~~a",
        "a & 1",
        "x = a & b; y = 1",
        "x = b; y = a & c",
    ] {
        let d = parse(f).unwrap();
        let folded = synth::synth(&d).map(|_| ());
        assert!(folded.is_err(), "{f}");
        assert_eq!(refuse_trivial(&d), folded, "{f}");
    }
}

/// The 256-byte limit fits the largest design the other limits allow, 15
/// one-gate outputs, even with 8-character output names, if it's written
/// without spaces: 239 bytes. With 8-character input names too, 8 such
/// outputs come to 239 bytes and build; with the usual spaces that design
/// is 278 bytes, and the refusal says what to shorten.
#[test]
fn eight_outputs_with_long_names_fit() {
    let fifteen: Vec<String> = (1..=15).map(|i| format!("output{i:02}=~(a&b)")).collect();
    let fifteen = fifteen.join(";");
    assert_eq!(fifteen.len(), 239);
    assert!(
        run(&fifteen).is_ok_and(|r| r.netlist.gates.len() == 15),
        "{fifteen}"
    );
    let outputs: Vec<String> = (1..=8)
        .map(|i| format!("result_{i}=~(input_aa&input_bb)"))
        .collect();
    let tight = outputs.join(";");
    assert_eq!(tight.len(), 239);
    assert!(run(&tight).is_ok(), "{tight}");
    let spaced = tight
        .replace('=', " = ")
        .replace('&', " & ")
        .replace(';', "; ");
    assert_eq!(spaced.len(), 278);
    let err = run(&spaced).expect_err("over 256 bytes");
    assert_eq!(err, Error::TooLong { len: 278 });
    assert_eq!(
        err.hint().as_deref(),
        Some("4 inputs and 15 gates fit: shorten names, drop spaces or repeated terms")
    );
}

/// With two or more outputs, an input that some output ignores is
/// normal and gets no note; only an input that no output uses does
/// (`d` here, which cancels in `s` and is absent from `co`). A constant
/// output still gets its own line, naming it, and so does `s`, which is
/// just input `a` once `d` cancels.
#[test]
fn two_output_notes_name_the_output() {
    let d = design(&["s = a & (d | ~d)", "co = a & b", "z = b & ~b"]);
    assert_eq!(
        notes(&d),
        [
            "note: input d does not affect any output",
            "note: output s always equals input a: its gates simplify to a wire",
            "note: output z is always 0, so some stuck wires can never change it",
        ]
    );
    assert!(notes(&design(&["s = a ^ c", "co = a & b"])).is_empty());
}
