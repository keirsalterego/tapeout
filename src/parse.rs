//! Parsing: turning the formula you typed into a tree the rest of tapeout can
//! work with.
//!
//! A chip computes a boolean function. Wires come in carrying 0 or 1, wires go
//! out carrying 0 or 1, and in between sit gates: a handful of transistors
//! each, computing NOT, NAND, NOR or XOR of the wires that feed them. Before I
//! can pick gates I need the function in a shape a program can walk, and a
//! line of text such as `(a&b)|~c` isn't that shape. Parsing turns it into a
//! syntax tree:
//!
//! ```text
//!         |
//!        / \
//!       &   ~
//!      / \   \
//!     a   b   c
//! ```
//!
//! Every inner node is an operator and every leaf is an input or a constant.
//! The parentheses are gone: the shape of the tree now says what they said,
//! that `a&b` is computed before the `|`.
//!
//! # Where this sits
//!
//! tapeout is a pipeline, one module per stage (the crate docs draw it). This
//! is the front of it. [`parse`] hands synthesis a [`Design`]: each output's
//! name and its [`Expr`] tree. Synthesis walks each tree from the leaves up
//! and chooses a gate for every node; everything after that works on gates and
//! wires and never sees the text again. This module has one more job, for the
//! end of the pipeline: [`eval`] computes the formula on one row of its truth
//! table. That is the reference LVS ([`crate::lvs`]) needs to compare the
//! drawn chip against, row by row.
//!
//! # The language
//!
//! The grammar, with whitespace (space, tab, CR and LF) allowed anywhere
//! between tokens:
//!
//! ```text
//! input      := assignment (';' assignment)* ';'?
//! assignment := (ident '=')? expr          -- lookahead: ident, then '='
//! expr       := xor ('|' xor)*             -- loosest
//! xor        := and ('^' and)*
//! and        := unary ('&' unary)*
//! unary      := ('~' | '!') unary | atom   -- each ~ or ! adds 1 to depth
//! atom       := ident | '0' | '1' | '(' expr ')'   -- each ( adds 1 to depth
//! ident      := [a-z][a-z0-9_]*, at most 8 characters
//! ```
//!
//! One rule per line, one function per rule. The precedence comes from which
//! rule calls which: `expr` is built out of `xor`s, which are built out of
//! `and`s, so `&` groups first, then `^`, then `|`, and `~` binds tightest of
//! all. That's the order C and Rust give their bitwise operators, so
//! `a | b & c` means `a | (b & c)` here too. Each binary operator is
//! left-associative: `a ^ b ^ c` is `(a ^ b) ^ c`. `!` is a second spelling
//! of `~`, because programmers type it out of habit; both become
//! [`Expr::Not`].
//!
//! An `ident '='` at the start names the output (`y = a & b`). Without a
//! name the output is called `out`. A `;` separates outputs, so a chip can
//! have several: `s = a^b; co = a&b` is a half adder, with a sum and a carry.
//! A `;` after the last output is allowed and changes nothing. With two or
//! more outputs, each must be named, no name may be used twice, and no
//! output may be read by another as an input: every output is its own
//! formula over the chip's shared inputs.
//!
//! # Several outputs
//!
//! For the first hours of the build, [`parse`] refused a second output with
//! "multiple outputs are not supported in this build", while the stages after
//! it learned to handle several. Every stage now does (synthesis, layout, the
//! checks and the factory test all have two-output tests), so that guard is
//! gone and `s = a^b^c; co = a&b | c&(a^b)`, a full adder, is one formula.
//!
//! # Limits, and the order I check them in
//!
//! tapeout proves things by trying every case, so every input it accepts must
//! be small enough to try every case on. The limits, checked in this order:
//!
//! 1. **Length**: at most [`MAX_LEN`] bytes, else [`Error::TooLong`]. This
//!    goes first and costs nothing, so a 100,000-byte argument is turned
//!    away before a single character is read.
//! 2. **Syntax**: the grammar above, plus two limits that only make sense
//!    while reading it: nesting at most [`MAX_DEPTH`] levels
//!    ([`Error::TooDeep`]) and names at most [`MAX_NAME`] characters
//!    ([`Error::IdentTooLong`]). The names `n0`, `n1`, ... are reserved for
//!    the chip's internal wires. Everything else is [`Error::Parse`] with a
//!    column. The syntax errors are reported left to right: whichever
//!    problem comes first in the text wins.
//! 3. **Naming**: with two or more outputs, every output is named and no
//!    name repeats, else [`Error::Parse`] pointing at the culprit.
//! 4. **Inputs**: at most [`MAX_INPUTS`] distinct names across all outputs,
//!    else [`Error::TooManyInputs`]. Four inputs is 16 truth-table rows,
//!    small enough that every later check tries all of them.
//! 5. **Clashes**: an output name may not also be an input name, else
//!    [`Error::NameClash`].
//!
//! Each step assumes the ones before it passed. The input count needs every
//! output's tree to count over, and a clash is only worth reporting once
//! the design is known to be small enough to build.
//!
//! # How the parser works
//!
//! It's a hand-written recursive-descent parser over a token list:
//!
//! - The lexer (`lex`) runs once, up front, and cuts the text into tokens.
//!   It stops at the first character it can't use and leaves an error token
//!   there, so the parser still meets every problem in left-to-right order.
//! - The parser has one method per grammar rule, and each method calls the
//!   rules below it. Reading the code is reading the grammar.
//!
//! Recursion has one danger: every nested `(` costs a few stack frames, and a
//! hostile input can nest deeply. I count the depth explicitly and refuse the
//! 33rd level *before* recursing into it, so the parser never nests deeper
//! than 32 levels. Chains of `~` don't recurse at all: `Parser::unary`
//! counts them in a loop. A chain of 255 `~` is refused as `TooDeep` without
//! a stack overflow, even on Windows, where the main thread's stack is 1 MB.
//!
//! What I didn't do: a parser generator would be a dependency, and tapeout
//! has none. The shunting-yard algorithm parses without recursion, but on
//! its own it doesn't check that operands and operators take turns (it
//! happily reads `a b &`), so precise messages like "expected operand" would
//! need a second state machine running beside it. With the depth bound,
//! recursion is safe, and the grammar stays visible in the code.
//!
//! # Columns
//!
//! Errors carry a 1-based **character** column counted over the whole input,
//! newlines included. The CLI echoes the input on one line (with control
//! characters replaced) and puts a caret under that column. The lexer stops
//! at the first non-ASCII character, and every non-ASCII character is an
//! error, so everything before an error's column is ASCII and one character
//! is one terminal cell: the caret needs no character-width table. An error
//! at the end of the input points one past the last character, where the
//! missing piece belongs.
//!
//! # What the rest of the crate can rely on
//!
//! For every [`Design`] that [`parse`] returns:
//!
//! - There are one or more outputs, in source order. A single output is
//!   called `out` unless the formula named it; with two or more, every one
//!   is named and no name repeats.
//! - Every name matches `[a-z][a-z0-9_]*` and has at most 8 characters, so
//!   names are printable ASCII and safe to draw next to the chip.
//! - At most 4 distinct inputs appear across the design.
//! - No output name is also an input name, and no name is `n` followed by
//!   digits only: those label the chip's internal wires in every report.
//! - Every tree is at most [`MAX_LEN`] nodes deep. On any path from the root
//!   to a leaf, each node owns at least one character of the input that no
//!   other node on the path owns (its operator, its `~`, or the leaf's name
//!   or constant), so code that walks a tree recursively can't overflow the
//!   stack.

