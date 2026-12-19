//! Errors: every way tapeout can say no, worded for the person who typed the
//! formula.
//!
//! A chip-design tool spends most of its life refusing things. Real flows
//! refuse a netlist (the list of gates and the wires between them) that breaks
//! a design rule, a layout whose wires don't match its schematic, a cell
//! library that's missing a gate. tapeout is small, but it refuses for the same
//! two kinds of reason, and I keep them apart from the start:
//!
//! - **Your input is wrong** (exit code 1): the formula doesn't parse, it's too
//!   long, it nests too deeply, it uses five inputs where the limit is four.
//!   You can fix these, so every one of them comes with a hint that says how.
//! - **tapeout is wrong** (exit code 2): the layout I drew fails my own design
//!   rule check ([`Error::Drc`]), or it isn't wired the way the netlist says
//!   or doesn't compute the formula ([`Error::Lvs`]). That's a bug in my
//!   code, never in yours, and the CLI says so, with a line to reproduce it.
//!   A failed `verify` and a `--break` fault that no check caught are exit 2
//!   for the same reason.
//!
//! # One enum for the whole crate
//!
//! I use a single [`Error`] enum for every stage instead of one error type
//! per module. The CLI has exactly one job with an error: print it and pick an
//! exit code. With one enum that's one `match`, and the compiler makes me
//! decide the exit code of every new variant the moment I add it, because
//! [`Error::exit_code`] matches without a wildcard. The alternative, a
//! `Box<dyn Error>` or per-stage types wrapped at the top, would let a new
//! failure slip through with a default exit code nobody chose.
//!
//! # Display is the message, without the `error: ` prefix
//!
//! `Display` gives the text that goes after `error: ` on the first line, and
//! [`Error::hint`] gives the text after `hint: ` on the last line. The CLI
//! adds both prefixes and, for errors that carry a column, the echoed input
//! with a caret under that column. I keep the prefix out of the library
//! because that's the Rust convention for error messages (lowercase, no
//! prefix, no trailing period), and because then the message is plain data:
//! the CLI decides how a line starts, and the tests compare messages
//! directly.
//!
//! The README and the book quote the wording word for word, so the tests pin
//! every text exactly. If I change a message, a test fails, and that's how I
//! remember the README.
//!
//! # Characters inside messages
//!
//! Some messages quote the character that went wrong. A hostile input can
//! hold anything: an escape character that clears the terminal, a
//! right-to-left override that flips the rest of the line, a zero-width space
//! you can't see. The private `quote_char` decides how each one is shown:
//! anything a terminal would act on or hide goes into the message as its
//! code point (`U+202E`), never as the raw character.

use crate::drc::Violation;
use crate::parse::{MAX_DEPTH, MAX_INPUTS, MAX_LEN, MAX_NAME};
use crate::synth::MAX_GATES;
use std::fmt;

/// The hint for `verify` where the command can't be: after a flag or `--`,
/// where it reads as formula text. The CLI gives it to a parse error there too.
pub const VERIFY_FIRST: &str = "verify runs the self-checks only as the first word: tapeout verify";

/// The start of every message that says tapeout refused its own work, the
/// first line of the CLI's exit-2 block.
const REJECTED: &str = "tapeout rejected its own layout:";

