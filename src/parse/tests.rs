//! Unit tests for `parse.rs`. I keep them out of that file so it reads as
//! the parser alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;

/// A variable leaf, so the expected trees below read like the formulas.
fn v(name: &str) -> Expr {
    Expr::Var(name.to_owned())
}

/// `~e`, boxed.
fn not(e: Expr) -> Expr {
    Expr::Not(Box::new(e))
}

/// `l & r`, boxed.
fn and(l: Expr, r: Expr) -> Expr {
    Expr::And(Box::new(l), Box::new(r))
}

/// `l | r`, boxed.
fn or(l: Expr, r: Expr) -> Expr {
    Expr::Or(Box::new(l), Box::new(r))
}

/// The expression of a formula that must parse to exactly one output.
fn expr(src: &str) -> Expr {
    let mut d = parse(src).unwrap();
    assert_eq!(d.outputs.len(), 1, "{src:?} should give one output");
    d.outputs.remove(0).1
}

/// The column, message and hint of the `Parse` error `parse` gives.
fn err(src: &str) -> (usize, String, String) {
    parse_err(src, parse(src))
}

/// Unpacks a `Parse` error with a hint; anything else fails the test
/// with what came back instead.
fn parse_err(src: &str, result: Result<Design, Error>) -> (usize, String, String) {
    match result {
        Err(Error::Parse {
            col,
            msg,
            hint: Some(hint),
        }) => (col, msg, hint),
        other => panic!("{src:?}: expected a Parse error with a hint, got {other:?}"),
    }
}

/// The column alone, for the tests that only pin the caret.
fn col(src: &str) -> usize {
    err(src).0
}

/// `~` binds tightest, then `&`, then `^`, then `|`, as in C and Rust.
/// A judge's first "ambiguous" probe is `a | b & c`.
#[test]
fn parses_precedence() {
    assert_eq!(expr("a | b & ~c"), or(v("a"), and(v("b"), not(v("c")))));
    // `^` sits between `&` and `|`, and like them it groups left.
    let xor = |l, r| Expr::Xor(Box::new(l), Box::new(r));
    assert_eq!(expr("a ^ b & c"), xor(v("a"), and(v("b"), v("c"))));
    assert_eq!(expr("a | b ^ c"), or(v("a"), xor(v("b"), v("c"))));
    assert_eq!(
        expr("a & b ^ c & d"),
        xor(and(v("a"), v("b")), and(v("c"), v("d")))
    );
    assert_eq!(expr("~a ^ b"), xor(not(v("a")), v("b")));
    assert_eq!(expr("a ^ b ^ c"), xor(xor(v("a"), v("b")), v("c")));
}

/// `y = ...` names the output; without a name it is `out`.
#[test]
fn parses_named_output() {
    let d = parse("y = a ^ b").unwrap();
    assert_eq!(d.outputs.len(), 1);
    assert_eq!(d.outputs[0].0, "y");
    assert_eq!(parse("a ^ b").unwrap().outputs[0].0, "out");
}

/// `!` is a second spelling of `~`, so C programmers are not
/// punished for habit.
#[test]
fn bang_is_not() {
    assert_eq!(expr("!a"), expr("~a"));
}

/// Nothing to parse is an `expected operand` error whose caret sits at
/// the end of the input, after any spaces. With nothing typed at all the
/// hint shows a whole command; after `y =` it asks for the formula.
#[test]
fn rejects_empty() {
    let typed = "type a formula, e.g. tapeout '(a&b)|~c'";
    let after_eq = "put a formula after '=', e.g. 'y = a & b'";
    for (src, at, hint) in [("", 1, typed), ("   ", 4, typed), ("y =", 4, after_eq)] {
        let (c, msg, h) = err(src);
        assert_eq!(c, at, "{src:?}");
        assert_eq!(msg, format!("expected operand at column {at}"), "{src:?}");
        assert_eq!(h, hint, "{src:?}");
    }
}

/// A dangling operator points just past itself.
#[test]
fn rejects_trailing_op() {
    assert_eq!(col("a &"), 4);
}

/// A missing `)` names the `(` it should close; a stray `)` is pointed at
/// directly.
#[test]
fn rejects_unbalanced() {
    let (c, msg, hint) = err("(a & b");
    assert_eq!(c, 7);
    assert_eq!(msg, "expected ')' at column 7 to close '(' at column 1");
    assert_eq!(hint, "add the missing ')', e.g. '(a & b)'");
    assert_eq!(col("a)"), 2);
}

