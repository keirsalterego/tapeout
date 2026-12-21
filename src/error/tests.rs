//! Unit tests for `error.rs`. I keep them out of that file so it reads as
//! the error type and its messages alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;

/// The error line (after `error: `) and the hint of every parse-time
/// variant that builds its own text. The README quotes these lines, so
/// they are pinned word for word.
#[test]
fn display_and_hint_texts_word_for_word() {
    let cases = [
        (
            Error::IdentTooLong { col: 1, len: 9 },
            "name at column 1 is 9 characters long; the limit is 8",
            "use a shorter name, e.g. 'a1'",
        ),
        (
            Error::TooLong { len: 300 },
            "formula is 300 bytes; the limit is 256",
            "4 inputs and 15 gates fit: shorten names, drop spaces or repeated terms",
        ),
        (
            Error::TooDeep,
            "nesting deeper than 32 (parentheses and ~ both count)",
            "remove redundant ( ) or ~~ pairs",
        ),
        (
            Error::TooManyInputs {
                names: ["a", "b", "c", "d", "e"].map(String::from).to_vec(),
            },
            "5 inputs (a b c d e); the limit is 4",
            "4 inputs keep every proof exhaustive (2^4 = 16 rows); see \"Why the limits\"",
        ),
        (
            Error::NameClash {
                name: "a".to_owned(),
                default_output: false,
                col: Some(1),
            },
            "output name 'a' at column 1 is also an input",
            "rename the output; an output can't be an input or feed another output",
        ),
        (
            Error::NameClash {
                name: "out".to_owned(),
                default_output: true,
                col: None,
            },
            "input 'out' clashes with the default output name",
            "name the output, e.g. 'y = out & a'",
        ),
    ];
    for (e, line, hint) in cases {
        assert_eq!(e.to_string(), line);
        assert_eq!(e.hint().as_deref(), Some(hint), "{line}");
    }
}

/// Synthesis's three errors: too large, a constant in its one-output and
/// named-output forms, and three of the four bare-wire hints. The
/// shell-quoting hint is for a bare name, the needs-a-gate hint for a
/// name that reached me quoted (`(a)`, `y = a`), named or not, and the
/// "simplifies to" hint for a formula that only folded down to a wire;
/// the fourth, for the word `verify`, is pinned in `tests/cli.rs`.
#[test]
fn synthesis_error_texts_word_for_word() {
    let wire = |output: Option<&str>, simplified, quoted| Error::JustWire {
        output: output.map(String::from),
        input: "a".to_owned(),
        simplified,
        quoted,
    };
    let shell = "if you typed & | ( ) unquoted, the shell ate them: tapeout '(a&b)|~c'";
    let needs_input = "give it at least one input, e.g. 'a & b'";
    let cases = [
        (
            Error::TooLarge { gates: 16 },
            "too large: 16 gates (max 15)",
            "drop a term (repeats count too); majority 'a&b | a&c | b&c' is 6 gates",
        ),
        (
            Error::Constant {
                output: None,
                value: true,
                simplified: false,
            },
            "constant output (always 1): nothing to fabricate",
            needs_input,
        ),
        (
            Error::Constant {
                output: Some("co".to_owned()),
                value: false,
                simplified: false,
            },
            "output co is always 0: nothing to fabricate",
            needs_input,
        ),
        (
            wire(None, false, false),
            "output is just input a: nothing to fabricate",
            shell,
        ),
        // `(a)`: quoted, but its output has no name to print.
        (
            wire(None, false, true),
            "output is just input a: nothing to fabricate",
            "an output needs at least one gate; use a formula with a gate, e.g. 'a & b'",
        ),
        (
            wire(Some("co"), false, true),
            "output co is just input a: nothing to fabricate",
            "an output needs at least one gate; use a formula with a gate, e.g. 'a & b'",
        ),
        (
            wire(None, true, true),
            "output is just input a: nothing to fabricate",
            "it simplifies to input a; use a formula with a gate, e.g. 'a & b'",
        ),
    ];
    for (e, line, hint) in cases {
        assert_eq!(e.to_string(), line);
        assert_eq!(e.hint().as_deref(), Some(hint), "{line}");
        assert_eq!(e.exit_code(), 1, "{line}");
    }
}