use crate::error::{Error, quote_char};
use std::collections::BTreeSet;
use std::fmt;

/// The longest formula I accept, in bytes.
///
/// 256 bytes holds any design that fits the other limits several times over:
/// 4 inputs and 8 gates need a few dozen characters. The cap is there so a
/// hostile input costs nothing to refuse, and it bounds everything after it:
/// the token count, the tree's height, the length of every error message.
pub const MAX_LEN: usize = 256;

/// The deepest nesting I accept: each `(` and each `~` or `!` adds one level.
///
/// 32 is far deeper than any sensible formula over 4 inputs needs, and small
/// enough that the parser's recursion (a few stack frames per level) stays
/// tiny on any platform.
pub const MAX_DEPTH: usize = 32;

/// The longest name I accept, in characters.
///
/// Names become pin labels printed beside the chip drawing, and the drawing
/// has to fit a terminal. Eight characters is enough for `carry_in`.
pub const MAX_NAME: usize = 8;

/// The most distinct inputs a design may read.
///
/// With n inputs the truth table has 2^n rows, and every check tapeout makes
/// (LVS, the minimal factory test) tries all of them. 4 inputs is 16 rows,
/// which keeps each check exhaustive and instant. Above 4, the exact search
/// for the smallest factory test stops being instant.
pub const MAX_INPUTS: usize = 4;

/// The name an output gets when the formula doesn't give it one.
const DEFAULT_OUTPUT: &str = "out";

/// A boolean formula as a tree: what the text meant, without the text.
///
/// There's one variant per thing the grammar can produce. The children are
/// boxed because an `Expr` contains `Expr`s, and a type can't contain itself
/// by value (it would have infinite size); a `Box` is one pointer wide.
///
/// The tree keeps only meaning. `!a` and `~a` both become `Not`, redundant
/// parentheses leave no trace, and whitespace is gone, so two formulas that
/// mean the same thing in the same shape compare equal. The [`Display`]
/// impl prints a tree back as the shortest formula with that shape.
///
/// [`Display`]: fmt::Display
// ANCHOR: expr
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// An input, by name. Every name that comes out of [`parse`] matches
    /// `[a-z][a-z0-9_]*` and is at most [`MAX_NAME`] characters long.
    Var(String),
    /// A constant wire: `0` is `Const(false)`, `1` is `Const(true)`.
    /// Synthesis folds these away; they never become gates.
    Const(bool),
    /// NOT: true when its operand is false. Written `~` or `!`.
    Not(Box<Expr>),
    /// AND: true when both operands are true. Written `&`.
    And(Box<Expr>, Box<Expr>),
    /// OR: true when either operand is true. Written `|`.
    Or(Box<Expr>, Box<Expr>),
    /// XOR: true when exactly one operand is true. Written `^`.
    Xor(Box<Expr>, Box<Expr>),
}
// ANCHOR_END: expr

/// A parsed design: the outputs of the chip, each with its name and formula.
///
/// `outputs` was a `Vec` from the first commit, even while the parser still
/// refused a second output: the stages after this one loop over the outputs
/// instead of reaching for "the" output, so several outputs needed no change
/// downstream when they arrived.
// ANCHOR: design
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Design {
    /// The outputs in the order the formula gave them, each as
    /// `(name, formula)`. An unnamed output is called `out`.
    pub outputs: Vec<(String, Expr)>,
}
// ANCHOR_END: design

impl Design {
    /// Every input name the design reads, sorted and without repeats.
    ///
    /// Sorted means byte order, so `a0 a1 b0 b1`, and `a10` before `a2`.
    /// Sorting makes the order depend only on the names, never on where
    /// they first appear in the formula, so `b & a` and `a & b` list their
    /// inputs the same way, and so does every run on every OS.
    ///
    /// # Examples
    ///
    /// ```
    /// use tapeout::parse::parse;
    ///
    /// let d = parse("y = (b & a) | ~b")?;
    /// assert_eq!(d.inputs(), ["a", "b"]);
    /// # Ok::<(), tapeout::error::Error>(())
    /// ```
    pub fn inputs(&self) -> Vec<String> {
        let mut names = BTreeSet::new();
        for (_, e) in &self.outputs {
            collect_vars(e, &mut names);
        }
        names.into_iter().map(str::to_owned).collect()
    }
}