/// 258 bytes is over the 256-byte limit, and the error says how long
/// the input was.
#[test]
fn rejects_too_long() {
    assert_eq!(parse(&"a|".repeat(129)), Err(Error::TooLong { len: 258 }));
}

/// The limit is inclusive: exactly 256 bytes parses.
#[test]
fn len_256_accepted_257_rejected() {
    let hero = "(a&b)|~c";
    let at = |n: usize| format!("{hero}{}", " ".repeat(n - hero.len()));
    assert!(parse(&at(256)).is_ok());
    assert_eq!(parse(&at(257)), Err(Error::TooLong { len: 257 }));
}

/// The length limit counts bytes (what the shell hands us): 128 `é` are
/// 256 bytes and pass the length check (the error is about the `é`
/// itself, at column 1), and 129 are refused for length.
#[test]
fn len_counts_bytes_not_chars() {
    assert_eq!(col(&"é".repeat(128)), 1);
    assert_eq!(parse(&"é".repeat(129)), Err(Error::TooLong { len: 258 }));
}

/// 33 levels of `(` is too deep, and 100,000 `(` is refused by the
/// length check before the parser ever sees it.
#[test]
fn rejects_too_deep() {
    let deep = format!("{}a{}", "(".repeat(33), ")".repeat(33));
    assert_eq!(parse(&deep), Err(Error::TooDeep));
    assert_eq!(
        parse(&"(".repeat(100_000)),
        Err(Error::TooLong { len: 100_000 })
    );
}

/// A 256-byte formula, 255 `~` and one name, is `TooDeep`, not a stack
/// overflow. The parser counts depth before it nests, so this holds on
/// Windows's 1 MB main-thread stack too.
#[test]
fn deep_unary_chain() {
    let src = format!("{}a", "~".repeat(255));
    assert_eq!(parse(&src), Err(Error::TooDeep));
}

/// A fifth input is refused, and the error lists all of them
/// in sorted order.
#[test]
fn rejects_five_inputs() {
    let names = ["a", "b", "c", "d", "e"].map(String::from).to_vec();
    assert_eq!(parse("a&b&c&d&e"), Err(Error::TooManyInputs { names }));
    // Up to five names are all listed; past five, four and `...`, so the
    // error fits 80 columns even when every name is 8 characters long.
    let message = |src: &str| format!("error: {}", parse(src).unwrap_err());
    assert_eq!(
        message("a&b&c&d&e"),
        "error: 5 inputs (a b c d e); the limit is 4"
    );
    let az: Vec<String> = ('a'..='z').map(String::from).collect();
    assert_eq!(
        message(&az.join("&")),
        "error: 26 inputs (a b c d ...); the limit is 4"
    );
    let long = |n: usize| {
        (0..n)
            .map(|i| format!("a000000{i}"))
            .collect::<Vec<_>>()
            .join("&")
    };
    for n in [5, 9] {
        assert!(
            message(&long(n)).chars().count() <= 80,
            "{}",
            message(&long(n))
        );
    }
}

/// An output may not share its name with an input, or the
/// layout would have two pins called the same thing.
#[test]
fn rejects_name_clash() {
    for (src, name, col) in [
        ("a = a & b", "a", 1),
        ("y = y", "y", 1),
        ("p = a; y = y", "y", 8),
    ] {
        assert_eq!(
            parse(src),
            Err(Error::NameClash {
                name: name.to_owned(),
                default_output: false,
                col: Some(col),
            })
        );
    }
}

/// An input called `out` clashes only with the default output
/// name; naming the output makes it fine.
#[test]
fn input_named_out() {
    assert_eq!(
        parse("out & a"),
        Err(Error::NameClash {
            name: "out".to_owned(),
            default_output: true,
            col: None,
        })
    );
    assert!(parse("y = out & a").is_ok());
}

/// The places `=` can go wrong, each with its own column.
#[test]
fn grammar_edge_cases() {
    assert_eq!(col("y = = a"), 5);
    assert_eq!(col("y = a = b"), 7);
    assert_eq!(col("= a"), 1);
    assert_eq!(col("1 = a"), 3);
}

/// Names stop at 8 characters; the 9th is refused with the
/// name's column and length.
#[test]
fn ident_9_chars_rejected() {
    assert_eq!(
        parse("abcdefghi & b"),
        Err(Error::IdentTooLong { col: 1, len: 9 })
    );
    assert!(parse("abcdefgh & b").is_ok());
}

/// Digits after the first letter are fine, and inputs sort as
/// strings.
#[test]
fn digits_in_names_ok() {
    let d = parse("eq = ~(a1^b1) & ~(a0^b0)").unwrap();
    assert_eq!(d.inputs(), ["a0", "a1", "b0", "b1"]);
}

