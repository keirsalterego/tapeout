//! What the parser says when a formula doesn't parse.
//!
//! `parse.rs` is the grammar. It knows *where* a formula went wrong: the
//! first token that can't continue it, and its column. This file decides
//! *what to tell* the person who typed it. I keep the two apart because they
//! grow differently. The grammar is small and settled, and I want it short
//! enough to check against the grammar block at the top of `parse.rs` by eye.
//! The messages keep growing, because every new way to write `a and b`,
//! `a -> b` or `a && b` deserves a hint that names what to write instead, and
//! a hint table that grows inside the grammar buries it.
//!
//! The split is by job, not by type. The three builders that read the token
//! stream, [`Parser::end_operand`], [`Parser::missing_operator`] and
//! [`Parser::operand_error`], are still methods on the parser, in a second
//! `impl` block: they look at the tokens around the error and at the raw
//! bytes (for `&&`, `==` or `->`, the giveaway is two characters side by
//! side). The free functions under them turn one decision into one
//! [`Error`]: [`syntax`] assembles the three parts every syntax error has,
//! and the rest pick the message and hint for one kind of mistake.
//!
//! Every message and hint here is pinned word for word by the tests in
//! `parse.rs` (`notation_hints` and its neighbours). They go through
//! [`super::parse`] the way a user does, so they don't care which file a
//! hint lives in.

use super::{MAX_NAME, Parser, Tok, Token};
use crate::error::{Error, quote_char};

impl<'s> Parser<'s> {
    /// Checks that the token after a complete operand legally ends it, or
    /// builds the error explaining why not.
    ///
    /// `expr` stops at the first token that isn't `&`, `|` or `^`. What's
    /// allowed there depends on where we are: inside parentheses (`open` is
    /// the byte offset of the `(`) only `)` is, and at the top level only a
    /// `;` or the end of the input is. Everything else is a mistake, and
    /// which mistake it is decides the message:
    ///
    /// - the end of the input, or the `;` that ends an output, with a `(`
    ///   still open, naming the `(`.
    /// - `)` with nothing open: "unexpected ')'".
    /// - `=`: "write one 'name = formula' per output", unless another `=`
    ///   follows right after it, which makes it the programmer's `==`, or a
    ///   `>`, which makes it an implication arrow. (Nothing to check before
    ///   it: here the character before is always the end of an operand.)
    /// - `!` followed by `=`: the programmer's `!=`, with the caret
    ///   on the `!`.
    /// - a name, constant, `(`, `~` or a lone `!`: two operands in a row,
    ///   "expected an operator", with the hint [`Parser::missing_operator`]
    ///   picks.
    /// - an error token from the lexer: its own message.
    ///
    /// The `==` error's column is on the *second* `=`, which is what `a ==
    /// b` gives (the first `=` names an output). In `y = a == b` the first
    /// `=` is already wrong, and I report the `==` error on it rather than
    /// the stray-`=` one, because the user clearly typed a comparison.
    // ANCHOR: end_operand
    pub(super) fn end_operand(&self, open: Option<usize>) -> Result<(), Error> {
        let t = self.peek(0);
        let col = self.col(t.at);
        let then = |c: u8| self.byte(t.at + 1) == Some(c);
        Err(match (t.tok, open) {
            (Tok::RParen, Some(_)) | (Tok::Semi | Tok::End, None) => return Ok(()),
            (Tok::Semi | Tok::End, Some(open)) => syntax(
                col,
                format!(
                    "expected ')' at column {col} to close '(' at column {}",
                    self.col(open)
                ),
                "add the missing ')', e.g. '(a & b)'",
            ),
            (Tok::RParen, None) => syntax(
                col,
                format!("unexpected ')' at column {col}"),
                "remove it, or add the matching '(' before it",
            ),
            (Tok::Eq, _) if then(b'=') => programmer_op('=', col),
            (Tok::Eq, _) if then(b'>') => unexpected('=', col, IMPLIES),
            (Tok::Eq, _) => unexpected('=', col, "write one 'name = formula' per output"),
            (Tok::Not('!'), _) if then(b'=') => programmer_op('!', col),
            (Tok::Bad(c), _) => bad_char(c, col, self.src.as_bytes().get(t.at + c.len_utf8()..)),
            (Tok::LongName(len), _) => Error::IdentTooLong { col, len },
            _ => self.missing_operator(t, col, open.is_none()),
        })
    }