/// Parses a formula into a [`Design`], checking every limit on the way.
///
/// The checks run in the order the module docs give: length, then syntax
/// (with depth and name length), then output naming, then the input count,
/// then name clashes. The first one that fails decides the error.
///
/// # Errors
///
/// - [`Error::TooLong`] if `src` is longer than [`MAX_LEN`] bytes.
/// - [`Error::TooDeep`] if parentheses and NOTs nest deeper than
///   [`MAX_DEPTH`].
/// - [`Error::IdentTooLong`] for a name longer than [`MAX_NAME`].
/// - [`Error::Parse`] for anything else the grammar doesn't allow, with the
///   column, message and hint the user sees, including an unnamed output
///   among several and an output name used twice.
/// - [`Error::TooManyInputs`] if more than [`MAX_INPUTS`] names are used.
/// - [`Error::NameClash`] if the output's name is also an input.
///
/// # Examples
///
/// ```
/// use tapeout::parse::{Expr, parse};
///
/// let d = parse("y = a | ~b")?;
/// let (name, e) = &d.outputs[0];
/// assert_eq!(name, "y");
/// assert!(matches!(e, Expr::Or(..)));
/// assert!(parse("a &").is_err());
/// # Ok::<(), tapeout::error::Error>(())
/// ```
// ANCHOR: parse
pub fn parse(src: &str) -> Result<Design, Error> {
    if src.len() > MAX_LEN {
        return Err(Error::TooLong { len: src.len() });
    }
    // The naming rules run after the whole input has parsed, so a syntax
    // error anywhere, even inside a later output, is the one reported.
    let outputs = Parser::new(src).input()?;
    check_names(&outputs)?;
    finish(outputs)
}
// ANCHOR_END: parse

/// One output as the parser read it, before the naming checks run.
struct Assignment {
    /// The output's name and the column it starts at, if the formula named
    /// it. The column is for "output 's' is defined again at column 8".
    name: Option<(String, usize)>,
    /// The column of the formula's first token, for "unnamed output at
    /// column 10".
    expr_col: usize,
    /// The formula.
    expr: Expr,
}

/// The naming rules for a design with two or more outputs: every output
/// has a name, and no name is used twice.
///
/// With one output neither rule applies: an unnamed single output is simply
/// `out`. The checks run in a fixed order, so a design that
/// breaks both rules gets the unnamed-output error, whatever their columns.
///
/// # Errors
///
/// [`Error::Parse`] with the caret on the unnamed formula, or on the second
/// use of the repeated name.
// ANCHOR: check_names
fn check_names(outputs: &[Assignment]) -> Result<(), Error> {
    if outputs.len() < 2 {
        return Ok(());
    }
    if let Some(unnamed) = outputs.iter().find(|a| a.name.is_none()) {
        let col = unnamed.expr_col;
        return Err(syntax(
            col,
            format!("unnamed output at column {col}: with two or more outputs, name each one"),
            "write 'name = formula' for each, e.g. 's = a^b; co = a&b'",
        ));
    }
    let mut seen = BTreeSet::new();
    for (name, col) in outputs.iter().filter_map(|a| a.name.as_ref()) {
        if !seen.insert(name.as_str()) {
            return Err(syntax(
                *col,
                format!("output '{name}' is defined again at column {col}"),
                "give each output its own name",
            ));
        }
    }
    Ok(())
}
// ANCHOR_END: check_names

/// The last two checks, which need every output's formula at once, and then
/// the finished [`Design`].
///
/// The input count is over the union of all outputs: the chip has one set
/// of input pins that every output shares. A name clash is an output whose
/// name is any input of the design, not just of its own formula, because
/// one chip can't have an input pin and an output pin with the same label.
///
/// # Errors
///
/// [`Error::TooManyInputs`] with every input name, sorted; or
/// [`Error::NameClash`] for the first output, in source order, whose name
/// is also an input.
// ANCHOR: finish
fn finish(outputs: Vec<Assignment>) -> Result<Design, Error> {
    let mut inputs = BTreeSet::new();
    for a in &outputs {
        collect_vars(&a.expr, &mut inputs);
    }
    if inputs.len() > MAX_INPUTS {
        let names = inputs.into_iter().map(str::to_owned).collect();
        return Err(Error::TooManyInputs { names });
    }
    // An unnamed output takes the default name, and it can clash just like a
    // chosen one. The error says which kind of clash it was, because the fix
    // differs: name the output, or rename it.
    for a in &outputs {
        let name = a.name.as_ref().map_or(DEFAULT_OUTPUT, |(n, _)| n.as_str());
        if inputs.contains(name) {
            return Err(Error::NameClash {
                name: name.to_owned(),
                default_output: a.name.is_none(),
                col: a.name.as_ref().map(|(_, col)| *col),
            });
        }
    }
    let outputs = outputs
        .into_iter()
        .map(|a| {
            let name = a.name.map_or_else(|| DEFAULT_OUTPUT.to_owned(), |(n, _)| n);
            (name, a.expr)
        })
        .collect();
    Ok(Design { outputs })
}
// ANCHOR_END: finish

/// The input names one formula reads, sorted and without repeats.
///
/// This lists the names the formula *mentions*, which isn't always the
/// inputs the function *depends on*: `a & 0 | b` mentions `a`, and synthesis
/// will fold it away. Comparing against a synthesized chip needs the chip's
/// own input list, not this one (see [`eval`]).
pub fn vars(e: &Expr) -> Vec<String> {
    let mut names = BTreeSet::new();
    collect_vars(e, &mut names);
    names.into_iter().map(str::to_owned).collect()
}

/// Adds every variable name in `e` to `names`.
///
/// I collect `&str` borrowed from the tree into a `BTreeSet`, which sorts
/// and removes repeats as it goes, and copy the names into `String`s only
/// once at the end. Recursion is safe here: a parsed tree is at most
/// [`MAX_LEN`] nodes deep (see the module docs).
fn collect_vars<'e>(e: &'e Expr, names: &mut BTreeSet<&'e str>) {
    match e {
        Expr::Var(name) => {
            names.insert(name.as_str());
        }
        Expr::Const(_) => {}
        Expr::Not(x) => collect_vars(x, names),
        Expr::And(l, r) | Expr::Or(l, r) | Expr::Xor(l, r) => {
            collect_vars(l, names);
            collect_vars(r, names);
        }
    }
}