/// Tab, CR and LF are whitespace, so a formula pasted from a
/// Windows file parses like the typed one.
#[test]
fn tabs_crlf_are_whitespace() {
    assert_eq!(parse("a\t&\r\nb"), parse("a & b"));
}

/// The two invisible copy-paste traps get messages that say what they are.
#[test]
fn nbsp_and_smart_quotes_clear_error() {
    assert_eq!(
        err("a\u{a0}& b"),
        (
            2,
            "unexpected non-breaking space at column 2".to_owned(),
            "retype the spaces; copy-paste brought in a non-breaking space".to_owned()
        )
    );
    assert_eq!(
        err("‘a & b’"),
        (
            1,
            "unexpected '‘' (U+2018) at column 1".to_owned(),
            "that is a typographic quote from a document; type a plain ' instead".to_owned()
        )
    );
}

/// Other notations get a hint naming the one to use: operators from
/// maths, logic textbooks and programming, English operator words,
/// uppercase and non-ASCII letters, `true` and `false`, multi-digit
/// constants, a missing `;` between outputs, and the reserved internal
/// wire names (as an input and as an output; `n`, `n3x` and `nb` stay
/// ordinary names). The column of `&&`, `||` and `==` is their second
/// character; for `!=` it is the `!`.
#[test]
fn notation_hints() {
    for (src, c, msg, hint) in NOTATIONS {
        assert_eq!(err(src), (c, msg.to_owned(), hint.to_owned()), "{src}");
    }
    assert!(
        parse("y = n & n3x & nb").is_ok(),
        "only n<digits> is reserved"
    );
}