/// Everything that can go wrong, from a typo in the formula to a bug in my
/// own layout.
///
/// The enum holds what the parser, synthesis, the command line and the two
/// layout checkers can report. Later stages (`verify`, `--break`) add their
/// variants here, each with its exit code in [`Error::exit_code`].
///
/// Columns, wherever a variant has one, are 1-based **character** columns
/// counted from the start of the whole input, newlines included. The CLI
/// echoes the input on one line and puts a caret under that column, so
/// "column" here means "how many characters to step over", not a byte offset
/// and not a line-and-column pair.
///
/// I derive `PartialEq` so tests can compare whole errors
/// (`assert_eq!(parse(s), Err(Error::TooDeep))`), which pins every field at
/// once instead of matching on a variant and forgetting to check the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A syntax error, with the column where it was found.
    ///
    /// This one variant covers every "the text isn't a formula" case: a
    /// missing operand, an unbalanced parenthesis, a stray character, an
    /// operator from another language (`&&`, `!=`), the naming rules for
    /// designs with several outputs. They differ only in their wording, so I
    /// keep the wording in the variant rather than inventing a variant for
    /// each text.
    Parse {
        /// The 1-based character column the caret points at.
        ///
        /// Usually that's the offending character. For an error at the end
        /// of the input (`a &`), it's one past the last character, so the
        /// caret sits just after the text, where the missing piece belongs.
        col: usize,
        /// The complete error line after `error: `, column included.
        ///
        /// I store the finished sentence instead of a message without the
        /// column, because the column doesn't always sit at the end:
        /// "expected ')' at column 7 to close '(' at column 1" has two of
        /// them.
        msg: String,
        /// The hint line after `hint: `.
        ///
        /// Every `Parse` error the parser builds carries `Some` hint; the
        /// README promises that every user error says how to fix it. It's an
        /// `Option` only so that it shares one match arm with `Usage`'s hint,
        /// which can be `None` (see `Error::hint`).
        hint: Option<String>,
    },
    /// The formula is longer than [`MAX_LEN`] bytes.
    ///
    /// I count bytes, not characters, because bytes are what the operating
    /// system handed me and what costs memory and time. It's also the first
    /// check, before a single character is looked at: 100,000 `(` is
    /// refused here in constant time instead of being parsed.
    TooLong {
        /// The length of the input in bytes, whatever its size.
        len: usize,
    },
    /// Parentheses and NOTs nest more than [`MAX_DEPTH`] levels deep.
    ///
    /// The parser counts depth before it nests, so the 33rd `(` is refused
    /// without ever recursing past the limit (100,000 of them never get that
    /// far: [`Error::TooLong`] refuses them first). A chain of `~` is read
    /// with a loop, but each `~` still counts a level, so 255 of them are
    /// refused too, before they become a tree that deep for the stages after
    /// the parser, which recurse over it.
    TooDeep,
    /// A name is longer than [`MAX_NAME`] characters.
    ///
    /// Input and output names end up as pin labels next to the drawn chip,
    /// and the terminal drawing has room for short labels only.
    IdentTooLong {
        /// The 1-based character column where the name starts.
        col: usize,
        /// The name's length in characters (names are ASCII, so also bytes).
        len: usize,
    },
    /// The design reads more than [`MAX_INPUTS`] distinct inputs.
    ///
    /// Four inputs means at most 2^4 = 16 truth-table rows, and every check
    /// in tapeout (LVS, the factory test search) tries every row. That's what
    /// makes the checks proofs instead of samples, and it's why the limit is
    /// four and not forty.
    TooManyInputs {
        /// Every input name the design uses, sorted, so the message lists
        /// them all and the user can see which one to drop.
        names: Vec<String>,
    },
    /// An output's name is also used as an input.
    ///
    /// In the drawn chip every name is a pin. An output named `a` next to an
    /// input named `a` would be two different pins with one label, and the
    /// layout checks would have no way to say which one a wire belongs to.
    NameClash {
        /// The name used twice.
        name: String,
        /// `true` when the output wasn't named at all and got the default
        /// name `out`, so the clash is with a name the user never wrote.
        /// The message and hint differ in that case: the fix is to name the
        /// output, not to rename it.
        default_output: bool,
        /// The column of the output's name, for the caret under it; `None`
        /// exactly when `default_output` is set, since the default name
        /// isn't anywhere in the formula.
        col: Option<usize>,
    },
    /// The command line itself is wrong: an unknown option, a flag with a
    /// value it doesn't take, no formula at all.
    ///
    /// These are the CLI's mistakes to report, not the parser's, but they
    /// live in the same enum so `main` has one path from any error to its
    /// text, hint and exit code.
    Usage {
        /// The whole error text, e.g. `unknown option '--frobnicate'`
        /// followed by the usage on the lines after it.
        msg: String,
        /// The `hint:` line. `None` only for the bare no-arguments usage,
        /// where the usage text already says everything.
        hint: Option<String>,
    },
    /// Writing the output failed for a reason other than a closed pipe, for
    /// example a full disk (`> /dev/full`). The string is the OS's own
    /// description. A closed pipe is not an error at all: the reader has
    /// everything it wanted, so tapeout exits 0.
    Io(String),
    /// The formula needs more than [`MAX_GATES`] gates after synthesis.
    ///
    /// I count the gates synthesis really emits, after constant folding and
    /// after the dynamic program has picked the cheapest mix of NAND, NOR,
    /// XOR and INV, summed over every output. So the number in the message is
    /// the size the chip would have had, not a guess from the formula's
    /// length: `a&b|c&d|a&c|b&d|a&d|b&c` reads as 11 operators and needs 13
    /// gates.
    TooLarge {
        /// How many gates the design needed, always above [`MAX_GATES`].
        gates: usize,
    },
    /// An output folds to a constant 0 or 1, so the chip would have no gate
    /// to build for it.
    ///
    /// A constant output is a wire tied to the supply or to ground.
    /// Production chips do that with "tie cells", which my four-cell library
    /// doesn't have, and a chip with nothing on it gives placement, routing
    /// and the factory test nothing to do. So I refuse it here, with the
    /// value, rather than draw an empty die. Synthesis only notices constants
    /// that folding finds (`a & 0`, `1`); a tautology such as `a | ~a` is not
    /// detected and becomes 2 real gates.
    Constant {
        /// The output's name when the design has two or more outputs or its
        /// one output has a name other than the default `out`, so the
        /// message can say which one; `None` for a single `out`, where the
        /// name would only be noise.
        output: Option<String>,
        /// The value the output is stuck at.
        value: bool,
        /// `false` when the formula was a bare `0` or `1`; `true` when it held
        /// an input and only folded to a constant (`a & 0`). The hints
        /// differ: the first needs an input, the second needs to know its
        /// input cancelled out.
        simplified: bool,
    },
    /// An output is just one of the inputs, passed straight through, so the
    /// chip would have no gate to build for it.
    ///
    /// That happens for a bare name (`a`) and for anything that folds down to
    /// one (`~~a`, `a & 1`, `a ^ 0`). A bare name is often a shell accident:
    /// typed unquoted, `a&b` loses everything after the `a` to the shell,
    /// which reads `&` as its own operator and runs `tapeout a` in the
    /// background. The two cases get different hints, which is what
    /// `simplified` is for.
    JustWire {
        /// The output's name, as in [`Error::Constant`]: `None` for a single
        /// output left with the default name.
        output: Option<String>,
        /// The input the output reduces to.
        input: String,
        /// `true` when the output's formula held an operator or a constant
        /// and only folded down to the wire (`~~a`, `a&1`); `false` when it
        /// was the bare name. Only the hint depends on it: the shell-quoting
        /// advice fits a bare name, and would only confuse someone who typed
        /// `~~a` on purpose.
        simplified: bool,
        /// Whether the formula text was more than one bare name (`(a)`,
        /// `a;`, `y = a`): a bracket, `;`, `=` or space reached me, so the
        /// shell kept the text, and the hint asks for a gate, not quotes.
        quoted: bool,
    },
    /// The layout I drew breaks my own wiring rules: DRC (design rule
    /// checking: no shorts, no breaks, no stray metal) found at least one
    /// violation.
    ///
    /// The router is built so that this can't happen, so when it does, it's
    /// a bug in tapeout, never something the user typed: exit 2. I keep the
    /// whole list, sorted the way [`crate::drc::drc`] returns it, although the
    /// message shows only the first violation and the count. The list is the
    /// evidence, and a test or the `--break` report can read all of it.
    Drc(Vec<Violation>),
    /// The layout passed DRC but doesn't match the netlist or the formula:
    /// LVS ([`crate::lvs`]) found a difference.
    ///
    /// The string is LVS's own line, `structural: ...` or `functional: ...`
    /// (see [`crate::lvs::lvs`] for both forms). Like [`Error::Drc`], it's a
    /// bug in tapeout, so it exits 2.
    Lvs(String),
    /// `tapeout verify` found a design that failed one of its checks. The
    /// report on stdout has already named the case, its formula and the
    /// check; this error carries what the stderr block needs to reproduce the
    /// run. A failure there is a bug in tapeout, so it exits 2.
    VerifyFailed {
        /// The design count the run was asked for.
        count: u64,
        /// The seed the run drew its designs from.
        seed: u64,
    },
    /// `--break KIND` found no place in this formula's chip to plant that kind
    /// of fault: a one-input formula has no two inputs to short, a lone
    /// inverter no two-input gate to swap. The user's to fix by picking
    /// another formula, so it exits 1.
    BreakNotApplicable {
        /// The `--break` kind: one of `plant::KINDS` from the CLI, which
        /// checks the word first; [`crate::plant::plant`] called directly
        /// with an unknown kind also lands here.
        kind: String,
    },
    /// `--break KIND` found a place to plant its fault, then couldn't find
    /// that place again in the chip it built: the site search and the layout
    /// disagree about where things are. Nothing a user types can cause that,
    /// so it exits 2. It used to fall back on the exit-1 "no site" error,
    /// which blamed the formula and claimed there was no site when one had
    /// just been found.
    BreakSiteLost {
        /// The `--break` kind whose site went missing.
        kind: String,
    },
    /// A fault `--break` planted passed every check. That would mean a
    /// checker missed a real defect, a bug in tapeout, so it exits 2.
    BreakNotCaught {
        /// The `--break` kind that slipped through.
        kind: String,
    },
}