/// Computes the formula on one row of its truth table.
///
/// A truth table lists every combination of input values, one per row. I
/// number the rows so that the row number *is* the combination: `vars[i]`
/// takes bit `i` of `row`. With `vars = [a, b]`, row 1 (binary `01`) is
/// a=1 b=0 and row 2 is a=0 b=1. With at most 4 inputs there are at most
/// 16 rows, so callers loop `0..1 << n` and see the whole function.
///
/// A variable that isn't in `vars` reads as 0, and so does one at a position
/// past bit 31, because a `u32` row has no such bit; I use a checked shift so
/// that case can't panic.
///
/// Callers comparing a formula against a chip (LVS, `verify` and the
/// property tests) pass the formula's own [`vars`] and map each row onto the
/// chip's inputs with `project_row`. Walking the chip's input list instead
/// would read an input synthesis wrongly dropped as 0 on every row, and the
/// two sides would agree on a broken chip.
///
/// # Examples
///
/// ```
/// use tapeout::parse::{eval, parse, vars};
///
/// let d = parse("a & ~b")?;
/// let e = &d.outputs[0].1;
/// let names = vars(e);
/// let table: Vec<bool> = (0..4).map(|row| eval(e, &names, row)).collect();
/// assert_eq!(table, [false, true, false, false]);
/// # Ok::<(), tapeout::error::Error>(())
/// ```
// ANCHOR: eval
pub fn eval(e: &Expr, vars: &[String], row: u32) -> bool {
    match e {
        Expr::Var(name) => vars
            .iter()
            .position(|v| v == name)
            .and_then(|i| u32::try_from(i).ok())
            .and_then(|i| row.checked_shr(i))
            .is_some_and(|bits| bits & 1 == 1),
        Expr::Const(bit) => *bit,
        Expr::Not(x) => !eval(x, vars, row),
        Expr::And(l, r) => eval(l, vars, row) && eval(r, vars, row),
        Expr::Or(l, r) => eval(l, vars, row) || eval(r, vars, row),
        Expr::Xor(l, r) => eval(l, vars, row) ^ eval(r, vars, row),
    }
}
// ANCHOR_END: eval

/// Prints a tree back as a formula with the fewest parentheses that keep its
/// shape.
///
/// The output has no spaces, uses `~` for every NOT, and puts parentheses
/// only where the grammar would otherwise read a different tree. Two rules
/// decide where:
///
/// - A left child needs parentheses when it binds *more loosely* than its
///   parent: `(a|b)&c`.
/// - A right child needs them when it binds *as loosely or more loosely*:
///   `a|(b|c)`. The "or equal" is what left-associativity costs, because
///   without the parentheses `a|b|c` reads as `(a|b)|c`, a different tree.
///
/// So `parse(e.to_string())` gives `e` back. The printed text is also never
/// longer than the formula `e` was parsed from, and never nests deeper: it
/// drops every space and every parenthesis the grammar didn't need, and
/// keeps only parentheses the source must have had at the same place. A
/// tree that came out of [`parse`] therefore prints to text that [`parse`]
/// accepts again.
// ANCHOR: printer
impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (op, l, r) = match self {
            Expr::Var(name) => return f.write_str(name),
            Expr::Const(bit) => return f.write_str(if *bit { "1" } else { "0" }),
            Expr::Not(x) => {
                f.write_str("~")?;
                return child(f, x, binds(x) < binds(self));
            }
            Expr::And(l, r) => ('&', l, r),
            Expr::Or(l, r) => ('|', l, r),
            Expr::Xor(l, r) => ('^', l, r),
        };
        child(f, l, binds(l) < binds(self))?;
        write!(f, "{op}")?;
        child(f, r, binds(r) <= binds(self))
    }
}

/// How tightly a node binds: higher binds tighter. `|` is loosest at 1,
/// then `^`, then `&`, and a NOT or a leaf can never be split, so it's 4.
fn binds(e: &Expr) -> u8 {
    match e {
        Expr::Or(..) => 1,
        Expr::Xor(..) => 2,
        Expr::And(..) => 3,
        Expr::Not(_) | Expr::Var(_) | Expr::Const(_) => 4,
    }
}

/// Prints one child of a node, in parentheses if `parens` says it needs them.
fn child(f: &mut fmt::Formatter<'_>, e: &Expr, parens: bool) -> fmt::Result {
    if parens {
        write!(f, "({e})")
    } else {
        write!(f, "{e}")
    }
}
// ANCHOR_END: printer

/// One kind of token: the smallest piece of a formula that means something.
///
/// The lexer turns `y = a1&~b` into `Ident(y) Eq Ident(a1) Op(&) Not(~)
/// Ident(b) End`. The parser then only ever looks at tokens, never at raw
/// characters, except to recognise the programmers' operators (`&&`, `!=`),
/// which hinge on two characters standing next to each other.
///
/// Two kinds are errors waiting to be reported: `Bad` and `LongName`. The
/// lexer stops right after it emits one, and the parser reports it when it
/// gets there. That keeps errors in left-to-right order: in `a b é`, the
/// missing operator at column 3 is reported, not the `é` at column 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok<'s> {
    /// A name, borrowed from the input: `[a-z][a-z0-9_]*`, at most
    /// [`MAX_NAME`] characters.
    Ident(&'s str),
    /// `0` or `1`.
    Const(bool),
    /// `~` or `!`, keeping which one was typed, so a hint can quote it back.
    Not(char),
    /// A binary operator: `&`, `|` or `^`.
    Op(char),
    /// `(`.
    LParen,
    /// `)`.
    RParen,
    /// `=`, which names an output when it follows a leading name.
    Eq,
    /// `;`, which separates one output from the next.
    Semi,
    /// The end of the input. Its position is the input's length in bytes,
    /// so its column is one past the last character.
    End,
    /// A character the language doesn't use. The lexer stops here.
    Bad(char),
    /// A name longer than [`MAX_NAME`], with its length in characters. The
    /// lexer stops here.
    LongName(usize),
}

/// A token and where it starts.
#[derive(Debug, Clone, Copy)]
struct Token<'s> {
    /// What it is.
    tok: Tok<'s>,
    /// The byte offset of its first character in the input. Converted to a
    /// character column only when an error or an output's recorded position
    /// needs one (see [`Parser::col`]).
    at: usize,
}