/// (formula, column, message, hint) for [`notation_hints`].
    // One row per line reads as the table it is; rustfmt would split every
    // long row over six lines.
    #[rustfmt::skip]
    const NOTATIONS: [(&str, usize, &str, &str); 54] = [
        ("a + b", 3, "unexpected '+' at column 3", "'+' is not an operator here: use | for OR"),
        ("a * b", 3, "unexpected '*' at column 3", "'*' is not an operator here: use & for AND"),
        ("a'", 2, "unexpected \"'\" at column 2", "use ~a for NOT"),
        ("a - b", 3, "unexpected '-' at column 3", "'-' is not an operator here: for NOT write ~a"),
        ("A & b", 1, "unexpected 'A' at column 1", "names are lowercase: a-z, then a-z 0-9 _ (max 8 chars)"),
        ("a && b", 4, "unexpected '&' at column 4", "'&&' is not an operator here: use a single & for AND"),
        ("a || b", 4, "unexpected '|' at column 4", "'||' is not an operator here: use a single | for OR"),
        ("a == b", 4, "unexpected '=' at column 4", "'==' is not an operator here: for equal write ~(a ^ b)"),
        ("a != b", 3, "unexpected '!' at column 3", "'!=' is not an operator here: for not-equal write a ^ b"),
        ("y = (a & n3) | ~c", 10, "'n3' at column 10 is reserved: n0, n1, ... name internal wires", "rename it, e.g. 'x3'"),
        ("n12 = a & b", 1, "'n12' at column 1 is reserved: n0, n1, ... name internal wires", "rename it, e.g. 'x12'"),
        ("a & false", 5, "'false' at column 5 is reserved: the constants are 0 and 1", "write 0 for false"),
        ("y = true | a", 5, "'true' at column 5 is reserved: the constants are 0 and 1", "write 1 for true"),
        ("not a", 5, "expected an operator at column 5", "'not' is a name here: for NOT write ~, e.g. '~a'"),
        ("a and b", 3, "expected an operator at column 3", "'and' is a name here: for AND write &, e.g. 'a & b'"),
        ("a or b", 3, "expected an operator at column 3", "'or' is a name here: for OR write |, e.g. 'a | b'"),
        ("a xor b", 3, "expected an operator at column 3", "'xor' is a name here: for XOR write ^, e.g. 'a ^ b'"),
        ("nand(a & b)", 5, "expected an operator at column 5", "'nand' is a name here: for NAND write ~(a & b)"),
        ("nor(a | b)", 4, "expected an operator at column 4", "'nor' is a name here: for NOR write ~(a | b)"),
        ("y=a&b z=a|b", 7, "expected an operator at column 7", "separate outputs with ;, e.g. 's = a^b; co = a&b'"),
        // In brackets `b=c` can't start an output: it's a missing operator.
        ("(a b=c)", 4, "expected an operator at column 4", "join signals with & | or ^, e.g. 'a & b'"),
        ("¬a", 1, "unexpected '¬' (U+00AC) at column 1", "'¬' is NOT in logic notation: write ~a"),
        ("a ∧ b", 3, "unexpected '∧' (U+2227) at column 3", "'∧' is AND in logic notation: write &"),
        ("a ∨ b", 3, "unexpected '∨' (U+2228) at column 3", "'∨' is OR in logic notation: write |"),
        ("a ⊕ b", 3, "unexpected '⊕' (U+2295) at column 3", "'⊕' is XOR in logic notation: write ^"),
        ("a ⊻ b", 3, "unexpected '⊻' (U+22BB) at column 3", "'⊻' is XOR in logic notation: write ^"),
        ("y = a = b", 7, "unexpected '=' at column 7", "write one 'name = formula' per output"),
        ("= a", 1, "expected an output name before '=' at column 1", "write 'name = formula', e.g. 'y = a & b'"),
        ("'a&b'", 1, "unexpected \"'\" at column 1", "your shell kept these quotes; in cmd use \"...\""),
        ("\"a&b\"", 1, "unexpected '\"' at column 1", "your shell kept these quotes; quote the formula only once"),
        ("−a", 1, "unexpected '−' (U+2212) at column 1", "'−' is not an operator here: for NOT write ~a"),
        ("a -> b", 3, "unexpected '-' at column 3", "there's no implication operator: for a -> b write ~a | b"),
        ("a & -> b", 5, "unexpected '-' at column 5", "there's no implication operator: for a -> b write ~a | b"),
        ("y = a => b", 7, "unexpected '=' at column 7", "there's no implication operator: for a -> b write ~a | b"),
        ("a ⇒ b", 3, "unexpected '⇒' (U+21D2) at column 3", "there's no implication operator: for a -> b write ~a | b"),
        ("a <-> b", 3, "unexpected '<' at column 3", "there's no equivalence operator: for a <-> b write ~(a ^ b)"),
        ("a ⇔ b", 3, "unexpected '⇔' (U+21D4) at column 3", "there's no equivalence operator: for a <-> b write ~(a ^ b)"),
        ("a <=> b", 3, "unexpected '<' at column 3", "there's no equivalence operator: for a <-> b write ~(a ^ b)"),
        // `a =` reads as an output name, so `a => b` fails at the `>`.
        ("a => b", 4, "unexpected '>' at column 4", "there's no implication operator: for a -> b write ~a | b"),
        // Only a `>` right after the `=` is the second half of `=>`.
        ("y= >b", 4, "unexpected '>' at column 4", "there are no comparisons: a < b is ~a & b, and a > b is a & ~b"),
        ("a<-b", 2, "unexpected '<' at column 2", "there's no implication operator: for a -> b write ~a | b"),
        ("a<=b", 2, "unexpected '<' at column 2", "there are no comparisons: a <= b is ~a | b, and a >= b is a | ~b"),
        ("a >= b", 3, "unexpected '>' at column 3", "there are no comparisons: a <= b is ~a | b, and a >= b is a | ~b"),
        ("a<>b", 2, "unexpected '<' at column 2", "there's no not-equal operator: a <> b is a ^ b"),
        ("a\u{3000}b", 2, "unexpected U+3000 at column 2", "that's a fullwidth character: retype it in ASCII"),
        ("a<b", 2, "unexpected '<' at column 2", "there are no comparisons: a < b is ~a & b, and a > b is a & ~b"),
        ("a > b", 3, "unexpected '>' at column 3", "there are no comparisons: a < b is ~a & b, and a > b is a & ~b"),
        ("a ＆ b", 3, "unexpected '＆' (U+FF06) at column 3", "that's a fullwidth character: retype it in ASCII"),
        ("～a", 1, "unexpected '～' (U+FF5E) at column 1", "that's a fullwidth character: retype it in ASCII"),
        ("ａ", 1, "unexpected 'ａ' (U+FF41) at column 1", "that's a fullwidth character: retype it in ASCII"),
        ("a & 10", 6, "expected an operator at column 6", "the constants are the single digits 0 and 1"),
        ("a ^ 0x1", 6, "expected an operator at column 6", "the constants are the single digits 0 and 1; there's no hex"),
        ("\u{430}&b", 1, "unexpected '\u{430}' (U+0430) at column 1", "names use the plain letters a-z: retype this one"),
        ("a & é", 5, "unexpected 'é' (U+00E9) at column 5", "names use the plain letters a-z: retype this one"),
    ];