impl Error {
    /// The process exit code for this error: 1 for a problem in the user's
    /// input, 2 for a bug in tapeout itself.
    ///
    /// Synthesis's three errors are the user's to fix, like the parser's: a
    /// formula that needs too many gates, or that leaves nothing to build, is
    /// a property of the formula, not a fault in tapeout. The two checkers'
    /// errors are mine: the user gave a good formula, and I drew a bad chip
    /// for it. I match each variant by name, with no `_` arm, so adding a
    /// variant without deciding its exit code doesn't compile.
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Parse { .. }
            | Error::TooLong { .. }
            | Error::TooDeep
            | Error::IdentTooLong { .. }
            | Error::TooManyInputs { .. }
            | Error::NameClash { .. }
            | Error::Usage { .. }
            | Error::Io(_)
            | Error::TooLarge { .. }
            | Error::Constant { .. }
            | Error::JustWire { .. }
            | Error::BreakNotApplicable { .. } => 1,
            Error::Drc(_)
            | Error::Lvs(_)
            | Error::VerifyFailed { .. }
            | Error::BreakSiteLost { .. }
            | Error::BreakNotCaught { .. } => 2,
        }
    }

    /// The text of the `hint:` line: one sentence saying how to fix the
    /// input, or `None` if there's nothing useful to say.
    ///
    /// The texts are fixed and quoted in the README. A `Parse` error carries
    /// its own hint, because the parser is the only place that knows which
    /// of its few dozen mistakes it saw, and a `Usage` error carries the one
    /// the CLI chose; every other variant's hint depends only on the
    /// variant's fields, so it lives here.
    pub fn hint(&self) -> Option<String> {
        let hint = match self {
            Error::Parse { hint, .. } | Error::Usage { hint, .. } => return hint.clone(),
            // A write failure exits 1 like bad input, and exit 1 promises a
            // hint, so it gets one: the fix is in where the output goes, not
            // in the formula.
            Error::Io(_) => "check the disk, or the file or pipe the output goes to",
            // There's nothing to hint for a layout I got wrong: the formula
            // was fine, and a hint would suggest otherwise. The CLI prints a
            // repro line and a report link instead.
            Error::Drc(_)
            | Error::Lvs(_)
            | Error::VerifyFailed { .. }
            | Error::BreakSiteLost { .. }
            | Error::BreakNotCaught { .. } => return None,
            Error::BreakNotApplicable { kind } => break_hint(kind),
            Error::JustWire { .. } | Error::Constant { .. } | Error::TooLarge { .. } => {
                return self.synth_hint();
            }
            Error::TooLong { .. } => {
                "4 inputs and 8 gates fit: shorten names, drop spaces or repeated terms"
            }
            Error::TooDeep => "remove redundant ( ) or ~~ pairs",
            Error::IdentTooLong { .. } => "use a shorter name, e.g. 'a1'",
            Error::TooManyInputs { .. } => {
                "4 inputs keep every proof exhaustive (2^4 = 16 rows); see \"Why the limits\""
            }
            Error::NameClash {
                default_output: false,
                ..
            } => "rename the output; an output can't be an input or feed another output",
            Error::NameClash {
                default_output: true,
                ..
            } => "name the output, e.g. 'y = out & a'",
        };
        Some(hint.to_owned())
    }

    /// The hints for the errors synthesis raises: a bare wire, a constant,
    /// too many gates. Two of them quote what the formula became, so they
    /// are built here rather than picked from fixed text.
    fn synth_hint(&self) -> Option<String> {
        let hint = match self {
            // The only hint that quotes a name: it tells someone who typed
            // `~~a` on purpose what their formula became.
            Error::JustWire {
                input,
                simplified: true,
                ..
            } => {
                return Some(format!(
                    "it simplifies to input {input}; use a formula with a gate, e.g. 'a & b'"
                ));
            }
            // Quoted text: the shell kept it, so the fix is a gate.
            Error::JustWire {
                simplified: false,
                quoted: true,
                ..
            } => "an output needs at least one gate; use a formula with a gate, e.g. 'a & b'",
            // `tapeout --no-color verify` and `tapeout -- verify` reach the
            // parser as the formula `verify`. Nothing was lost to the shell
            // there; the word was just in the wrong place.
            Error::JustWire {
                input,
                simplified: false,
                ..
            } if input == "verify" => VERIFY_FIRST,
            Error::JustWire {
                simplified: false, ..
            } => "if you typed & | ( ) unquoted, the shell ate them: tapeout '(a&b)|~c'",
            Error::TooLarge { .. } => {
                "drop a term (repeats count too); majority 'a&b | a&c | b&c' is 6 gates"
            }
            Error::Constant {
                value,
                simplified: true,
                ..
            } => {
                return Some(format!(
                    "it simplifies to always {}; use one whose output can change, e.g. 'a & b'",
                    u8::from(*value)
                ));
            }
            Error::Constant { .. } => "give it at least one input, e.g. 'a & b'",
            _ => return None,
        };
        Some(hint.to_owned())
    }
}