/// Cuts `src` into tokens, skipping whitespace, and ends the list with
/// either [`Tok::End`] or the first error token.
///
/// Names are read greedily: `abc1` is one name, not `abc` then `1`. A name
/// can't start with a digit, so `1a` is the constant `1` followed by the
/// name `a`, and the parser will say an operator is missing between them.
///
/// Cost: one pass, O(n) in the input's length, and at most one token per
/// byte plus the final one.
// ANCHOR: lex
fn lex(src: &str) -> Vec<Token<'_>> {
    let mut toks = Vec::new();
    let mut chars = src.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let tok = match c {
            ' ' | '\t' | '\r' | '\n' => continue,
            'a'..='z' => {
                let mut end = at + 1;
                while let Some((i, _)) =
                    chars.next_if(|&(_, c)| matches!(c, 'a'..='z' | '0'..='9' | '_'))
                {
                    end = i + 1;
                }
                // `at` and `end` both sit on ASCII characters from
                // `char_indices`, so the slice is on character boundaries,
                // and the name's length in bytes is its length in characters.
                let len = end - at;
                if len > MAX_NAME {
                    Tok::LongName(len)
                } else {
                    Tok::Ident(&src[at..end])
                }
            }
            '0' => Tok::Const(false),
            '1' => Tok::Const(true),
            '~' | '!' => Tok::Not(c),
            '&' | '|' | '^' => Tok::Op(c),
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            '=' => Tok::Eq,
            ';' => Tok::Semi,
            _ => Tok::Bad(c),
        };
        toks.push(Token { tok, at });
        if matches!(tok, Tok::Bad(_) | Tok::LongName(_)) {
            return toks;
        }
    }
    toks.push(Token {
        tok: Tok::End,
        at: src.len(),
    });
    toks
}
// ANCHOR_END: lex

/// The parser's state while it reads one formula.
///
/// I keep it a plain struct with a cursor instead of threading an iterator
/// through every function, because two rules need to look ahead (the
/// assignment's `ident '='`) or behind (the hint for a missing operand
/// depends on the token before the gap), and an index makes both one line.
struct Parser<'s> {
    /// The whole input, for columns and for the two-character checks.
    src: &'s str,
    /// Every token, ending with `End` or an error token.
    toks: Vec<Token<'s>>,
    /// The index of the current token in `toks`. The parser only moves past
    /// a token it has accepted, so it never moves past the last one.
    next: usize,
    /// How many `(` and `~`/`!` enclose the current position. Never above
    /// [`MAX_DEPTH`]: [`Parser::enter`] refuses the level that would pass it.
    depth: usize,
}

impl<'s> Parser<'s> {
    /// Lexes `src` and puts the cursor on the first token.
    fn new(src: &'s str) -> Self {
        Parser {
            src,
            toks: lex(src),
            next: 0,
            depth: 0,
        }
    }