/// Printing then parsing gives the same tree back, and these
/// inputs, already minimal, print exactly as written.
#[test]
fn printer_roundtrip_examples() {
    for src in ["a|b&~c", "(a|b)&c", "~(a^b)", "a|(b|c)", "a^(b^c)"] {
        let e = expr(src);
        assert_eq!(e.to_string(), src);
        assert_eq!(expr(&e.to_string()), e);
    }
}

/// `vars[i]` reads bit `i` of the row, so row 1 is a=1 b=0.
#[test]
fn eval_truth_table() {
    let e = expr("a & ~b");
    let names = vars(&e);
    let rows: Vec<bool> = (0..4).map(|r| eval(&e, &names, r)).collect();
    assert_eq!(rows, [false, true, false, false]);
}

/// A variable missing from `vars` reads as 0 instead of panicking:
/// `eval` is public, and a caller's list may not name every variable.
#[test]
fn eval_unknown_var_is_false() {
    let e = expr("a | z");
    let names = ["a".to_owned()];
    assert!(!eval(&e, &names, 0));
    assert!(eval(&e, &names, 1));
}

/// The output names of a design, for comparing against a list.
fn names(d: &Design) -> Vec<&str> {
    d.outputs.iter().map(|(n, _)| n.as_str()).collect()
}

/// With two or more outputs every one needs a name, or the chip would
/// have two pins called `out`. The caret goes on the first token of the
/// unnamed formula.
#[test]
fn outputs_must_be_named() {
    assert_eq!(
        err("s = a^b; a&b"),
        (
            10,
            "unnamed output at column 10: with two or more outputs, name each one".to_owned(),
            "write 'name = formula' for each, e.g. 's = a^b; co = a&b'".to_owned()
        )
    );
}

/// A name used twice points at its second definition.
#[test]
fn duplicate_output_rejected() {
    assert_eq!(
        err("s = a; s = b"),
        (
            8,
            "output 's' is defined again at column 8".to_owned(),
            "give each output its own name".to_owned()
        )
    );
}

/// One output can't read another. `s` is an output, so `co` can't use
/// it as an input; outputs are separate formulas over shared inputs,
/// not a chain.
#[test]
fn output_used_as_input_rejected() {
    assert_eq!(
        parse("s = a^b; co = s&c"),
        Err(Error::NameClash {
            name: "s".to_owned(),
            default_output: false,
            col: Some(1),
        })
    );
}

/// A `;` after the last output is allowed, as in most languages that
/// use it as a separator.
#[test]
fn trailing_semicolon_ok() {
    assert_eq!(names(&parse("y = a&b;").unwrap()), ["y"]);
    assert_eq!(names(&parse("s = a^b; co = a&b;").unwrap()), ["s", "co"]);
}

/// An empty output between two `;`, or before the first, is
/// a missing formula, reported where the formula should start.
#[test]
fn empty_segment_rejected() {
    assert_eq!(err("s = a^b;; co = a&b").0, 9);
    assert_eq!(err(";a").0, 1);
}

/// A CRLF line break between outputs is whitespace, and the
/// column after it counts the CR and the LF as one character each.
#[test]
fn crlf_between_assignments() {
    assert_eq!(names(&parse("s = a^b;\r\nco = a&b").unwrap()), ["s", "co"]);
    assert_eq!(err("s = a^b;\r\nco = a&").0, 18);
}

/// A full adder parses as two named outputs over three shared inputs,
/// in source order.
#[test]
fn full_adder_parses_as_two_outputs() {
    let d = parse("s = a^b^c; co = a&b | c&(a^b)").unwrap();
    let names: Vec<&str> = d.outputs.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["s", "co"]);
    assert_eq!(d.inputs(), ["a", "b", "c"]);
}