impl fmt::Display for Error {
    /// Writes the error line without its `error: ` prefix (see the module
    /// docs for why the prefix belongs to the CLI).
    ///
    /// Where a message names a limit, I format the limit from its constant
    /// in `parse` or `synth`, so the number in the message is the number the
    /// check used.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Parse { msg, .. } | Error::Usage { msg, .. } => f.write_str(msg),
            Error::TooLong { len } => {
                write!(f, "formula is {len} bytes; the limit is {MAX_LEN}")
            }
            Error::TooDeep => write!(
                f,
                "nesting deeper than {MAX_DEPTH} (parentheses and ~ both count)"
            ),
            Error::IdentTooLong { col, len } => write!(
                f,
                "name at column {col} is {len} characters long; the limit is {MAX_NAME}"
            ),
            Error::TooManyInputs { names } => write!(
                f,
                "{} inputs ({}); the limit is {MAX_INPUTS}",
                names.len(),
                input_list(names)
            ),
            // A named output always has a column and the default name never
            // does, so the column alone says which clash it is.
            Error::NameClash {
                name,
                col: Some(col),
                ..
            } => write!(f, "output name '{name}' at column {col} is also an input"),
            Error::NameClash { name, .. } => {
                write!(f, "input '{name}' clashes with the default output name")
            }
            Error::Io(reason) => write!(f, "could not write output: {reason}"),
            Error::TooLarge { gates } => {
                write!(f, "too large: {gates} gates (max {MAX_GATES})")
            }
            // A constant prints as the digit the formula would use for it,
            // 0 or 1, not as `false`/`true`: the user wrote formulas, not
            // Rust. Without a name worth printing (one output left as the
            // default `out`), the sentence changes shape; `y = a & 0` still
            // gets "output y".
            Error::Constant { output, value, .. } => {
                let bit = u8::from(*value);
                match output {
                    None => write!(f, "constant output (always {bit}): nothing to fabricate"),
                    Some(name) => write!(f, "output {name} is always {bit}: nothing to fabricate"),
                }
            }
            Error::JustWire { output, input, .. } => match output {
                None => write!(f, "output is just input {input}: nothing to fabricate"),
                Some(name) => write!(
                    f,
                    "output {name} is just input {input}: nothing to fabricate"
                ),
            },
            // The count and the first violation; `drc_summary` says how.
            Error::Drc(found) => f.write_str(&drc_summary(found)),
            Error::Lvs(line) => write!(f, "{REJECTED} LVS {line}"),
            Error::VerifyFailed { .. } => {
                f.write_str("verify failed; the 'failed:' line above says where")
            }
            Error::BreakNotApplicable { kind } => f.write_str(&no_site(kind)),
            Error::BreakSiteLost { kind } => write!(
                f,
                "--break {kind} found a place to plant the fault, then lost track of it in the layout"
            ),
            Error::BreakNotCaught { kind } => {
                write!(f, "the planted {kind} was not caught by any check")
            }
        }
    }
}