    /// The error for two operands in a row, `t` being the second (at column
    /// `col`, `top` when no `(` is open). Usually the hint asks for an
    /// operator between them, but a few shapes say more:
    ///
    /// - `y=a&b z=a|b`: a name and `=` at the top level start the next
    ///   output, so what's missing is the `;` between the two.
    /// - `10`, `00`: a constant is one digit, and two in a row lex as two
    ///   constants. `0x1` is the same mistake: there's no hex.
    /// - `1a`: a name typed with a digit first lexes as the constant `1` and
    ///   then the name `a`, so say what's wrong with the name.
    /// - `a and b`, `not a`: an operator word, under the caret or just
    ///   before it, gets the symbol to use (see [`word_op`]).
    fn missing_operator(&self, t: Token<'s>, col: usize, top: bool) -> Error {
        let digit_before =
            t.at.checked_sub(1)
                .and_then(|i| self.byte(i))
                .filter(u8::is_ascii_digit)
                .map(char::from);
        let before = (self.next.checked_sub(1).and_then(|i| self.toks.get(i))).map(|t| t.tok);
        let hint = match (t.tok, digit_before) {
            (Tok::Const(_), Some(_)) => "the constants are the single digits 0 and 1".to_owned(),
            (Tok::Ident(name), Some('0')) if name.starts_with('x') => {
                "the constants are the single digits 0 and 1; there's no hex".to_owned()
            }
            // Only when the fix is itself a legal name: `1n3` must not be told
            // to write `n31`, which is reserved, nor `1abcdefgh` a name of 9.
            (Tok::Ident(name), Some(d))
                if name.len() < MAX_NAME && reserved(&format!("{name}{d}"), col).is_ok() =>
            {
                format!("names start with a letter: write '{name}{d}', not '{d}{name}'")
            }
            (Tok::Ident(_), Some(_)) => "names start with a letter, e.g. 'a1'".to_owned(),
            // After the digit-first arms: `1y = a&b` is a name typed
            // digit-first, not a missing `;`.
            (Tok::Ident(_), _) if top && self.peek(1).tok == Tok::Eq => {
                "separate outputs with ;, e.g. 's = a^b; co = a&b'".to_owned()
            }
            _ => [Some(t.tok), before]
                .into_iter()
                .find_map(|tok| match tok {
                    Some(Tok::Ident(w)) => word_op(w),
                    _ => None,
                })
                .unwrap_or("join signals with & | or ^, e.g. 'a & b'")
                .to_owned(),
        };
        syntax(col, format!("expected an operator at column {col}"), hint)
    }
    // ANCHOR_END: end_operand