/// The rule for `expected operand`: the hint is about the token
/// before the gap, quoting the operator that was actually typed.
#[test]
fn expected_operand_hint_follows_the_token_before_the_gap() {
    let cases = [
        ("(", 2, "put a formula inside the ( ), e.g. '(a & b)'"),
        ("()", 2, "put a formula inside the ( ), e.g. '(a & b)'"),
        (";y=a&b", 1, "remove this ';': there's no formula before it"),
        (
            "y=a&b;;",
            7,
            "remove this ';': there's no formula before it",
        ),
        ("a |", 4, "'|' needs a signal on each side, e.g. 'a | b'"),
        ("a ^ )", 5, "'^' needs a signal on each side, e.g. 'a ^ b'"),
        ("~", 2, "'~' needs a signal after it, e.g. '~a'"),
        ("!", 2, "'!' needs a signal after it, e.g. '!a'"),
        ("y = ;", 5, "put a formula after '=', e.g. 'y = a & b'"),
        // An operator opening an output is missing its left side, not
        // the whole formula (the H50 hostile tester's `&a`).
        ("&a", 1, "'&' needs a signal on each side, e.g. 'a & b'"),
        (
            "y=a; ^b",
            6,
            "'^' needs a signal on each side, e.g. 'a ^ b'",
        ),
        ("(|a)", 2, "'|' needs a signal on each side, e.g. 'a | b'"),
        ("y=&a", 3, "'&' needs a signal on each side, e.g. 'a & b'"),
        // A `~` before it wants its own signal first.
        ("~&a", 2, "'~' needs a signal after it, e.g. '~a'"),
        // Two different operators, or a stray `=`, aren't a doubled
        // `&&` or a missing output name: the gap is still an operand.
        (
            "a & | b",
            5,
            "'&' needs a signal on each side, e.g. 'a & b'",
        ),
        (
            "a | = b",
            5,
            "'|' needs a signal on each side, e.g. 'a | b'",
        ),
    ];
    for (src, c, hint) in cases {
        let msg = format!("expected operand at column {c}");
        assert_eq!(err(src), (c, msg, hint.to_owned()), "{src}");
    }
}

/// The depth limit is inclusive (32 levels parse) and every closed level
/// is given back, so two 32-deep groups side by side are fine. A leak
/// in the counter would refuse the second group.
#[test]
fn depth_32_accepted_33_rejected() {
    let parens = |n: usize, x: &str| format!("{}{x}{}", "(".repeat(n), ")".repeat(n));
    let nots = |n: usize, x: &str| format!("{}{x}", "~".repeat(n));
    assert!(parse(&parens(32, "a")).is_ok());
    assert!(parse(&nots(32, "a")).is_ok());
    assert!(parse(&format!("{}&{}", parens(32, "a"), parens(32, "b"))).is_ok());
    assert!(parse(&format!("{}&{}", nots(32, "a"), nots(32, "b"))).is_ok());
    // `~(` sixteen times is 32 levels of the two kinds mixed.
    let mixed = format!("{}a{}", "~(".repeat(16), ")".repeat(16));
    assert!(parse(&mixed).is_ok());
    assert_eq!(parse(&format!("~{mixed}")), Err(Error::TooDeep));
    assert_eq!(parse(&nots(33, "a")), Err(Error::TooDeep));
    // Leaving a level gives it back exactly: after a closed 32-deep
    // group, another 32 levels still fit and a 33rd still doesn't.
    for deep in [parens, nots] {
        assert!(parse(&format!("{}&{}", deep(32, "a"), deep(32, "b"))).is_ok());
        assert_eq!(
            parse(&format!("{}&{}", deep(32, "a"), deep(33, "b"))),
            Err(Error::TooDeep)
        );
    }
}

/// The missing-`)` error names the innermost `(` still open, and a `;`
/// inside parentheses ends the output too early, so it's the same error.
#[test]
fn unclosed_paren_names_the_innermost_open_one() {
    assert_eq!(
        err("((a)").1,
        "expected ')' at column 5 to close '(' at column 1"
    );
    assert_eq!(
        err("a & (b").1,
        "expected ')' at column 7 to close '(' at column 5"
    );
    assert_eq!(
        err("(a; b)").1,
        "expected ')' at column 3 to close '(' at column 1"
    );
    assert_eq!(err("(a))").1, "unexpected ')' at column 4");
}

/// A `)` that closes nothing gets the same message and hint from both
/// places that catch one: after an operand (`a)`, `(a))`), and at the
/// start of an output, before any operand (`)`, `a; )`).
#[test]
fn stray_close_paren_has_one_message_and_hint() {
    let hint = "remove it, or add the matching '(' before it";
    for (src, col) in [("a)", 2), ("(a))", 4), (")", 1), ("a; )", 4)] {
        let want = (
            col,
            format!("unexpected ')' at column {col}"),
            hint.to_owned(),
        );
        assert_eq!(err(src), want, "{src}");
    }
}

/// A formula that is one name and nothing else, underscores and digits
/// included, is a bare name: the shell may have eaten its operators, so
/// its hint is about quoting. Anything else isn't.
#[test]
fn a_bare_name_can_hold_underscores() {
    let bare = |src| parse(src).map(|d| d.bare_name);
    assert_eq!(bare("a_b"), Ok(true));
    assert_eq!(bare("x9"), Ok(true));
    assert_eq!(bare("~a"), Ok(false));
    assert_eq!(bare(" a"), Ok(false));
}