// ANCHOR: is_invisible
/// Whether a character would mislead if printed as itself: a control
/// character, any whitespace but a plain space, or one of the invisible
/// formatting characters (soft hyphen, zero-width spaces and joiners, the
/// bidirectional overrides and isolates, the byte-order mark, the tag
/// characters), the characters that draw as blank (the Hangul fillers, the
/// blank braille cell), and the zero-width ones that attach to the
/// character before them (the combining-mark blocks, the Khmer inherent
/// vowels, variation selectors).
///
/// Two places print user text and both use this: the error message names
/// such a character by code point (`U+202E`), and the CLI's echo of the
/// formula shows it as `?`. A right-to-left override printed as itself would
/// reverse the rest of the line on screen, and a zero-width space or a
/// combining accent would make the caret point one glyph off.
///
/// # Examples
///
/// ```
/// use tapeout::error::is_invisible;
/// assert!(is_invisible('\u{202e}') && is_invisible('\u{a0}') && is_invisible('\t'));
/// assert!(!is_invisible(' ') && !is_invisible('é'));
/// ```
#[must_use]
pub fn is_invisible(c: char) -> bool {
    // shortcut: a hand-picked list, not the whole Unicode `Cf` table (std
    // has none); if someone finds an invisible character it misses, I add
    // its range here and to the test.
    c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(
            c,
            '\u{ad}'
                | '\u{300}'..='\u{36f}'
                | '\u{61c}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180e}'
                | '\u{1ab0}'..='\u{1aff}'
                | '\u{1dc0}'..='\u{1dff}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206f}'
                | '\u{20d0}'..='\u{20ff}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{fe20}'..='\u{fe2f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e007f}'
                | '\u{e0100}'..='\u{e01ef}'
        )
}
// ANCHOR_END: is_invisible