    /// Builds the error for a token that sits where an operand belongs.
    ///
    /// Usually that's "expected operand", and the hint depends on the token
    /// *before* the gap, because that token is what's missing its partner:
    ///
    /// - `&`, `|` or `^`: "needs a signal on each side", quoting
    ///   whichever operator it was. The same goes for one of them where an
    ///   operand should start (`&a`, `(|a)`, `y=^a`): it's missing its left
    ///   side, whatever came before it.
    /// - `~` or `!`: "needs a signal after it", quoting whichever one was
    ///   typed.
    /// - `=`: "put a formula after '='".
    /// - otherwise, if the gap *is* a `;` (`;a`, `a;;`), that `;` ends an
    ///   output with nothing in it: "remove this ';'".
    /// - `(`: "put a formula inside the ( )".
    /// - nothing (the start of the input): "type a formula".
    ///
    /// Some cases come before that rule. An error token from the lexer gets
    /// its own message. A `&`, `|` or `=` touching the same character just
    /// before it is the second half of `&&`, `||` or `==`: a programmer's
    /// operator, so the hint names the one to use instead. Where an output
    /// starts, a `)` that closes nothing gets the "unexpected ')'" (`()` is
    /// an empty group, and after an operator the operator's hint says
    /// more), and an `=` is a missing output name, not a missing operand.
    // ANCHOR: operand_error
    pub(super) fn operand_error(&self) -> Error {
        let t = self.peek(0);
        let col = self.col(t.at);
        let doubled = |c: u8| t.at.checked_sub(1).and_then(|i| self.byte(i)) == Some(c);
        let before = self.next.checked_sub(1).and_then(|i| self.toks.get(i));
        let starts_output = matches!(before.map(|t| t.tok), None | Some(Tok::Semi));
        match t.tok {
            // `a => b` reads `a =` as an output name, so the `>` lands here.
            Tok::Bad('>') if doubled(b'=') => return unexpected('>', col, IMPLIES),
            Tok::Bad(c) => return bad_char(c, col, self.src.as_bytes().get(t.at + c.len_utf8()..)),
            Tok::LongName(len) => return Error::IdentTooLong { col, len },
            Tok::Op(op @ ('&' | '|')) if doubled(op as u8) => return programmer_op(op, col),
            Tok::Eq if doubled(b'=') => return programmer_op('=', col),
            // At the start of an output every `(` is already closed: a `;`
            // inside one fails at the `;`, so this `)` closes nothing.
            Tok::RParen if starts_output => {
                return syntax(
                    col,
                    format!("unexpected ')' at column {col}"),
                    "remove it, or add the matching '(' before it",
                );
            }
            Tok::Eq if starts_output => {
                return syntax(
                    col,
                    format!("expected an output name before '=' at column {col}"),
                    "write 'name = formula', e.g. 'y = a & b'",
                );
            }
            _ => {}
        }
        // An operator where an operand should start (`&a`, `(|a)`, `y=^a`)
        // is missing its left side, unless a `~` before it wants a signal.
        let hint = match (before.map(|t| t.tok), t.tok) {
            (Some(Tok::Not(op)), _) => format!("'{op}' needs a signal after it, e.g. '{op}a'"),
            (Some(Tok::Op(op)), _) | (_, Tok::Op(op)) => {
                format!("'{op}' needs a signal on each side, e.g. 'a {op} b'")
            }
            (Some(Tok::Eq), _) => "put a formula after '=', e.g. 'y = a & b'".to_owned(),
            _ if t.tok == Tok::Semi => "remove this ';': there's no formula before it".to_owned(),
            (Some(Tok::LParen), _) => "put a formula inside the ( ), e.g. '(a & b)'".to_owned(),
            // The start of the input, or the start of an output after `;`:
            // nothing has been typed for this operand yet.
            _ => "type a formula, e.g. tapeout '(a&b)|~c'".to_owned(),
        };
        syntax(col, format!("expected operand at column {col}"), hint)
    }
    // ANCHOR_END: operand_error
}

/// Builds a [`Error::Parse`] from its three parts. Every syntax error the
/// parser reports goes through here, so every one has a hint.
pub(super) fn syntax(col: usize, msg: String, hint: impl Into<String>) -> Error {
    Error::Parse {
        col,
        msg,
        hint: Some(hint.into()),
    }
}

/// Refuses `true` and `false`, and `n` followed only by digits (`n0`, `n3`,
/// `n12`), as names.
///
/// `true` and `false` are legal names by the grammar, but whoever types
/// `a & false` means the constant, and building an AND gate with a pin
/// called `false` would answer a question they didn't ask (while `a & 0`
/// is refused as a constant output). So they're refused, pointing at the
/// digit to write.
///
/// The `n<digits>` names are the names every report gives the chip's
/// internal wires (see `Netlist::net_name`): net `k` is `n<k>`, and the
/// inputs take the first numbers, so in the hero `(a&b)|~c` the first
/// NAND's output is `n3`. If an input could be called `n3` too, two
/// different wires would print with one label, and a line like
/// `planted: net n3 (x=11 y=6) stuck at 0` could mean either. The checks
/// themselves compare net numbers, not names, so they'd still be right;
/// it's the report that would lie, and the report is what a reader trusts.
/// Renaming the internal wires instead would change every drawing and test
/// row already written down, so the parser gives these few names up.
pub(super) fn reserved(name: &str, col: usize) -> Result<(), Error> {
    if let Some(digit) = match name {
        "false" => Some('0'),
        "true" => Some('1'),
        _ => None,
    } {
        return Err(syntax(
            col,
            format!("'{name}' at column {col} is reserved: the constants are 0 and 1"),
            format!("write {digit} for {name}"),
        ));
    }
    let digits = name.strip_prefix('n').unwrap_or("");
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(());
    }
    Err(syntax(
        col,
        format!("'{name}' at column {col} is reserved: n0, n1, ... name internal wires"),
        format!("rename it, e.g. 'x{digits}'"),
    ))
}