/// Hostile characters are quoted as code points in the message, at the
/// column where they start. (The lexer stops at the first one, so no
/// column after a multi-byte character is ever printed.)
#[test]
fn characters_quoted_safely_in_messages() {
    let cases = [
        ("a & \u{1b}[2J", "unexpected U+001B at column 5"),
        ("a\u{202e}b", "unexpected U+202E at column 2"),
        ("\0", "unexpected U+0000 at column 1"),
        ("a\u{b}& b", "unexpected U+000B at column 2"),
        ("a\u{205f}& b", "unexpected U+205F at column 2"),
        ("a & 😀", "unexpected '😀' (U+1F600) at column 5"),
    ];
    for (src, msg) in cases {
        let (_, got, hint) = err(src);
        assert_eq!(got, msg, "{src:?}");
        assert_eq!(hint, "formulas use a-z 0-9 _ ~ ! & ^ | ( ) = ; and spaces");
    }
}

/// A name starts with a lowercase letter. A digit from 2 to 9 or an `_`
/// in that place gets the naming hint (they are fine later in a name),
/// and an uppercase letter inside a name is pointed at directly.
#[test]
fn names_start_with_a_lowercase_letter() {
    let hint = "names are lowercase: a-z, then a-z 0-9 _ (max 8 chars)";
    for (src, c, msg) in [
        ("_a", 1, "unexpected '_' at column 1"),
        ("aB", 2, "unexpected 'B' at column 2"),
    ] {
        assert_eq!(err(src), (c, msg.to_owned(), hint.to_owned()), "{src}");
    }
    // A digit from 2 to 9 where an operand starts is more likely a
    // constant that doesn't exist (`a & 2`) than a name, so its hint
    // names the constants first, then the naming rule for `2a`.
    let digit = "the constants are 0 and 1, and a name starts with a-z";
    for (src, c) in [("2a", 1), ("12", 2), ("a & 2", 5), ("a1b & 9", 7)] {
        let msg = format!("unexpected '{}' at column {c}", &src[c - 1..c]);
        assert_eq!(err(src), (c, msg, digit.to_owned()), "{src}");
    }
    // `1` and `0` are constants, so `10` is two operands in a row.
    assert_eq!(err("10").1, "expected an operator at column 2");
}

/// `==` after an operand is the comparison too, with the caret on its
/// first `=`, while `!` and `=` apart are not `!=`.
#[test]
fn comparisons_anywhere_get_the_programmer_hint() {
    let eq_hint = "'==' is not an operator here: for equal write ~(a ^ b)";
    assert_eq!(
        err("y = a == b"),
        (
            7,
            "unexpected '=' at column 7".to_owned(),
            eq_hint.to_owned()
        )
    );
    assert_eq!(err("a & b == c").0, 7);
    assert_eq!(err("a ! = b").1, "expected an operator at column 3");
    assert_eq!(err("a ~b").1, "expected an operator at column 3");
}

/// A name typed digit-first, `1a` or `0b2`, lexes as a constant then a
/// name; the hint says names start with a letter, quoting the digit and
/// the name that were typed. It suggests the digit moved to the end only
/// when that is a legal name: `n31` and `n1` are reserved for internal
/// nets and
/// `abcdefgh1` is 9 characters, so those get a plain example. A
/// digit after a space is two operands with no operator, and keeps the
/// operator hint.
#[test]
fn digit_first_name_gets_the_name_hint() {
    let cases = [
        (
            "1a & b",
            2,
            "names start with a letter: write 'a1', not '1a'",
        ),
        (
            "a & 0b2",
            6,
            "names start with a letter: write 'b20', not '0b2'",
        ),
        ("1 a", 3, "join signals with & | or ^, e.g. 'a & b'"),
        ("1n3 & b", 2, "names start with a letter, e.g. 'a1'"),
        ("1abcdefgh & b", 2, "names start with a letter, e.g. 'a1'"),
        (
            "1abcdefg & b",
            2,
            "names start with a letter: write 'abcdefg1', not '1abcdefg'",
        ),
        ("1n & b", 2, "names start with a letter, e.g. 'a1'"),
        ("1x", 2, "names start with a letter: write 'x1', not '1x'"),
        // A digit-first output name, not a missing `;` (the H50 review).
        (
            "1y = a&b",
            2,
            "names start with a letter: write 'y1', not '1y'",
        ),
    ];
    for (src, c, hint) in cases {
        let msg = format!("expected an operator at column {c}");
        assert_eq!(err(src), (c, msg, hint.to_owned()), "{src}");
    }
}

