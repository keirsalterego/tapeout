//! Unit tests for `main.rs`. I keep them out of that file so it reads as
//! the command line alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;

/// An argument that isn't valid UTF-8 on this OS: a stray `0xFF` byte on
/// Unix, a lone UTF-16 surrogate on Windows.
fn not_utf8() -> OsString {
    #[cfg(unix)]
    let bad = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(b"\xff").to_owned()
    };
    #[cfg(windows)]
    let bad = {
        use std::os::windows::ffi::OsStringExt;
        OsString::from_wide(&[0xD800])
    };
    bad
}

/// Turns string literals into the `OsString`s `parse_args` takes.
fn os(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

/// Runs `report` into a buffer and returns its exit code and text.
fn reported(err: &Error, formula: Option<&str>) -> (i32, String) {
    let mut buf = Vec::new();
    let code = report(err, formula, &mut buf);
    (code, String::from_utf8(buf).unwrap())
}

/// The smoke job in `release.yml` matches the prefix `tapeout 0.1.4 (`,
/// so this pins the exact shape it relies on.
#[test]
fn version_line_shape() {
    let line = version_line();
    assert!(line.starts_with("tapeout 0.1.4 ("), "{line}");
    assert!(line.ends_with(')'), "{line}");
}

/// A name clash points at the output's name with a caret, like a syntax
/// error, so in a long formula with several outputs it's clear which.
#[test]
fn name_clash_has_a_caret() {
    let f = "p = a; y = y";
    let (code, text) = reported(&tapeout::run(f).unwrap_err(), Some(f));
    assert_eq!(code, 1);
    assert!(text.contains("\np = a; y = y\n       ^\n"), "{text}");
}

/// A flag after `--` or inside the quotes stays formula text, but the
/// hint for its `-` says where flags go; a `-` that isn't a flag keeps
/// the parser's NOT hint, and the message and column never change.
#[test]
fn flag_in_formula_gets_the_flag_hint() {
    let flag_hint = |w: &str| format!("'{w}' is a flag: put it outside the formula's quotes");
    for (formula, col, word) in [
        ("(a&b)|~c --break short", 10, "--break"),
        ("a&b --help", 5, "--help"),
        ("a&b -V", 5, "-V"),
        ("a --break=open", 3, "--break=open"),
    ] {
        let e = flag_in_formula(tapeout::run(formula).unwrap_err(), formula, false);
        let Error::Parse { col: c, hint, .. } = e else {
            panic!("{formula}: {e:?}")
        };
        assert_eq!((c, hint), (col, Some(flag_hint(word))), "{formula}");
    }
    let not = tapeout::run("a & -b").unwrap_err();
    assert_eq!(flag_in_formula(not.clone(), "a & -b", false), not);
    // After a `--` the hint says to move the flag before it too.
    let e = flag_in_formula(tapeout::run("a&b --help").unwrap_err(), "a&b --help", true);
    assert_eq!(
        e.hint().as_deref(),
        Some("'--help' is a flag: put it before -- and outside the quotes")
    );
    // The longest flag word, after a `--`, still fits 80 columns.
    let long = "(a&b)|~c --break=stuck";
    let e = flag_in_formula(tapeout::run(long).unwrap_err(), long, true);
    let hint = "'--break=stuck' is a flag: put it before -- and outside the quotes";
    assert_hint(&e, Some(long), hint);
}

/// The precedence rules, the ones `tests/cli.rs` doesn't spawn a process
/// for: help beats version and every bad argument, but only before `--`;
/// only the first `--` is special; no arguments at all is the bare usage,
/// while flags with no formula say so and get a hint; an empty argument
/// is an (empty) formula.
#[test]
fn flag_precedence() {
    let run = |f: &str, no_color, dashes| {
        Ok(Cmd::Run {
            formula: f.to_owned(),
            no_color,
            brk: None,
            dashes,
        })
    };
    assert_eq!(parse_args(&os(&["--frobnicate", "-h"])), Ok(Cmd::Help));
    assert_eq!(parse_args(&os(&["-V", "--help"])), Ok(Cmd::Help));
    assert_eq!(parse_args(&[not_utf8(), "-h".into()]), Ok(Cmd::Help));
    assert_eq!(parse_args(&os(&["--version", "-x"])), Ok(Cmd::Version));
    assert_eq!(parse_args(&os(&["--", "-h"])), run("-h", false, true));
    assert_eq!(parse_args(&os(&["--", "-V"])), run("-V", false, true));
    // `help` and `version` alone are the flags; anywhere else, formulas.
    assert_eq!(parse_args(&os(&["help"])), Ok(Cmd::Help));
    assert_eq!(parse_args(&os(&["version"])), Ok(Cmd::Version));
    assert_eq!(parse_args(&os(&["--", "help"])), run("help", false, true));
    assert_eq!(parse_args(&os(&["help", "a"])), run("help a", false, false));
    assert_eq!(
        parse_args(&os(&["version", "a"])),
        run("version a", false, false)
    );
    assert_eq!(
        parse_args(&os(&["a", "--no-color", "--", "--no-color", "b"])),
        run("a --no-color b", true, true)
    );
    assert_eq!(
        parse_args(&os(&["--", "--", "a"])),
        run("-- a", false, true)
    );
    assert_eq!(parse_args(&os(&[""])), run("", false, false));
    assert!(matches!(
        parse_args(&[]),
        Err(Error::Usage { hint: None, .. })
    ));
    // Flags with no formula get the whole usage text after the message,
    // not just its first line, and the hint.
    let flag_sets = [
        &["--no-color"][..],
        &["--"],
        &["--no-color", "--"],
        &["--break", "short"],
    ];
    for flags_only in flag_sets {
        let Err(Error::Usage { msg, hint }) = parse_args(&os(flags_only)) else {
            panic!("{flags_only:?}")
        };
        assert_eq!(msg, format!("no formula given\n{USAGE}"), "{flags_only:?}");
        assert!(hint.is_some(), "{flags_only:?}");
    }
}

/// A formula for most of the hints the library can raise, as (formula,
    /// hint) pairs. The rest of the notation hints (`¬ ∨ ⊕ ⊻`, the operator
    /// words, the reserved names, a digit-first name) are pinned by
    /// `notation_hints` and its neighbours in `parse.rs`, and the `verify`
    /// hint by `tests/cli.rs`. The two that need long inputs are built in
    /// [`formula_hints`].
    // One row per line reads as the table it is; rustfmt would split every
    // long row over four lines.
    #[rustfmt::skip]
    const FORMULA_HINTS: [(&str, &str); 53] = [
        ("", "type a formula, e.g. tapeout '(a&b)|~c'"),
        ("a &", "'&' needs a signal on each side, e.g. 'a & b'"),
        ("a |", "'|' needs a signal on each side, e.g. 'a | b'"),
        ("a ^", "'^' needs a signal on each side, e.g. 'a ^ b'"),
        ("~", "'~' needs a signal after it, e.g. '~a'"),
        ("y =", "put a formula after '=', e.g. 'y = a & b'"),
        ("(a & b", "add the missing ')', e.g. '(a & b)'"),
        ("a)", "remove it, or add the matching '(' before it"),
        ("a b", "join signals with & | or ^, e.g. 'a & b'"),
        ("y = a = b", "write one 'name = formula' per output"),
        ("A & b", "names are lowercase: a-z, then a-z 0-9 _ (max 8 chars)"),
        ("a + b", "'+' is not an operator here: use | for OR"),
        ("a * b", "'*' is not an operator here: use & for AND"),
        ("a'", "use ~a for NOT"),
        ("'a&b'", "your shell kept these quotes; in cmd use \"...\""),
        ("\"a&b\"", "your shell kept these quotes; quote the formula only once"),
        // Only a leading `"` is a quoting mistake; one later is just a bad
        // character.
        ("a & \"b\"", "formulas use a-z 0-9 _ ~ ! & ^ | ( ) = ; and spaces"),
        ("a - b", "'-' is not an operator here: for NOT write ~a"),
        (")a", "remove it, or add the matching '(' before it"),
        ("=a", "write 'name = formula', e.g. 'y = a & b'"),
        ("a & 0", "it simplifies to always 0; use one whose output can change, e.g. 'a & b'"),
        ("p=a&b; q=a|b; r=a", "an output needs at least one gate; use a formula with a gate, e.g. 'a & b'"),
        ("y = a&b; z = y|c", "rename the output; an output can't be an input or feed another output"),
        ("‘a & b’", "that is a typographic quote from a document; type a plain ' instead"),
        ("“a & b”", "that is a typographic quote from a document; type a plain ' instead"),
        ("a\u{a0}& b", "retype the spaces; copy-paste brought in a non-breaking space"),
        ("a & é", "names use the plain letters a-z: retype this one"),
        ("a & 😀", "formulas use a-z 0-9 _ ~ ! & ^ | ( ) = ; and spaces"),
        ("a & false", "write 0 for false"),
        ("not a", "'not' is a name here: for NOT write ~, e.g. '~a'"),
        ("y=a&b z=a|b", "separate outputs with ;, e.g. 's = a^b; co = a&b'"),
        ("a ∧ b", "'∧' is AND in logic notation: write &"),
        ("a -> b", "there's no implication operator: for a -> b write ~a | b"),
        ("a <-> b", "there's no equivalence operator: for a <-> b write ~(a ^ b)"),
        ("a & 10", "the constants are the single digits 0 and 1"),
        ("a ^ 0x1", "the constants are the single digits 0 and 1; there's no hex"),
        ("abcdefghi & b", "use a shorter name, e.g. 'a1'"),
        ("a&b&c&d&e", "4 inputs keep every proof exhaustive (2^4 = 16 rows); see \"Why the limits\""),
        ("a = a & b", "rename the output; an output can't be an input or feed another output"),
        ("out & a", "name the output, e.g. 'y = out & a'"),
        ("a&b|c&d|a&c|b&d|a&d|b&c|a^d", "drop a term (repeats count too); majority 'a&b | a&c | b&c' is 6 gates"),
        ("a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a", "drop a term (repeats count too); majority 'a&b | a&c | b&c' is 6 gates"),
        ("1", "give it at least one input, e.g. 'a & b'"),
        ("s = a^b; co = 0", "give it at least one input, e.g. 'a & b'"),
        ("a", "if you typed & | ( ) unquoted, the shell ate them: tapeout '(a&b)|~c'"),
        ("~~a", "it simplifies to input a; use a formula with a gate, e.g. 'a & b'"),
        // The longest name keeps the hint inside 80 columns.
        ("~~input_bb", "it simplifies to input input_bb; use a formula with a gate, e.g. 'a & b'"),
        ("s = a^b; a&b", "write 'name = formula' for each, e.g. 's = a^b; co = a&b'"),
        ("s = a; s = b", "give each output its own name"),
        ("a && b", "'&&' is not an operator here: use a single & for AND"),
        ("a || b", "'||' is not an operator here: use a single | for OR"),
        ("a == b", "'==' is not an operator here: for equal write ~(a ^ b)"),
        ("a != b", "'!=' is not an operator here: for not-equal write a ^ b"),
    ];

/// [`FORMULA_HINTS`] plus the length and depth errors, whose inputs are
/// too long to write out: 300 bytes, and 33 nested parentheses.
fn formula_hints() -> Vec<(String, &'static str)> {
    let mut all: Vec<_> = FORMULA_HINTS
        .iter()
        .map(|&(f, h)| (f.to_owned(), h))
        .collect();
    all.push((
        "a|".repeat(150),
        "4 inputs and 15 gates fit: shorten names, drop spaces or repeated terms",
    ));
    all.push((
        format!("{}a{}", "(".repeat(33), ")".repeat(33)),
        "remove redundant ( ) or ~~ pairs",
    ));
    all
}

/// Reports `err` and checks that it exits 1 with `hint` as its last line.
fn assert_hint(err: &Error, formula: Option<&str>, hint: &str) {
    let (code, text) = reported(err, formula);
    assert_eq!(code, 1, "{text}");
    assert!(text.ends_with(&format!("\nhint: {hint}\n")), "{text}");
    // Every line, the hint included, fits a classic 80-column terminal.
    // A pasted value is echoed cut to 20 characters, which is what keeps
    // even the longest of these lines inside it.
    assert!(text.lines().all(|l| l.chars().count() <= 80), "{text}");
}

/// The command-line errors with their hints: options and text,
/// `verify`'s arguments, and `--break`'s.
fn arg_hints() -> Vec<(Vec<OsString>, &'static str)> {
    vec![
        (os(&["--frobnicate"]), "tapeout --help lists every option"),
        (os(&["-a"]), "for NOT write ~a, e.g. tapeout '~a & b'"),
        (os(&["-(a&b)"]), "for NOT write ~a, e.g. tapeout '~a & b'"),
        (os(&["-hV"]), "tapeout --help lists every option"),
        (
            vec!["verify".into(), not_utf8()],
            "a count and a seed are plain digits, e.g. tapeout verify 500 --seed 0x5EED",
        ),
        (os(&["--no-color=1", "a&b"]), "use --no-color"),
        (
            os(&["--break", "short"]),
            "add one, e.g. tapeout '(a&b)|~c' --break short",
        ),
        (
            vec![not_utf8()],
            "formulas are ASCII: a-z 0-9 _ ~ ! & ^ | ( ) = ;",
        ),
        (os(&["verify", "abc"]), "tapeout verify 500"),
        (os(&["verify", "+5"]), "tapeout verify 500"),
        (
            os(&["verify", "--seed", "+7"]),
            "tapeout verify 500 --seed 0x5EED",
        ),
        (
            os(&["verify", "--seed", "0x+FF"]),
            "tapeout verify 500 --seed 0x5EED",
        ),
        (
            os(&["verify", "--seed", "1", "--seed", "2"]),
            "tapeout verify 500 --seed 0x5EED",
        ),
        (os(&["verify", "0"]), "tapeout verify 500"),
        (os(&["verify", "100001"]), "tapeout verify 500"),
        (
            os(&["verify", "--seed", "zz"]),
            "tapeout verify 500 --seed 0x5EED",
        ),
        (
            os(&["verify", "--seed"]),
            "tapeout verify 500 --seed 0x5EED",
        ),
        (
            os(&["verify", "--seed", "18446744073709551616"]),
            "tapeout verify 500 --seed 0x5EED",
        ),
        (
            os(&["verify", "5", "x"]),
            "tapeout verify 500 --seed 0x5EED",
        ),
        (os(&["a&b", "--break"]), "tapeout '(a&b)|~c' --break short"),
        (
            os(&["a&b", "--break=frob"]),
            "tapeout '(a&b)|~c' --break short",
        ),
        (
            os(&["a&b", "--break", "short", "--break", "open"]),
            "plant one fault per run, e.g. tapeout '(a&b)|~c' --break short",
        ),
    ]
}

/// Every exit-1 error in the tables below prints its exact hint as its
/// last line, through the real code path: the library for formula
/// errors, `parse_args` for command-line ones, `plant` for a `--break`
/// with no site. A write failure is checked to get its hint like the
/// rest; the bare usage is the one exit 1 checked to have none.
#[test]
fn every_user_error_has_hint() {
    for (f, hint) in formula_hints() {
        assert_hint(&tapeout::run(&f).expect_err(&f), Some(&f), hint);
    }
    for (a, hint) in arg_hints() {
        assert_hint(&parse_args(&a).expect_err("a usage error"), None, hint);
    }
    // `--seed` is in the help text, so outside `verify` it isn't unknown
    // so much as misplaced.
    let seed = parse_args(&os(&["a&b", "--seed", "3"])).expect_err("--seed");
    assert_hint(
        &seed,
        None,
        "--seed goes with verify: tapeout verify 100 --seed 7",
    );
    // Without `--break` the example doesn't add one; a bad byte after
    // `--break` gets the kinds' example, not the formula alphabet.
    let bare = parse_args(&os(&["--no-color"])).expect_err("no formula");
    assert_hint(&bare, None, "add one, e.g. tapeout '(a&b)|~c'");
    let kind = parse_args(&["a&b".into(), "--break".into(), not_utf8()]).expect_err("kind");
    assert_hint(&kind, None, "tapeout '(a&b)|~c' --break short");
    // A formula with nowhere to plant the fault.
    for (f, kind, hint) in [
        (
            "~a",
            Kind::Swap,
            "use a formula with & | or ^ over two inputs, e.g. 'a & b'",
        ),
        (
            "~a",
            Kind::Short,
            "use a formula with two inputs, e.g. 'a & b'",
        ),
    ] {
        assert_hint(&tapeout::plant::plant(f, kind).expect_err(f), Some(f), hint);
    }
    // A failed write is exit 1 too, so it gets a hint like the rest:
    // the fix is where the output goes. The bare usage is the one exit 1
    // without a hint, because it prints the usage itself.
    assert_hint(
        &Error::Io("disk full".to_owned()),
        None,
        "check the disk, or the file or pipe the output goes to",
    );
    let (code, text) = reported(&parse_args(&[]).unwrap_err(), None);
    assert_eq!(code, 1);
    assert!(!text.contains("hint:"), "{text}");
}

/// The exit codes, through `report`: the user errors exit 1 (the user's
/// input or the user's disk), and tapeout's own failures exit 2 (the two
/// checkers', and `--break`'s lost site and uncaught fault). The table
/// is a sample: synthesis's errors and `VerifyFailed` are checked where
/// they're built, and `exit_code`'s match, with no `_` arm, makes every
/// new variant choose its code.
#[test]
fn report_exit_codes() {
    let s = String::from;
    #[rustfmt::skip]
        let table = [
            (Error::Drc(vec![]), 2),
            (Error::Lvs(s("structural: cell 0 (ND2) pin A: expected net a, found net b")), 2),
            (Error::Parse { col: 1, msg: s("expected operand at column 1"), hint: Some(s("type a formula")) }, 1),
            (Error::TooLong { len: 300 }, 1),
            (Error::TooDeep, 1),
            (Error::IdentTooLong { col: 1, len: 9 }, 1),
            (Error::TooManyInputs { names: ["a", "b", "c", "d", "e"].map(s).to_vec() }, 1),
            (Error::NameClash { name: s("a"), default_output: false, col: Some(1) }, 1),
            (Error::Usage { msg: s(USAGE), hint: None }, 1),
            (Error::Usage { msg: s("--no-color takes no value"), hint: Some(s("use --no-color")) }, 1),
            (Error::Io(s("No space left on device (os error 28)")), 1),
            (Error::BreakNotApplicable { kind: Kind::Short }, 1),
            (Error::BreakSiteLost { kind: Kind::Open }, 2),
            (Error::BreakNotCaught { kind: Kind::Swap }, 2),
        ];
    for (e, code) in &table {
        assert_eq!(reported(e, Some("a")).0, *code, "{e:?}");
    }
}

/// The exit-2 block for `Drc` and `Lvs`, line for line: the
/// error line, the "bug in tapeout" line, the repro line, the report
/// link, and exit code 2. For a formula outside the safe set (`a'b`,
/// whose quote would end the shell quoting early) the repro line is left
/// out and the other three stay.
#[test]
fn report_exit_2_has_repro_line() {
    use tapeout::drc::{Rule, Violation};
    let violation = |rule, x, y, detail: &str| Violation {
        rule,
        x,
        y,
        detail: detail.to_owned(),
    };
    let drc = Error::Drc(vec![
        violation(Rule::Short, 2, 0, "one piece of metal touches nets a and b"),
        violation(Rule::Open, 7, 5, "net a is broken into separate pieces"),
    ]);
    let lvs = Error::Lvs("structural: cell 0 (ND2) pin A: expected net a, found net b".into());
    let build = format!(
        "(tapeout 0.1.4 {} {}-{})",
        commit(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    for (err, found) in [
        (
            drc,
            "DRC found 2 violations; first: SHORT at x=2 y=0: \
                 one piece of metal touches nets a and b",
        ),
        (
            lvs,
            "LVS structural: cell 0 (ND2) pin A: expected net a, found net b",
        ),
    ] {
        let head = format!(
            "error: tapeout rejected its own layout: {found}\n  \
                 this is a bug in tapeout, not in your formula; no layout was accepted\n"
        );
        let report = "  report: https://github.com/keirsalterego/tapeout/issues/new\n";
        let repro = format!("  repro: tapeout '(a&b)|~c'   {build}\n");
        assert_eq!(
            reported(&err, Some("(a&b)|~c")),
            (2, format!("{head}{repro}{report}"))
        );
        assert_eq!(reported(&err, Some("a'b")), (2, format!("{head}{report}")));
    }
}

/// The panic hook's block, line for line: the crash line,
/// where it happened, the repro line for a safe formula, the report
/// link. A formula outside the safe set, or none at all, drops only the
/// repro line, and a multi-line panic message stays on its one line.
#[test]
fn internal_error_lines_format() {
    let build = format!(
        "(tapeout 0.1.4 {} {}-{})",
        commit(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    assert_eq!(
        internal_error_lines("src/route.rs:123", "index out of bounds", Some("(a&b)|~c")),
        format!(
            "internal error: tapeout crashed (a bug in tapeout, not in your formula)\n  \
                 at src/route.rs:123: index out of bounds\n  \
                 repro: tapeout '(a&b)|~c'   {build}\n  \
                 report: https://github.com/keirsalterego/tapeout/issues/new\n"
        )
    );
    assert!(
        internal_error_lines("x.rs:1", "m", Some("s = a_1;\tco = !b"))
            .contains("  repro: tapeout 's = a_1;\tco = !b'   (")
    );
    for unsafe_formula in [
        Some("a' ; rm -rf ~ '"),
        Some("A & b"),
        Some("$(x)"),
        Some("a\nb"),
        None,
    ] {
        let block = internal_error_lines("src/main.rs:1", "two\nlines", unsafe_formula);
        assert_eq!(
            block,
            "internal error: tapeout crashed (a bug in tapeout, not in your formula)\n  \
                 at src/main.rs:1: two?lines\n  \
                 report: https://github.com/keirsalterego/tapeout/issues/new\n",
            "{unsafe_formula:?}"
        );
    }
}

/// The colour rule over every combination of its six inputs
/// (2^5 switches times three `TERM` values: unset, `dumb`, a real
/// terminal). Exactly seven of the 96 turn colour on, all with a TTY, no
/// `NO_COLOR` and no flag; I list them by hand rather than restating the
/// rule, so the test is the truth table itself.
#[test]
fn color_enabled_truth_table() {
    let mut on = Vec::new();
    for bits in 0..32_u8 {
        let [tty, no_color, flag, wt, windows] = [0, 1, 2, 3, 4].map(|i| (bits >> i) & 1 == 1);
        for term in [None, Some("dumb"), Some("xterm-256color")] {
            if color_enabled(tty, no_color, flag, term, wt, windows) {
                on.push((term, wt, windows));
            }
            // The four conditions with no exception: any one of them
            // alone turns colour off.
            if !tty || no_color || flag || term == Some("dumb") {
                assert!(!color_enabled(tty, no_color, flag, term, wt, windows));
            }
        }
    }
    let xterm = Some("xterm-256color");
    assert_eq!(
        on,
        [
            // Not Windows: colour whatever WT_SESSION says.
            (None, false, false),
            (xterm, false, false),
            (None, true, false),
            (xterm, true, false),
            // Windows: TERM or WT_SESSION is needed; with neither (the
            // classic console), it stays off.
            (xterm, false, true),
            (None, true, true),
            (xterm, true, true),
        ]
    );
}

/// `printable` keeps printable ASCII, a space through `~`, and turns
/// every other character into one `?`: the C0, DEL and C1 controls, the
/// invisible ones (a no-break space, a right-to-left override, a
/// zero-width space), the combining marks the H48 review found echoing
/// raw (Arabic U+064F, Cyrillic U+0483), right-to-left letters, and the
/// visible but wide or non-ASCII ones (é, an emoji, typographic quotes).
#[test]
fn printable_keeps_only_printable_ascii() {
    assert_eq!(
        printable("a\tb\rc\nd\0e\u{1b}f\u{7f}g\u{80}h\u{9f}i"),
        "a?b?c?d?e?f?g?h?i"
    );
    assert_eq!(printable("é\u{a0}😀‘’ \u{a1}"), "????? ?");
    assert_eq!(printable("a\u{202e}b\u{200b}c"), "a?b?c");
    assert_eq!(printable("a\u{64f}b\u{483}c\u{5d0}d"), "a?b?c?d");
    assert_eq!(printable(" !az~{}"), " !az~{}");
}

/// A value up to [`ECHO_MAX`] characters is echoed whole; past that,
/// cut at a character boundary (an `é` costs one, not two, and echoes as
/// one `?`) with `...`.
#[test]
fn echoed_cuts_long_values() {
    let full = "é".repeat(ECHO_MAX);
    let shown = "?".repeat(ECHO_MAX);
    assert_eq!(echoed(&full), shown);
    assert_eq!(echoed(&format!("{full}x")), format!("{shown}..."));
    assert_eq!(echoed("a\tb"), "a?b");
    let huge = "x".repeat(100_000);
    let err = parse_args(&[OsString::from("a&b"), "--break".into(), (&huge).into()]);
    let Err(Error::Usage { msg, .. }) = err else {
        panic!("{err:?}")
    };
    assert_eq!(
        msg,
        format!(
            "--break takes short, open, swap or stuck, got '{}...'",
            &huge[..ECHO_MAX]
        )
    );
    // The same cut for `verify`'s seed and count.
    let digits = "9".repeat(100_000);
    for args in [
        ["verify", "--seed", &huge],
        ["verify", "--seed", &digits],
        ["verify", &digits, "1"],
    ] {
        let err = parse_args(&os(&args));
        let Err(Error::Usage { msg, .. }) = err else {
            panic!("{err:?}")
        };
        // `error: ` goes in front when it prints; the line still fits 80.
        assert!(msg.len() + 7 <= 80 && msg.contains("..."), "{msg}");
    }
}

/// `verify` reads its count and seed in any order, in both seed
/// spellings, and is a command only as the first word; the help quotes
/// the real default count.
#[test]
fn verify_arguments() {
    let cmd = |a: &[&str]| parse_args(&os(a)).unwrap();
    assert_eq!(
        cmd(&["verify"]),
        Cmd::Verify {
            count: DEFAULT_N,
            seed: SEED
        }
    );
    assert_eq!(
        cmd(&["verify", "--seed", "0x10", "7", "--no-color"]),
        Cmd::Verify { count: 7, seed: 16 }
    );
    assert_eq!(
        cmd(&["verify", "--seed=9"]),
        Cmd::Verify {
            count: DEFAULT_N,
            seed: 9
        }
    );
    assert!(matches!(cmd(&["--", "verify"]), Cmd::Run { .. }));
    assert!(matches!(cmd(&["a", "verify"]), Cmd::Run { .. }));
    assert!(HELP.contains(&format!("(default {DEFAULT_N}, ")));
}

/// The `verify` progress line: one per interval, each starting with `\r`
/// so it overwrites the last, then spaces over the longest one and a
/// last `\r`, so the report starts on a clean line. Nothing at all when
/// the interval is 0 (stderr isn't a terminal) or longer than the run.
#[test]
fn verify_progress_draws_then_blanks() {
    let mut err = Vec::new();
    let v = verify_drawing(3, 1, 1, &mut err);
    assert!(v.failure.is_none());
    assert_eq!(
        String::from_utf8(err).unwrap(),
        format!(
            "\rverify  1 of 3 designs\rverify  2 of 3 designs\
                 \rverify  3 of 3 designs\r{}\r",
            " ".repeat("verify  3 of 3 designs".len())
        )
    );
    for every in [0, 4] {
        let mut err = Vec::new();
        verify_drawing(3, 1, every, &mut err);
        assert!(err.is_empty(), "every {every}");
    }
}

/// The two failures sound checkers never produce, a `verify` design
/// that fails a check and a `--break` fault nothing catches, still get
/// exit 2 and a bug block whose repro reruns exactly that command, even
/// when stdout failed as well.
#[test]
fn unreachable_failures_still_report() {
    let mut v = verify::verify(1, 1);
    v.failure = Some(tapeout::verify::Failure::Check {
        draw: 0,
        formula: "a&b".to_owned(),
        check: 2,
    });
    let mut err = Vec::new();
    assert_eq!(verify_exit(&v, 0, &mut err), 2);
    let text = String::from_utf8(err).unwrap();
    assert!(
        text.contains("  repro: tapeout verify 1 --seed 0x1   ("),
        "{text}"
    );
    assert!(text.contains(&format!("\n{NOT_YOURS_VERIFY}\n")), "{text}");
    assert_eq!(verify_exit(&v, 1, &mut Vec::new()), 2);
    v.failure = None;
    assert_eq!(verify_exit(&v, 0, &mut Vec::new()), 0);

    let mut p = plant("(a&b)|~c", Kind::Short).unwrap();
    p.caught = false;
    let mut err = Vec::new();
    assert_eq!(break_exit(&p, Kind::Short, "(a&b)|~c", 0, &mut err), 2);
    let text = String::from_utf8(err).unwrap();
    assert!(
        text.starts_with("error: the planted short was not caught by any check\n"),
        "{text}"
    );
    assert!(
        text.contains("  repro: tapeout '(a&b)|~c' --break short   ("),
        "{text}"
    );
    assert!(text.contains(&format!("\n{NOT_YOURS_BREAK}\n")), "{text}");
    assert_eq!(
        break_exit(&p, Kind::Short, "(a&b)|~c", 1, &mut Vec::new()),
        2
    );
    p.caught = true;
    assert_eq!(
        break_exit(&p, Kind::Short, "(a&b)|~c", 0, &mut Vec::new()),
        0
    );
    assert_eq!(
        break_exit(&p, Kind::Short, "(a&b)|~c", 1, &mut Vec::new()),
        1
    );

    // A site found and then lost is my bug too, and its repro keeps the
    // flag: without it the command runs the normal path and passes.
    let lost = Error::BreakSiteLost { kind: Kind::Open };
    let (code, text) = reported(&lost, Some("(a&b)|~c"));
    assert_eq!(code, 2);
    assert!(
        text.contains("  repro: tapeout '(a&b)|~c' --break open   ("),
        "{text}"
    );
}

/// `NO_COLOR` counts only when it isn't empty; the build identity is
/// `dev` or a 7-character commit hash, never anything else.
#[test]
fn no_color_value_and_commit_shape() {
    assert!(non_empty(Some("1".into())));
    assert!(!non_empty(Some("".into())));
    assert!(!non_empty(None));
    let c = commit();
    assert!(
        c == "dev" || (c.len() == 7 && c.chars().all(|c| c.is_ascii_hexdigit())),
        "{c}"
    );
}