/// "unexpected 'X' at column N", with `X` quoted by the rule in
/// [`quote_char`].
pub(super) fn unexpected(c: char, col: usize, hint: &str) -> Error {
    syntax(
        col,
        format!("unexpected {} at column {col}", quote_char(c)),
        hint,
    )
}

/// The error for an operator borrowed from C-like languages: `&&`, `||`,
/// `==` and `!=`.
///
/// `op` is the character the caret points at: `&` for `&&`, `|` for `||`,
/// `=` for `==`, `!` for `!=`. These come up because people who write code
/// all day type `a && b` without thinking; the hint names the operator this
/// language uses instead (or, for the comparisons, the formula that
/// computes them).
// ANCHOR: programmer_op
fn programmer_op(op: char, col: usize) -> Error {
    let hint = match op {
        '&' => "'&&' is not an operator here: use a single & for AND",
        '|' => "'||' is not an operator here: use a single | for OR",
        '!' => "'!=' is not an operator here: for not-equal write a ^ b",
        // The only other character the callers pass is '='.
        _ => "'==' is not an operator here: for equal write ~(a ^ b)",
    };
    unexpected(op, col, hint)
}
// ANCHOR_END: programmer_op

/// The hint for an arrow (`->`, `=>`, `<-`, `→`, `⇒`): there's no
/// implication operator, so it names the formula that computes one.
const IMPLIES: &str = "there's no implication operator: for a -> b write ~a | b";
/// The hint for `<=` and `>=`: on one bit each is an implication, so it
/// names the formula for both directions.
const AT_MOST: &str = "there are no comparisons: a <= b is ~a | b, and a >= b is a | ~b";
/// The hint for a double arrow (`<->`, `↔`, `⇔`), likewise.
const IFF: &str = "there's no equivalence operator: for a <-> b write ~(a ^ b)";