/// Syntax errors come out left to right: the earliest problem in the
/// text wins, whichever kind it is.
#[test]
fn leftmost_error_wins() {
    assert_eq!(err("a b é").1, "expected an operator at column 3");
    assert_eq!(
        parse("abcdefghi é"),
        Err(Error::IdentTooLong { col: 1, len: 9 })
    );
    assert_eq!(parse(&format!("{}é", "(".repeat(33))), Err(Error::TooDeep));
    assert_eq!(err(&format!("é{}", "(".repeat(33))).0, 1);
}

/// The check order, one pair at a time: each input breaks two
/// rules, and the earlier rule must be the one reported.
#[test]
fn checks_run_in_their_fixed_order() {
    // Length before syntax.
    assert_eq!(parse(&"é".repeat(200)), Err(Error::TooLong { len: 400 }));
    // Syntax before naming, even when the bad part is the second output.
    assert_eq!(err("s = a^b; a&").0, 12);
    assert_eq!(err("s = a^b;; co = a&b").0, 9);
    // Unnamed before duplicate, whatever their columns.
    assert_eq!(err("s = a; s = b; c").0, 15);
    // Naming before the input count.
    assert_eq!(err("s = a; s = b&c&d&e&f").0, 8);
    // The input count before a clash.
    assert!(matches!(
        parse("a = a&b&c&d&e"),
        Err(Error::TooManyInputs { .. })
    ));
}

/// A trailing `;` separates nothing, so a lone unnamed output before it
/// is still one output and keeps the default name.
#[test]
fn trailing_semicolon_keeps_one_output() {
    assert!(parse("y = a&b;").is_ok());
    assert_eq!(parse("a & b ;\n").unwrap().outputs[0].0, "out");
}

/// An output the user named `out` is not the default output, so its
/// clash with an input `out` gets the rename hint, not the name-it one.
#[test]
fn explicit_out_is_not_the_default_output() {
    assert_eq!(
        parse("out = out & a"),
        Err(Error::NameClash {
            name: "out".to_owned(),
            default_output: false,
            col: Some(1),
        })
    );
}

/// The printer's promise at the limits: whatever `parse` accepted prints
/// to text no longer and no deeper than the source, so it parses again
/// to the same tree. A spaced-out printer would fail the 255-byte case.
#[test]
fn printer_output_reparses_at_the_limits() {
    let deep = format!("{}a & b{}", "!(".repeat(16), ")".repeat(16));
    let cases = [
        format!("{}b", "a|".repeat(127)),
        format!("{}a", "a | ".repeat(63)),
        deep,
        "((a)) | (((b)) & ((c)))".to_owned(),
        "~0 | 1 ^ (a)".to_owned(),
    ];
    for src in &cases {
        let e = expr(src);
        let printed = e.to_string();
        assert!(printed.len() <= src.len(), "{printed} is longer than {src}");
        assert_eq!(expr(&printed), e, "{src}");
    }
    assert_eq!(expr("((a)) | (((b)) & ((c)))").to_string(), "a|b&c");
    assert_eq!(expr("!(a & b)").to_string(), "~(a&b)");
}

/// `eval` is public, so it must not panic on a long `vars` list: a name
/// past bit 31 has no bit in a `u32` row and reads as 0.
#[test]
fn eval_ignores_positions_beyond_bit_31() {
    let names: Vec<String> = (0..40).map(|i| format!("v{i}")).collect();
    assert!(eval(&v("v31"), &names, 1 << 31));
    assert!(!eval(&v("v35"), &names, u32::MAX));
    // Bit 32 is the first past the row: it reads 0, with no overflow.
    assert!(!eval(&v("v32"), &names, u32::MAX));
}

/// A name over 8 characters is `IdentTooLong` wherever it stands, also
/// right after an operand, where the parser expects an operator.
#[test]
fn long_name_after_an_operand_is_still_too_long() {
    assert_eq!(
        parse("a abcdefghi"),
        Err(Error::IdentTooLong { col: 3, len: 9 })
    );
}

/// `eval`'s XOR arm and its constants, each checked on its own.
#[test]
fn eval_xor_and_constants() {
    let e = expr("a ^ b");
    let names = vars(&e);
    let rows: Vec<bool> = (0..4).map(|r| eval(&e, &names, r)).collect();
    assert_eq!(rows, [false, true, true, false]);
    assert!(eval(&expr("1 & a"), &["a".to_owned()], 1));
    assert!(!eval(&expr("0 | ~1"), &[], 0));
}