/// The first line of a DRC rejection: the count, then the first violation
/// in DRC's order (top-left first), in the same `SHORT at x=2 y=0: ...` form
/// the `--break` report uses. One violation gets the singular and no
/// "first". An empty list can't come out of `signoff`, but it still prints a
/// true sentence rather than panicking.
fn drc_summary(found: &[Violation]) -> String {
    let count = found.len();
    let s = if count == 1 { "" } else { "s" };
    let mut text = format!("{REJECTED} DRC found {count} violation{s}");
    if let Some(v) = found.first() {
        let lead = if count == 1 { ":" } else { "; first:" };
        let (rule, x, y) = (v.rule.label(), v.x, v.y);
        text.push_str(&format!("{lead} {rule} at x={x} y={y}: {}", v.detail));
    }
    text
}

/// The names in the too-many-inputs message: all of them up to five, or
/// the first four and `...`. `a&b&...&z` names 26 inputs, and listing them
/// all ran the line to 86 columns; five 8-character names still fit 80.
fn input_list(names: &[String]) -> String {
    match names.get(..4).filter(|_| names.len() > 5) {
        Some(four) => format!("{} ...", four.join(" ")),
        None => names.join(" "),
    }
}

/// The hint for `--break KIND` on a formula with no site for it: a formula
/// that has one, or the command that shows it.
fn break_hint(kind: &str) -> &'static str {
    match kind {
        "swap" => "use a formula with & | or ^ over two inputs, e.g. 'a & b'",
        "short" => "use a formula with two inputs, e.g. 'a & b'",
        "open" => "tapeout '(a&b)|~c' --break open",
        "stuck" => "tapeout '(a&b)|~c' --break stuck",
        _ => "tapeout '(a&b)|~c' --break short",
    }
}

/// The message for `--break KIND` on a formula with nowhere to plant that
/// kind of fault, and the message for a kind that doesn't exist.
fn no_site(kind: &str) -> String {
    match kind {
        "swap" => "--break swap: no two-input cell with two different inputs to swap".to_owned(),
        "short" => "--break short: needs two inputs to short together".to_owned(),
        "open" => "--break open: no wire long enough to cut".to_owned(),
        "stuck" => "--break stuck: no stuck wire here can change an output".to_owned(),
        other => format!(
            "--break takes {}, got '{other}'",
            crate::plant::kinds_list()
        ),
    }
}

/// `Error` is a normal Rust error, so it works with `?` and
/// `Box<dyn std::error::Error>` in callers that want that. It wraps no other
/// error, so there's no `source`.
impl std::error::Error for Error {}