/// The checkers' errors are tapeout's bugs, so they exit 2 and give
/// no hint. The first line names the check and what it found: DRC's
/// count and first violation (singular for one, and a true sentence even
/// for an empty list), LVS's own line after `LVS `.
#[test]
fn checker_errors_exit_2_without_hint() {
    use crate::drc::Rule;
    let v = |rule, x, y, detail: &str| Violation {
        rule,
        x,
        y,
        detail: detail.to_owned(),
    };
    let short = v(Rule::Short, 2, 0, "one piece of metal touches nets a and b");
    let open = v(Rule::Open, 7, 5, "net a is broken into separate pieces");
    let lead = "tapeout rejected its own layout:";
    let cases = [
        (
            Error::Drc(vec![short.clone(), open]),
            format!(
                "{lead} DRC found 2 violations; first: SHORT at x=2 y=0: \
                     one piece of metal touches nets a and b"
            ),
        ),
        (
            Error::Drc(vec![short]),
            format!(
                "{lead} DRC found 1 violation: SHORT at x=2 y=0: \
                     one piece of metal touches nets a and b"
            ),
        ),
        (Error::Drc(vec![]), format!("{lead} DRC found 0 violations")),
        (
            Error::Lvs("functional: output out is 0 at a=1 b=0 c=1, should be 1".into()),
            format!("{lead} LVS functional: output out is 0 at a=1 b=0 c=1, should be 1"),
        ),
    ];
    for (e, line) in cases {
        assert_eq!(e.to_string(), line);
        assert_eq!(e.hint(), None, "{line}");
        assert_eq!(e.exit_code(), 2, "{line}");
    }
}

/// A `Parse` error prints its message as is (the parser already placed
/// the column the message points at) and hands back its own hint.
#[test]
fn parse_error_prints_its_message_and_hint() {
    let e = Error::Parse {
        col: 4,
        msg: "expected operand at column 4".to_owned(),
        hint: Some("'&' needs a signal on each side, e.g. 'a & b'".to_owned()),
    };
    assert_eq!(e.to_string(), "expected operand at column 4");
    assert_eq!(
        e.hint().as_deref(),
        Some("'&' needs a signal on each side, e.g. 'a & b'")
    );
}

/// Every parse-time error is the user's to fix, so each exits 1.
#[test]
fn parse_time_errors_exit_1() {
    let all = [
        Error::Parse {
            col: 1,
            msg: String::new(),
            hint: None,
        },
        Error::TooLong { len: 257 },
        Error::TooDeep,
        Error::IdentTooLong { col: 1, len: 9 },
        Error::TooManyInputs { names: Vec::new() },
        Error::NameClash {
            name: "a".to_owned(),
            default_output: false,
            col: Some(1),
        },
    ];
    for e in all {
        assert_eq!(e.exit_code(), 1, "{e:?}");
    }
}

/// Both edges of every range in `shown_as_itself`, from both sides: the
/// first and last code point inside, and the one just outside. Moving
/// any edge by one fails here. The re-check after H50 moved each edge in
/// turn and 13 of 20 passed the whole suite, among them U+200F (a
/// right-to-left mark), U+036F and U+0489 (combining marks) and U+202F (a
/// narrow no-break space). U+00AD sits between two ranges, outside both.
#[test]
fn shown_as_itself_pins_every_edge() {
    let inside = [
        0xa1, 0xac, 0xae, 0x24f, 0x370, 0x482, 0x48a, 0x4ff, 0x2010, 0x2027, 0x2030, 0x205e,
        0x2190, 0x23ff, 0x2500, 0x27bf, 0xff01, 0xff5e, 0x1f300, 0x1faff,
    ];
    let outside = [
        0xa0, 0xad, 0x250, 0x36f, 0x483, 0x489, 0x500, 0x200f, 0x2028, 0x202f, 0x205f, 0x218f,
        0x2400, 0x24ff, 0x27c0, 0xff00, 0xff5f, 0x1f2ff, 0x1fb00,
    ];
    for (codes, shown) in [(&inside[..], true), (&outside[..], false)] {
        for &code in codes {
            let c = char::from_u32(code).unwrap();
            assert_eq!(shown_as_itself(c), shown, "U+{code:04X}");
        }
    }
}