/// The error for a character the language doesn't use at all.
///
/// The message always says which character it was; the hint guesses what
/// the user meant:
///
/// - Uppercase letters: names are lowercase. I also give this hint for an
///   `_` where a name would start: it is allowed *inside* names, so the
///   general hint ("formulas use a-z 0-9 _ ...") would contradict the error,
///   while the lowercase one says what's wrong: a name starts with a-z.
/// - A digit from 2 to 9 where an operand starts: `a & 2` most likely meant
///   a constant, so the hint says the constants are 0 and 1, and also that a
///   name starts with a-z, for the `2x` that meant a name.
/// - `+`, `*` and `'`: OR, AND and NOT in other notations, and `¬ ∧ ∨ ⊕ ⊻`,
///   the textbook symbols. The minus sign `−` (U+2212), which a document
///   puts where a `-` was typed, gets the hint the `-` gets. Arrows get the
///   formula that computes them: `->`, `<-`, `→` and `⇒` the implication,
///   `<->`, `<=>`, `↔` and `⇔` the equivalence. Comparisons get theirs:
///   `<`, `>`, `<=`, `>=`, and `<>` (not equal, which is XOR). `rest` is the
///   input after `c`, which tells `->` from a lone `-` and `<=>` from `<=`.
///   (`=>` never gets here: its `=` is a token, caught by the caller.)
/// - A letter outside ASCII (`é`, or a Cyrillic `а` that looks exactly like
///   a Latin `a`): names use the plain letters a-z.
/// - Typographic quotes and the non-breaking space: what copy-paste from a
///   document brings in. The non-breaking space gets named in words: the
///   code point `quote_char` would give it, `U+00A0`, is right but tells
///   the reader less than "non-breaking space".
/// - Anything else: the list of characters a formula can use.
// ANCHOR: bad_char
fn bad_char(c: char, col: usize, rest: Option<&[u8]>) -> Error {
    let rest = rest.unwrap_or_default();
    let hint = match c {
        'A'..='Z' | '_' => "names are lowercase: a-z, then a-z 0-9 _ (max 8 chars)",
        '2'..='9' => "the constants are 0 and 1, and a name starts with a-z",
        '+' => "'+' is not an operator here: use | for OR",
        '*' => "'*' is not an operator here: use & for AND",
        '-' if matches!(rest, [b'>', ..]) => IMPLIES,
        // Only the whole arrow is an equivalence: `<-` alone is an
        // implication written backwards, and `<=` a comparison.
        '<' if matches!(rest, [b'-' | b'=', b'>', ..]) => IFF,
        '<' if matches!(rest, [b'-', ..]) => IMPLIES,
        '<' if matches!(rest, [b'>', ..]) => "there's no not-equal operator: a <> b is a ^ b",
        '<' | '>' if matches!(rest, [b'=', ..]) => AT_MOST,
        '<' | '>' => "there are no comparisons: a < b is ~a & b, and a > b is a & ~b",
        '\u{2192}' | '\u{21d2}' => IMPLIES,
        '\u{2194}' | '\u{21d4}' => IFF,
        '-' => "'-' is not an operator here: for NOT write ~a",
        '\u{2212}' => "'−' is not an operator here: for NOT write ~a",
        '\u{ac}' => "'¬' is NOT in logic notation: write ~a",
        '\u{2227}' => "'∧' is AND in logic notation: write &",
        '\u{2228}' => "'∨' is OR in logic notation: write |",
        '\u{2295}' => "'⊕' is XOR in logic notation: write ^",
        '\u{22bb}' => "'⊻' is XOR in logic notation: write ^",
        // A quote as the very first character means the shell passed the
        // quotes through, which is what cmd does with single quotes; one
        // after a name is the maths habit of writing a' for NOT a.
        '\'' if col == 1 => "your shell kept these quotes; in cmd use \"...\"",
        // A leading `"` is the same mistake one level deeper: quotes nested
        // inside quotes, like PowerShell's '"a&b"'. No shell strips the
        // inner pair, so the fix is one pair, not a different kind.
        '"' if col == 1 => "your shell kept these quotes; quote the formula only once",
        '\'' => "use ~a for NOT",
        '\u{2018}' | '\u{2019}' | '\u{201c}' | '\u{201d}' => {
            "that is a typographic quote from a document; type a plain ' instead"
        }
        '\u{a0}' => {
            return syntax(
                col,
                format!("unexpected non-breaking space at column {col}"),
                "retype the spaces; copy-paste brought in a non-breaking space",
            );
        }
        // The fullwidth forms of ASCII (`＆`, `ａ`) and the ideographic space,
        // from an East Asian input method: the fix is the same for each.
        '\u{3000}' | '\u{ff01}'..='\u{ff5e}' => "that's a fullwidth character: retype it in ASCII",
        _ if c.is_alphabetic() => "names use the plain letters a-z: retype this one",
        _ => "formulas use a-z 0-9 _ ~ ! & ^ | ( ) = ; and spaces",
    };
    unexpected(c, col, hint)
}

/// The hint for an English word typed as an operator (`a and b`, `not a`).
/// The word lexes as a name, so the parser sees two operands in a row and
/// would otherwise ask for an operator between them, which for `not a`
/// points the wrong way.
fn word_op(word: &str) -> Option<&'static str> {
    Some(match word {
        "and" => "'and' is a name here: for AND write &, e.g. 'a & b'",
        "or" => "'or' is a name here: for OR write |, e.g. 'a | b'",
        "xor" => "'xor' is a name here: for XOR write ^, e.g. 'a ^ b'",
        "not" => "'not' is a name here: for NOT write ~, e.g. '~a'",
        "nand" => "'nand' is a name here: for NAND write ~(a & b)",
        "nor" => "'nor' is a name here: for NOR write ~(a | b)",
        _ => return None,
    })
}
// ANCHOR_END: bad_char