/// Quotes one character for an error message, following the rule below.
///
/// - A printable character goes in single quotes: `'A'`. Outside ASCII its
///   code point follows, `'é' (U+00E9)`, because a Cyrillic `а` looks
///   exactly like a Latin `a`.
/// - The single quote itself goes in double quotes, `"'"`, because `'''`
///   is unreadable.
/// - A character the terminal would act on or wouldn't show is written as
///   its code point, `U+001B`, never as itself. [`is_invisible`] decides
///   which, and its doc lists them. A control character can move the
///   cursor, a right-to-left override (U+202E) printed as itself reverses
///   the rest of the error line on screen, and a non-breaking space quoted
///   as itself looks like `' '`, which tells the reader nothing.
///
/// Cost: one `String` of at most 17 bytes (`'c' (U+10FFFF)` with a 4-byte
/// `c`), built only when an error is reported.
pub(crate) fn quote_char(c: char) -> String {
    if is_invisible(c) {
        // `{:04X}` pads to four hex digits, the usual way to write a code
        // point; characters above U+FFFF simply get more digits.
        format!("U+{:04X}", u32::from(c))
    } else if c == '\'' {
        "\"'\"".to_owned()
    } else if c.is_ascii() {
        format!("'{c}'")
    } else {
        // A Cyrillic `а` prints exactly like a Latin `a`, and "unexpected
        // 'a'" next to a hint that allows a-z would make no sense; the code
        // point tells them apart.
        format!("'{c}' (U+{:04X})", u32::from(c))
    }
}

#[cfg(test)]
mod tests {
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
                "4 inputs and 8 gates fit: shorten names, drop spaces or repeated terms",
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
        let gate = "give it at least one input, e.g. 'a & b'";
        let cases = [
            (
                Error::TooLarge { gates: 13 },
                "too large: 13 gates (max 8)",
                "drop a term (repeats count too); majority 'a&b | a&c | b&c' is 6 gates",
            ),
            (
                Error::Constant {
                    output: None,
                    value: true,
                    simplified: false,
                },
                "constant output (always 1): nothing to fabricate",
                gate,
            ),
            (
                Error::Constant {
                    output: Some("co".to_owned()),
                    value: false,
                    simplified: false,
                },
                "output co is always 0: nothing to fabricate",
                gate,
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
                Error::Lvs(
                    "functional: output out differs at a=1 b=0 c=1: layout 0, formula 1".into(),
                ),
                format!(
                    "{lead} LVS functional: output out differs at a=1 b=0 c=1: layout 0, formula 1"
                ),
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

    /// The rule for characters in messages: printable ones in single
    /// quotes, `'` itself in double quotes, and anything a terminal would
    /// act on or hide as a code point, so the quoted character in a message
    /// can't clear the screen or flip the text direction.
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
        ];
        for (c, quoted) in cases {
            assert_eq!(quote_char(c), quoted, "{:?}", c);
        }
    }

    /// Each `--break` kind with no site gets its own hint: a formula that
    /// has a site, or the command that shows one.
    #[test]
    fn break_hints_per_kind() {
        let hint = |kind: &str| {
            Error::BreakNotApplicable {
                kind: kind.to_owned(),
            }
            .hint()
        };
        assert_eq!(
            hint("swap").unwrap(),
            "use a formula with & | or ^ over two inputs, e.g. 'a & b'"
        );
        assert_eq!(
            hint("short").unwrap(),
            "use a formula with two inputs, e.g. 'a & b'"
        );
        assert_eq!(hint("open").unwrap(), "tapeout '(a&b)|~c' --break open");
        assert_eq!(hint("stuck").unwrap(), "tapeout '(a&b)|~c' --break stuck");
        assert_eq!(hint("frob").unwrap(), "tapeout '(a&b)|~c' --break short");
    }

    /// The `--break` and `verify` lines no other test reaches word for word:
    /// "no site" for `open` and `stuck`, a lost site, and a failed `verify`,
    /// which the book quotes.
    #[test]
    fn break_and_verify_texts_word_for_word() {
        let kind = |k: &str| k.to_owned();
        let cases = [
            (
                Error::BreakNotApplicable { kind: kind("open") },
                "--break open: no wire long enough to cut",
            ),
            (
                Error::BreakNotApplicable {
                    kind: kind("stuck"),
                },
                "--break stuck: no stuck wire here can change an output",
            ),
            (
                Error::BreakSiteLost { kind: kind("swap") },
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
}