/// The rule for characters in messages: printable ASCII in single
/// quotes, `'` itself in double quotes, a character from a safe block in
/// quotes with its code point, and anything else as its code point
/// alone, so the quoted character in a message can't clear the screen,
/// flip the text direction or stick to the quote before it.
#[test]
fn quote_char_follows_its_rule() {
    let cases = [
        ('A', "'A'"),
        ('\'', "\"'\""),
        ('é', "'é' (U+00E9)"),
        ('😀', "'😀' (U+1F600)"),
        ('\u{430}', "'\u{430}' (U+0430)"),
        ('\u{1b}', "U+001B"),
        ('\0', "U+0000"),
        ('\u{7f}', "U+007F"),
        ('\u{85}', "U+0085"),
        ('\u{b}', "U+000B"),
        ('\u{3000}', "U+3000"),
        ('\u{200b}', "U+200B"),
        ('\u{202e}', "U+202E"),
        ('\u{feff}', "U+FEFF"),
        ('\u{61c}', "U+061C"),
        ('\u{e0041}', "U+E0041"),
        // What the blacklist this replaced let through: combining marks
        // outside its blocks (Arabic, Cyrillic), a spacing mark
        // (Devanagari), and right-to-left letters (Hebrew, Arabic).
        ('\u{64f}', "U+064F"),
        ('\u{483}', "U+0483"),
        ('\u{93e}', "U+093E"),
        ('\u{5d0}', "U+05D0"),
        ('\u{628}', "U+0628"),
        // The edges of the safe ranges, from both sides.
        ('\u{a0}', "U+00A0"),
        ('\u{a1}', "'\u{a1}' (U+00A1)"),
        ('\u{ad}', "U+00AD"),
        ('\u{24f}', "'\u{24f}' (U+024F)"),
        ('\u{250}', "U+0250"),
        ('\u{48a}', "'\u{48a}' (U+048A)"),
        ('\u{2028}', "U+2028"),
        ('\u{1faff}', "'\u{1faff}' (U+1FAFF)"),
        ('\u{1fb00}', "U+1FB00"),
    ];
    for (c, quoted) in cases {
        assert_eq!(quote_char(c), quoted, "{:?}", c);
    }
}

/// Each `--break` kind with no site gets its own hint: a formula that
/// has a site, or the command that shows one.
#[test]
fn break_hints_per_kind() {
    let hint = |kind| Error::BreakNotApplicable { kind }.hint();
    assert_eq!(
        hint(Kind::Swap).unwrap(),
        "use a formula with & | or ^ over two inputs, e.g. 'a & b'"
    );
    assert_eq!(
        hint(Kind::Short).unwrap(),
        "use a formula with two inputs, e.g. 'a & b'"
    );
    assert_eq!(hint(Kind::Open).unwrap(), "tapeout '(a&b)|~c' --break open");
    assert_eq!(
        hint(Kind::Stuck).unwrap(),
        "tapeout '(a&b)|~c' --break stuck"
    );
}

/// The `--break` and `verify` lines no other test reaches word for word:
/// "no site" for `open` and `stuck`, a lost site, and a failed `verify`,
/// which the book quotes.
#[test]
fn break_and_verify_texts_word_for_word() {
    let cases = [
        (
            Error::BreakNotApplicable { kind: Kind::Open },
            "--break open: no wire long enough to cut",
        ),
        (
            Error::BreakNotApplicable { kind: Kind::Stuck },
            "--break stuck: no stuck wire here can change an output",
        ),
        (
            Error::BreakSiteLost { kind: Kind::Swap },
            "--break swap found a place to plant the fault, then lost track of it in the layout",
        ),
        (
            Error::VerifyFailed { count: 20, seed: 7 },
            "verify failed; the 'failed:' line above says where",
        ),
    ];
    for (e, text) in cases {
        assert_eq!(e.to_string(), text);
    }
}