    /// The token `ahead` places after the cursor.
    ///
    /// The list always ends with `End` or an error token, and the parser
    /// never steps past either, so the fallback only answers the
    /// assignment's two-token lookahead when the list is shorter than that.
    fn peek(&self, ahead: usize) -> Token<'s> {
        self.toks.get(self.next + ahead).copied().unwrap_or(Token {
            tok: Tok::End,
            at: self.src.len(),
        })
    }

    /// The 1-based character column of byte offset `at`.
    ///
    /// Everything before an error is ASCII (the lexer stops at the first
    /// character it can't use, and it can't use any non-ASCII one), so this
    /// is `at + 1` in practice. I count characters anyway, because every error
    /// promises character columns, and this keeps that promise even if a
    /// non-ASCII token is ever allowed. It counts at most [`MAX_LEN`]
    /// characters, and runs only for an error or a position an output
    /// records.
    // ANCHOR: columns
    fn col(&self, at: usize) -> usize {
        self.src
            .get(..at)
            .map_or(at, |before| before.chars().count())
            + 1
    }
    // ANCHOR_END: columns

    /// The byte at offset `at`, if there is one. For the checks that look
    /// at a token's neighbour (`&&`, `==`, `!=`).
    fn byte(&self, at: usize) -> Option<u8> {
        self.src.as_bytes().get(at).copied()
    }

    /// Goes one nesting level deeper, or refuses with `TooDeep`.
    ///
    /// Every `(` and every `~`/`!` calls this *before* the parser reads what
    /// it encloses. That ordering is the whole guard: the 33rd level is
    /// refused before any recursion happens for it, so the parser's own
    /// depth can't exceed 32 levels however the input is built.
    // ANCHOR: depth_guard
    fn enter(&mut self) -> Result<(), Error> {
        // `>=`, not `==`: if a bug ever let the count run past the limit,
        // an equality would never fire again and nesting would be unbounded.
        if self.depth >= MAX_DEPTH {
            return Err(Error::TooDeep);
        }
        self.depth += 1;
        Ok(())
    }
    // ANCHOR_END: depth_guard

    /// `input := assignment (';' assignment)* ';'?`: one or more outputs.
    ///
    /// Each `assignment` stops on a `;` or the end of the input. A `;` with
    /// only the end after it is the optional trailing one: it separates
    /// nothing, and `y = a&b;` stays one output. Every other `;` must be
    /// followed by another output.
    // ANCHOR: parse_input
    fn input(&mut self) -> Result<Vec<Assignment>, Error> {
        let mut outputs = vec![self.assignment()?];
        while self.peek(0).tok == Tok::Semi {
            self.next += 1;
            if self.peek(0).tok == Tok::End {
                break;
            }
            outputs.push(self.assignment()?);
        }
        Ok(outputs)
    }
    // ANCHOR_END: parse_input

    /// `assignment := (ident '=')? expr`, which must then be followed by a
    /// `;` or the end of the input.
    ///
    /// The name is optional, so I look two tokens ahead: only a name followed
    /// by `=` is a name for the output. `y & b` starts with a name too, but
    /// it's the start of the formula.
    // ANCHOR: parse_assignment
    fn assignment(&mut self) -> Result<Assignment, Error> {
        let start = self.peek(0);
        let name = match (start.tok, self.peek(1).tok) {
            (Tok::Ident(name), Tok::Eq) => {
                let col = self.col(start.at);
                reserved(name, col)?;
                self.next += 2;
                Some((name.to_owned(), col))
            }
            _ => None,
        };
        let expr_col = self.col(self.peek(0).at);
        let expr = self.expr()?;
        self.end_operand(None)?;
        Ok(Assignment {
            name,
            expr_col,
            expr,
        })
    }
    // ANCHOR_END: parse_assignment

    /// `expr := xor ('|' xor)*`: the loosest level, OR.
    ///
    /// The loop, rather than recursion on the right, is what makes `|`
    /// left-associative: each new operand is attached to everything parsed
    /// so far, so `a|b|c` becomes `(a|b)|c`.
    // ANCHOR: parse_expr
    fn expr(&mut self) -> Result<Expr, Error> {
        let mut lhs = self.xor()?;
        while self.peek(0).tok == Tok::Op('|') {
            self.next += 1;
            lhs = Expr::Or(Box::new(lhs), Box::new(self.xor()?));
        }
        Ok(lhs)
    }
    // ANCHOR_END: parse_expr

    /// `xor := and ('^' and)*`: XOR binds tighter than OR, looser than AND.
    // ANCHOR: parse_xor
    fn xor(&mut self) -> Result<Expr, Error> {
        let mut lhs = self.and()?;
        while self.peek(0).tok == Tok::Op('^') {
            self.next += 1;
            lhs = Expr::Xor(Box::new(lhs), Box::new(self.and()?));
        }
        Ok(lhs)
    }
    // ANCHOR_END: parse_xor

    /// `and := unary ('&' unary)*`: the tightest binary operator.
    // ANCHOR: parse_and
    fn and(&mut self) -> Result<Expr, Error> {
        let mut lhs = self.unary()?;
        while self.peek(0).tok == Tok::Op('&') {
            self.next += 1;
            lhs = Expr::And(Box::new(lhs), Box::new(self.unary()?));
        }
        Ok(lhs)
    }
    // ANCHOR_END: parse_and

    /// `unary := ('~' | '!') unary | atom`, read with a loop instead of
    /// recursion.
    ///
    /// The grammar rule is recursive, but its recursion has a simple shape:
    /// any number of NOTs, then one atom. So I count the NOTs, read the
    /// atom, and wrap it that many times. Each NOT still counts one level of
    /// depth, and is refused past [`MAX_DEPTH`] before anything else is
    /// read; the loop just means a long chain of `~` costs
    /// no stack at all.
    // ANCHOR: parse_unary
    fn unary(&mut self) -> Result<Expr, Error> {
        let mut nots = 0;
        while matches!(self.peek(0).tok, Tok::Not(_)) {
            self.enter()?;
            self.next += 1;
            nots += 1;
        }
        let mut e = self.atom()?;
        for _ in 0..nots {
            e = Expr::Not(Box::new(e));
        }
        self.depth -= nots;
        Ok(e)
    }
    // ANCHOR_END: parse_unary

    /// `atom := ident | '0' | '1' | '(' expr ')'`: the only rule that
    /// recurses, and only through a `(` that [`Parser::enter`] let in.
    ///
    /// Anything else where an operand belongs is an "expected operand"
    /// error, built by [`Parser::operand_error`].
    // ANCHOR: parse_atom
    fn atom(&mut self) -> Result<Expr, Error> {
        let open = self.peek(0);
        let e = match open.tok {
            Tok::Ident(name) => {
                reserved(name, self.col(open.at))?;
                Expr::Var(name.to_owned())
            }
            Tok::Const(bit) => Expr::Const(bit),
            Tok::LParen => {
                self.enter()?;
                self.next += 1;
                let inner = self.expr()?;
                self.end_operand(Some(open.at))?;
                self.depth -= 1;
                inner
            }
            _ => return Err(self.operand_error()),
        };
        // Step over the name, the constant, or the `)` that
        // `end_operand` just confirmed.
        self.next += 1;
        Ok(e)
    }
    // ANCHOR_END: parse_atom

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
    ///   `>`, which makes it an implication arrow.
    ///   (Nothing to check before it: here the character before is always the
    ///   end of an operand.)
    /// - `!` followed by `=`: the programmer's `!=`, with the caret
    ///   on the `!`.
    /// - a name, constant, `(`, `~` or a lone `!`: two operands in a row,
    ///   "expected an operator", with the hint [`Parser::missing_operator`]
    ///   picks.
    /// - an error token from the lexer: its own message.
    ///
    /// The `==` error's column is on the *second* `=`, which is what
    /// `a == b` gives (the first `=` names an output). In `y = a == b` the
    /// first `=` is already wrong, and I report the `==` error on it rather
    /// than the stray-`=` one, because the user clearly typed a comparison.
    // ANCHOR: end_operand
    fn end_operand(&self, open: Option<usize>) -> Result<(), Error> {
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
            (Tok::Bad(c), _) => bad_char(c, col, self.byte(t.at + c.len_utf8())),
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
            (Tok::Ident(_), _) if top && self.peek(1).tok == Tok::Eq => {
                "separate outputs with ;, e.g. 's = a^b; co = a&b'".to_owned()
            }
            (Tok::Const(_), Some(_)) => "the constants are the single digits 0 and 1".to_owned(),
            (Tok::Ident(name), Some('0')) if name.starts_with('x') => {
                "the constants are the single digits 0 and 1; there's no hex".to_owned()
            }
            (Tok::Ident(name), Some(d)) => {
                format!("names start with a letter: write '{name}{d}', not '{d}{name}'")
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
    ///   whichever operator it was.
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
    /// operator, so the hint names the one to use instead.
    /// Where an output starts, a `)` that closes nothing gets the
    /// "unexpected ')'" (`()` is an empty group, and after an operator the
    /// operator's hint says more), and an `=` is a missing output name, not
    /// a missing operand.
    // ANCHOR: operand_error
    fn operand_error(&self) -> Error {
        let t = self.peek(0);
        let col = self.col(t.at);
        let doubled = |c: u8| t.at.checked_sub(1).and_then(|i| self.byte(i)) == Some(c);
        let before = self.next.checked_sub(1).and_then(|i| self.toks.get(i));
        let starts_output = matches!(before.map(|t| t.tok), None | Some(Tok::Semi));
        match t.tok {
            Tok::Bad(c) => return bad_char(c, col, self.byte(t.at + c.len_utf8())),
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
        let hint = match before.map(|t| t.tok) {
            Some(Tok::Op(op)) => format!("'{op}' needs a signal on each side, e.g. 'a {op} b'"),
            Some(Tok::Not(op)) => format!("'{op}' needs a signal after it, e.g. '{op}a'"),
            Some(Tok::Eq) => "put a formula after '=', e.g. 'y = a & b'".to_owned(),
            _ if t.tok == Tok::Semi => "remove this ';': there's no formula before it".to_owned(),
            Some(Tok::LParen) => "put a formula inside the ( ), e.g. '(a & b)'".to_owned(),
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
fn syntax(col: usize, msg: String, hint: impl Into<String>) -> Error {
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
/// The `n<digits>` names are the names every report gives the chip's internal wires (see
/// `Netlist::net_name`): the output of gate 3 is `n3`. If an input could
/// be called `n3` too, two different wires would print with one label, and
/// a line like `planted: net n3 stuck at 0` could mean either. The checks
/// themselves compare net numbers, not names, so they'd still be right;
/// it's the report that would lie, and the report is what a reader trusts.
/// Renaming the internal wires instead would change every drawing and test
/// row already written down, so the parser gives these few names up.
fn reserved(name: &str, col: usize) -> Result<(), Error> {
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
        format!("'{name}' at column {col} is reserved: n0, n1, ... name the chip's internal wires"),
        format!("rename it, e.g. 'x{digits}'"),
    ))
}

/// "unexpected 'X' at column N", with `X` quoted by the rule in
/// [`quote_char`].
fn unexpected(c: char, col: usize, hint: &str) -> Error {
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
        // The only other caller passes '='.
        _ => "'==' is not an operator here: for equal write ~(a ^ b)",
    };
    unexpected(op, col, hint)
}
// ANCHOR_END: programmer_op

/// The hint for an arrow (`->`, `=>`, `→`, `⇒`): there's no implication
/// operator, so it names the formula that computes one.
const IMPLIES: &str = "there's no implication operator: for a -> b write ~a | b";
/// The hint for a double arrow (`<->`, `↔`, `⇔`), likewise.
const IFF: &str = "there's no equivalence operator: for a <-> b write ~(a ^ b)";

/// The error for a character the language doesn't use at all.
///
/// The message always says which character it was; the hint guesses what
/// the user meant:
///
/// - Uppercase letters: names are lowercase. I also give this hint for a
///   digit from 2 to 9 or an `_` where a name would start: those characters
///   are allowed *inside* names, so the general hint ("formulas use a-z
///   0-9 _ ...") would contradict the error, while the lowercase one says
///   what's wrong: a name starts with a-z.
/// - `+`, `*` and `'`: OR, AND and NOT in other notations, and `¬ ∧ ∨ ⊕`,
///   the textbook symbols. Arrows (`->`, `=>`, `<->`, `→`, `⇔`) get the
///   formula that computes them, since there's no implication operator.
///   `next` is the byte after `c`, which tells `->` from a lone `-`.
/// - A letter outside ASCII (`é`, or a Cyrillic `а` that looks exactly like
///   a Latin `a`): names use the plain letters a-z.
/// - Typographic quotes and the non-breaking space: what copy-paste from a
///   document brings in. The non-breaking space gets named in words, since
///   quoting it would show a blank.
/// - Anything else: the list of characters a formula can use.
// ANCHOR: bad_char
fn bad_char(c: char, col: usize, next: Option<u8>) -> Error {
    let hint = match c {
        'A'..='Z' | '2'..='9' | '_' => "names are lowercase: a-z, then a-z 0-9 _ (max 8 chars)",
        '+' => "'+' is not an operator here: use | for OR",
        '*' => "'*' is not an operator here: use & for AND",
        '-' if next == Some(b'>') => IMPLIES,
        '>' | '\u{2192}' | '\u{21d2}' => IMPLIES,
        '<' | '\u{2194}' | '\u{21d4}' => IFF,
        '-' => "'-' is not an operator here: for NOT write ~a",
        '\u{ac}' => "'¬' is NOT in logic notation: write ~a",
        '\u{2227}' => "'∧' is AND in logic notation: write &",
        '\u{2228}' => "'∨' is OR in logic notation: write |",
        '\u{2295}' => "'⊕' is XOR in logic notation: write ^",
        // A quote as the very first character means the shell passed the
        // quotes through, which is what cmd does with single quotes; one
        // after a name is the maths habit of writing a' for NOT a.
        '\'' if col == 1 => {
            "the quotes reached tapeout, so your shell kept them; in cmd use \"...\""
        }
        // A leading `"` is the same mistake one level deeper: quotes nested
        // inside quotes, like PowerShell's '"a&b"'. No shell strips the
        // inner pair, so the fix is one pair, not a different kind.
        '"' if col == 1 => {
            "the quotes reached tapeout, so your shell kept them; quote the formula only once"
        }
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

/// The number of truth-table rows over `k` inputs, 2^k, or `None` when a
/// `u32` row number can't hold them (32 inputs or more). Every design that
/// gets past `parse` has at most 4 inputs, so `None` only reaches code that
/// built an impossible design by hand, which then gets a harmless answer
/// instead of an overflow panic.
pub(crate) fn row_count(k: usize) -> Option<u32> {
    u32::try_from(k).ok().and_then(|k| 1u32.checked_shl(k))
}

#[cfg(test)]
mod tests {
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

    /// `~` binds tightest, then `&`, then `^`, then `|`, as in C
    /// and Rust. A judge's first "ambiguous" probe is `a | b & c`.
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

    /// Nothing to parse is an `expected operand` error whose caret
    /// sits at the end of the input, after any spaces.
    #[test]
    fn rejects_empty() {
        assert_eq!(col(""), 1);
        assert_eq!(col("   "), 4);
        assert_eq!(col("y ="), 4);
    }

    /// A dangling operator points just past itself.
    #[test]
    fn rejects_trailing_op() {
        assert_eq!(col("a &"), 4);
    }

    /// Uppercase and non-ASCII letters are refused at their own
    /// character column (`é` is 2 bytes but 1 column).
    #[test]
    fn rejects_uppercase_and_unicode() {
        assert_eq!(col("A & b"), 1);
        assert_eq!(col("a & é"), 5);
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

    /// 258 bytes is over the 256-byte limit, and the error says
    /// how long the input was.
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

    /// The length limit counts bytes (what the shell hands us),
    /// while columns count characters.
    #[test]
    fn len_counts_bytes_not_chars() {
        assert_eq!(col(&"é".repeat(128)), 1);
        assert_eq!(parse(&"é".repeat(129)), Err(Error::TooLong { len: 258 }));
    }

    /// 33 levels of `(` is too deep, and 100,000 `(` is refused
    /// by the length check before the parser ever sees it.
    #[test]
    fn rejects_too_deep() {
        let deep = format!("{}a{}", "(".repeat(33), ")".repeat(33));
        assert_eq!(parse(&deep), Err(Error::TooDeep));
        assert_eq!(
            parse(&"(".repeat(100_000)),
            Err(Error::TooLong { len: 100_000 })
        );
    }

    /// A 256-byte chain of `~` is `TooDeep`, not a stack overflow.
    /// The parser counts depth before it nests, so this holds on Windows's
    /// 1 MB main-thread stack too.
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
    }

    /// (formula, column, message, hint) for [`notation_hints`].
    // One row per line reads as the table it is; rustfmt would split every
    // long row over six lines.
    #[rustfmt::skip]
    const NOTATIONS: [(&str, usize, &str, &str); 33] = [
        ("a + b", 3, "unexpected '+' at column 3", "'+' is not an operator here: use | for OR"),
        ("a * b", 3, "unexpected '*' at column 3", "'*' is not an operator here: use & for AND"),
        ("a'", 2, "unexpected \"'\" at column 2", "use ~a for NOT"),
        ("a - b", 3, "unexpected '-' at column 3", "'-' is not an operator here: for NOT write ~a"),
        ("A & b", 1, "unexpected 'A' at column 1", "names are lowercase: a-z, then a-z 0-9 _ (max 8 chars)"),
        ("a && b", 4, "unexpected '&' at column 4", "'&&' is not an operator here: use a single & for AND"),
        ("a || b", 4, "unexpected '|' at column 4", "'||' is not an operator here: use a single | for OR"),
        ("a == b", 4, "unexpected '=' at column 4", "'==' is not an operator here: for equal write ~(a ^ b)"),
        ("a != b", 3, "unexpected '!' at column 3", "'!=' is not an operator here: for not-equal write a ^ b"),
        ("y = (a & n3) | ~c", 10, "'n3' at column 10 is reserved: n0, n1, ... name the chip's internal wires", "rename it, e.g. 'x3'"),
        ("n12 = a & b", 1, "'n12' at column 1 is reserved: n0, n1, ... name the chip's internal wires", "rename it, e.g. 'x12'"),
        ("a & false", 5, "'false' at column 5 is reserved: the constants are 0 and 1", "write 0 for false"),
        ("y = true | a", 5, "'true' at column 5 is reserved: the constants are 0 and 1", "write 1 for true"),
        ("not a", 5, "expected an operator at column 5", "'not' is a name here: for NOT write ~, e.g. '~a'"),
        ("a and b", 3, "expected an operator at column 3", "'and' is a name here: for AND write &, e.g. 'a & b'"),
        ("a or b", 3, "expected an operator at column 3", "'or' is a name here: for OR write |, e.g. 'a | b'"),
        ("a xor b", 3, "expected an operator at column 3", "'xor' is a name here: for XOR write ^, e.g. 'a ^ b'"),
        ("nand(a & b)", 5, "expected an operator at column 5", "'nand' is a name here: for NAND write ~(a & b)"),
        ("nor(a | b)", 4, "expected an operator at column 4", "'nor' is a name here: for NOR write ~(a | b)"),
        ("y=a&b z=a|b", 7, "expected an operator at column 7", "separate outputs with ;, e.g. 's = a^b; co = a&b'"),
        ("¬a", 1, "unexpected '¬' (U+00AC) at column 1", "'¬' is NOT in logic notation: write ~a"),
        ("a ∧ b", 3, "unexpected '∧' (U+2227) at column 3", "'∧' is AND in logic notation: write &"),
        ("a ∨ b", 3, "unexpected '∨' (U+2228) at column 3", "'∨' is OR in logic notation: write |"),
        ("a ⊕ b", 3, "unexpected '⊕' (U+2295) at column 3", "'⊕' is XOR in logic notation: write ^"),
        ("a -> b", 3, "unexpected '-' at column 3", "there's no implication operator: for a -> b write ~a | b"),
        ("a & -> b", 5, "unexpected '-' at column 5", "there's no implication operator: for a -> b write ~a | b"),
        ("y = a => b", 7, "unexpected '=' at column 7", "there's no implication operator: for a -> b write ~a | b"),
        ("a ⇒ b", 3, "unexpected '⇒' (U+21D2) at column 3", "there's no implication operator: for a -> b write ~a | b"),
        ("a <-> b", 3, "unexpected '<' at column 3", "there's no equivalence operator: for a <-> b write ~(a ^ b)"),
        ("a ⇔ b", 3, "unexpected '⇔' (U+21D4) at column 3", "there's no equivalence operator: for a <-> b write ~(a ^ b)"),
        ("a & 10", 6, "expected an operator at column 6", "the constants are the single digits 0 and 1"),
        ("a ^ 0x1", 6, "expected an operator at column 6", "the constants are the single digits 0 and 1; there's no hex"),
        ("\u{430}&b", 1, "unexpected '\u{430}' (U+0430) at column 1", "names use the plain letters a-z: retype this one"),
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

    /// A variable missing from `vars` reads as 0. Synthesis folds
    /// `a & 0` away, and the comparison with the folded netlist relies on it.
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

    /// With two or more outputs every one needs a
    /// name, or the chip would have two pins called `out`. The caret goes
    /// on the first token of the unnamed formula.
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

    /// One output can't read another. `s` is an output, so `co`
    /// can't use it as an input; outputs are separate formulas over shared
    /// inputs, not a chain.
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

    /// A `;` after the last output is allowed, as in most
    /// languages that use it as a separator.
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

    /// A full adder parses as two named outputs over three
    /// shared inputs, in source order.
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

    /// Hostile characters are quoted as code points in the message, and the
    /// column counts characters: the emoji is 4 bytes but 1 column.
    #[test]
    fn characters_quoted_safely_in_messages() {
        let cases = [
            ("a & \u{1b}[2J", "unexpected U+001B at column 5"),
            ("a\u{202e}b", "unexpected U+202E at column 2"),
            ("\0", "unexpected U+0000 at column 1"),
            ("a\u{b}& b", "unexpected U+000B at column 2"),
            ("a\u{3000}& b", "unexpected U+3000 at column 2"),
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
            ("2a", 1, "unexpected '2' at column 1"),
            ("_a", 1, "unexpected '_' at column 1"),
            ("aB", 2, "unexpected 'B' at column 2"),
            ("12", 2, "unexpected '2' at column 2"),
        ] {
            assert_eq!(err(src), (c, msg.to_owned(), hint.to_owned()), "{src}");
        }
        // `1` and `0` are constants, so `10` is two operands in a row.
        assert_eq!(err("10").1, "expected an operator at column 2");
    }

    /// `==` after an operand is the comparison too, with the
    /// caret on its first `=`, while `!` and `=` apart are not `!=`.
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
    /// the name that were typed. A digit after a space is two operands with
    /// no operator, and keeps the operator hint.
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
}
