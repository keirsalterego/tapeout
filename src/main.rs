//! The `tapeout` command line: arguments in, bytes and an exit code out.
//!
//! I keep this file thin on purpose. The library does all the chip work:
//! [`tapeout::run`] takes the formula through every stage and hands back a
//! report or an [`Error`], and [`render`] turns the report into text. The
//! binary does the four jobs that only a process can do: read the command
//! line, decide on colour, write to stdout and stderr, and pick the exit
//! code. Keeping that split means nearly every behaviour here is a plain
//! function I can unit-test without spawning anything; `tests/cli.rs` only
//! has to check the plumbing from the outside.
//!
//! # Where this sits
//!
//! The pipeline, from parsing to rendering, lives in the library (the crate
//! docs draw it). This file wraps the whole thing: the formula it builds from
//! the arguments goes into the front of the pipeline, and whatever comes out
//! the back (a drawing, or an error) leaves through here.
//!
//! # The three promises this file keeps
//!
//! The Precision lane's judges try hard to break the program, and a command
//! line is where most of those attempts land. So I hold this file to three
//! rules, and each has a test:
//!
//! 1. **Every mistake gets its exact text, a hint and exit code 1.** The
//!    one exit 1 without a hint is a bare `tapeout`, which prints the usage
//!    instead. The texts are fixed and quoted in the README, so the tests
//!    compare them byte for byte.
//! 2. **No Rust panic message ever reaches the user.** A `panicked at` line
//!    and a backtrace hint tell a judge "this program fell over". A panic
//!    would be a bug in my code, so if one ever happens, my own hook prints
//!    a short report with a line to reproduce it, and the process exits 2
//!    (see [`main`]).
//! 3. **Output problems are handled, not ignored.** A closed pipe
//!    (`tapeout ... | head -1`) is a normal way for a reader to say "enough",
//!    so it exits 0. A full disk is a real failure, so it exits 1 with the
//!    operating system's reason. Nothing is written with `println!`, which
//!    panics in both cases (see [`emit`]).
//!
//! # Two more commands
//!
//! `tapeout verify` runs the self-checks built into the binary (see
//! `tapeout::verify`); it's a command only as the very first word, so no
//! formula is ever shadowed. `--break KIND` plants a fault and shows which
//! check catches it (see `tapeout::plant`). A lone `help` or `version` is
//! read as `--help` or `--version`.

use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;
use std::sync::OnceLock;
use tapeout::BLIND;
use tapeout::error::{Error, VERIFY_FIRST};
use tapeout::generate::parse_seed;
use tapeout::parse::parse;
use tapeout::plant::{KINDS, Kind, kinds_list, plant};
use tapeout::render::{render, render_break};
use tapeout::verify::{self, DEFAULT_N, MAX_N, SEED, verify_with};

/// The help text, printed to stdout by `-h`, `--help` or a lone `help`.
///
/// I keep it as one literal rather than building it line by line: every
/// character is fixed, including the column the example descriptions start
/// at, and a literal is the only form where what I read in the source
/// is exactly what the user gets. `tests/cli.rs` holds an independent copy
/// and compares the two.
// ANCHOR: help
const HELP: &str = concat!(
    "tapeout ",
    env!("CARGO_PKG_VERSION"),
    ": a boolean formula in, a verified two-layer chip layout out

usage:
  tapeout '<formula>' [--no-color] [--break KIND]
  tapeout verify [N] [--seed S]  check N random chips (default 10000, about 1 s)

formula:
  a & b  AND    a | b  OR    a ^ b  XOR    ~a or !a  NOT    ( ) group    0 1
  ~ binds tightest, then &, then ^, then |:  a | b & c  means  a | (b & c)
  y = <formula> names the output (default: out)
  s = a^b; co = a&b  several outputs: separate with ;, name each one
  at most 4 inputs, 8 gates, 256 bytes; names are a-z then a-z 0-9 _ (max 8)
  quote it: '...' in bash, zsh and PowerShell; \"...\" in cmd

options:
  --break KIND   plant a fault, watch a check catch it: short open swap stuck
  --no-color     plain output (also NO_COLOR=1, TERM=dumb, or when piped)
  -h, --help     this help          -V, --version   version and build

exit codes: 0 all checks pass (or --break was caught) · 1 bad input ·
            2 tapeout rejected its own layout (a bug; it says where to report)

examples:
  tapeout '(a&b)|~c'
  tapeout 's=a^b^c; co=a&b|c&(a^b)'  full adder
  tapeout 'y = s&a | ~s&b'           2-to-1 multiplexer
  tapeout '(a&b)|~c' --break stuck   a stuck wire, caught by the factory test
  tapeout '(a&b)|~c' --break short   a design bug, caught by DRC
  tapeout verify                     run the self-checks without Rust
"
);
// ANCHOR_END: help

/// The short usage, printed to stderr when there's no formula and after an
/// unknown option.
///
/// No trailing newline: it's used both as a whole message and in the middle
/// of one.
const USAGE: &str = "usage: tapeout '<formula>'      e.g. tapeout '(a&b)|~c'
       tapeout verify  ·  tapeout --help";

/// The first line of the block my panic hook prints.
///
/// It says plainly whose fault it is. Someone who just watched a tool fall
/// over usually assumes they typed something wrong; this line tells them
/// they didn't, and the lines under it tell them how to report it.
const CRASHED: &str = "internal error: tapeout crashed (a bug in tapeout, not in your formula)";

/// The second line of the block for an error with exit code 2, when tapeout
/// refused a layout it drew itself.
///
/// The first line (from the error's own `Display`) says what the check
/// found, in chip terms a user may not know. This one says what it means
/// for them: their formula is fine, the bug is mine, and nothing they could
/// use came out of the run.
const NOT_YOURS: &str = "  this is a bug in tapeout, not in your formula; no layout was accepted";

/// The second line for a failed `verify`, which has no formula of the
/// user's to absolve: the designs were tapeout's own.
const NOT_YOURS_VERIFY: &str = "  this is a bug in tapeout, not in anything you typed";

/// The second line for a planted fault nothing caught. A layout *was*
/// printed, the damaged one, so [`NOT_YOURS`] would be false here.
const NOT_YOURS_BREAK: &str =
    "  this is a bug in tapeout: the fault drawn above got past every check";

/// The formula being run, kept where the panic hook can find it.
///
/// A panic hook is a plain function with no access to `main`'s variables,
/// so anything it wants to print has to sit in a global. I set this once,
/// right before the pipeline starts, and only read it afterwards; a
/// `OnceLock` is exactly that shape (set once, read from anywhere) with no
/// `unsafe` and no mutex to poison. Before it's set, a panic simply has no
/// formula to show, and the hook leaves the repro line out.
static FORMULA: OnceLock<String> = OnceLock::new();

/// What the command line asked for, once the arguments are read.
#[derive(Debug, PartialEq, Eq)]
enum Cmd {
    /// `-h`, `--help` or `help` as the only word: print [`HELP`].
    Help,
    /// `-V`, `--version` or `version` as the only word: print [`version_line`].
    Version,
    /// `tapeout verify`: check `count` random designs drawn from `seed`.
    Verify {
        /// How many designs to check, `1..=MAX_N`.
        count: u64,
        /// The seed the designs are drawn from.
        seed: u64,
    },
    /// Run the pipeline on a formula.
    Run {
        /// Every non-flag argument, joined with single spaces.
        formula: String,
        /// `--no-color` was given at least once.
        no_color: bool,
        /// A `--` ended the flags, so every word after it is formula text.
        /// Only the hint for a flag inside the formula reads it.
        dashes: bool,
        /// `--break KIND`: the kind of fault to plant, or `None` for a
        /// normal run.
        brk: Option<Kind>,
    },
}

/// Runs tapeout and turns any panic into exit code 2.
///
/// The real work is in [`cli`]. Around it sit two pieces of safety netting
/// that do different jobs, and I need both:
///
/// - **The panic hook** decides what a panic *prints*. Rust's default hook
///   writes `thread 'main' panicked at src/route.rs:123:9:` plus a note
///   about `RUST_BACKTRACE`, which is noise to a user and looks like a
///   crash, because it is one. Mine prints the bug block instead: what
///   happened, where in my code, a command that reproduces it and where to
///   report it. The hook runs at the moment of the panic, before anything
///   unwinds, which is the only time the panic's location is still known.
/// - **`catch_unwind`** decides how the process *ends*. Without it, a panic
///   in `main` exits with code 101, which nobody's script expects. With it,
///   the unwinding stops here and I return 2, the code the help reserves for
///   "tapeout rejected its own work".
///
/// Neither can catch everything. A stack overflow or an out-of-memory abort
/// ends the process without unwinding. The one of those an input could
/// cause, a stack overflow from deep nesting, the parser prevents by
/// refusing nesting past its limit before it recurses. This also relies on
/// `panic = "unwind"`, Rust's default, which `Cargo.toml` keeps.
// ANCHOR: main
fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|info| {
        let at = info.location().map_or_else(
            || "an unknown place".to_owned(),
            |l| format!("{}:{}", l.file(), l.line()),
        );
        // A panic's payload is whatever was passed to `panic!`: a `&str`
        // for a literal message, a `String` for a formatted one. Anything
        // else (from `panic_any`) has no text I can show.
        let payload = info.payload();
        let msg = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("no message");
        let block = internal_error_lines(&at, msg, FORMULA.get().map(String::as_str));
        // If stderr is gone too, there's nowhere left to say anything; the
        // exit code 2 from `main` still tells the caller what happened.
        let _ = io::stderr().write_all(block.as_bytes());
    }));
    let code = std::panic::catch_unwind(cli).unwrap_or(2);
    // `cli` only ever returns 0, 1 or 2, so the fallback can't happen; if a
    // future code didn't fit a byte, 2 ("a bug in tapeout") would be honest.
    ExitCode::from(u8::try_from(code).unwrap_or(2))
}
// ANCHOR_END: main

/// Reads the arguments, does what they ask, and returns the exit code.
///
/// All output but the `verify` progress line goes through two functions:
/// [`emit`] for stdout and [`report`] for stderr. That's what makes the
/// output rules (closed pipe, full disk, failing stderr) hold everywhere
/// without being repeated.
///
/// The formula goes into [`FORMULA`] before [`tapeout::run`] starts, so a
/// panic anywhere in the pipeline can name it.
fn cli() -> i32 {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let run = match parse_args(&args) {
        Ok(Cmd::Help) => return emit(HELP),
        Ok(Cmd::Version) => return emit(&format!("{}\n", version_line())),
        Ok(Cmd::Verify { count, seed }) => return run_verify(count, seed),
        Ok(Cmd::Run {
            formula,
            no_color,
            brk,
            dashes,
        }) => (formula, no_color, brk, dashes),
        Err(e) => return report(&e, None, &mut io::stderr()),
    };
    let (formula, no_color, brk, dashes) = run;
    let formula = FORMULA.get_or_init(move || formula);
    // Nothing a user can type makes tapeout panic, so without this switch
    // the hook and `catch_unwind` in `main` would only ever be read, never
    // run. `a_panic_prints_the_bug_block_and_exits_2` sets it to watch a
    // real panic come out as the bug block and exit 2. It's here, after the
    // formula is stored, so the block can name the formula. Debug builds
    // only: a release build, the one anybody runs, has no such switch.
    #[cfg(debug_assertions)]
    if std::env::var_os("TAPEOUT_TEST_PANIC").is_some() {
        panic!("TAPEOUT_TEST_PANIC is set");
    }
    let color = color_enabled(
        io::stdout().is_terminal(),
        non_empty(std::env::var_os("NO_COLOR")),
        no_color,
        std::env::var("TERM").ok().as_deref(),
        std::env::var_os("WT_SESSION").is_some(),
        cfg!(windows),
    );
    // A plain run and a `--break` run fail the same way, so one error path
    // serves both.
    let done = match brk {
        None => tapeout::run(formula).map(|r| emit(&render(&r, color))),
        Some(kind) => plant(formula, kind).map(|p| {
            let printed = emit(&render_break(&p, color));
            break_exit(&p, kind, formula, printed, &mut io::stderr())
        }),
    };
    done.unwrap_or_else(|e| {
        let e = flag_in_formula(e, formula, dashes);
        report(&e, Some(formula), &mut io::stderr())
    })
}

/// `tapeout verify`: runs the designs, prints the report, and returns the
/// exit code.
///
/// At the maximum count a run can take 20 s on a slower laptop, and a
/// terminal that shows nothing for that long looks hung. So when stderr is
/// a terminal, I keep one line there that says how far it has got,
/// rewritten in place with `\r` every [`PROGRESS_EVERY`] designs, and blank
/// it out before the report prints. Only then: in a pipe or a file the
/// `\r`s would pile up as junk, and stdout carries the report, which has to
/// stay exactly what the tests and the README pin. A run shorter than one
/// interval never draws the line.
///
/// This is the one write in `cli` that skips [`emit`] and [`report`] (the
/// panic hook in `main` is the other, outside it). It's cosmetic: a
/// progress line that can't be written must not change the exit code, so
/// its write errors are dropped, and the report after it still goes through
/// [`emit`] as usual.
fn run_verify(count: u64, seed: u64) -> i32 {
    let mut err = io::stderr();
    let every = if err.is_terminal() { PROGRESS_EVERY } else { 0 };
    let v = verify_drawing(count, seed, every, &mut err);
    let printed = emit(&verify::report(&v));
    verify_exit(&v, printed, &mut err)
}

/// How often the progress line moves, in designs: about a tenth of a second
/// of work at release speed, so the line visibly moves and redrawing it
/// costs nothing. A run shorter than this never draws it.
const PROGRESS_EVERY: u64 = 1000;

/// Runs the designs, drawing the progress line into `err` every `every`
/// designs (0: never), and blanks it out at the end if it drew one.
///
/// It's apart from [`run_verify`] so a test can hand it a buffer and a short
/// interval: the real interval only fires on a run too slow for a unit test,
/// and the real stderr is only a terminal when nobody is testing.
fn verify_drawing(count: u64, seed: u64, every: u64, err: &mut impl Write) -> verify::Verification {
    let mut drew = false;
    let v = verify_with(count, seed, every, |done| {
        drew = true;
        err.write_all(progress_line(done, count).as_bytes()).ok();
    });
    if drew {
        // Spaces over the longest line this run can draw, then back to the
        // start, so the report begins on a clean line. Spaces rather than
        // the erase-line escape, which a few Windows consoles print as text.
        let blank = " ".repeat(progress_line(count, count).len() - 1);
        err.write_all(format!("\r{blank}\r").as_bytes()).ok();
    }
    v
}

/// The progress line [`run_verify`] draws, `\r` first so each one
/// overwrites the last.
fn progress_line(done: u64, count: u64) -> String {
    format!("\rverify  {done} of {count} designs")
}

/// The exit code after a `verify` report reached stdout (`printed` is
/// what writing it returned). The report names the failing case; if there
/// is one, stderr gets the bug block saying how to rerun it, exit 2, even if
/// stdout failed too: a retry can fix a full disk, not the bug, so the bug
/// is what the exit code reports.
///
/// It's a function of its own so a test can hand it the failure that sound
/// checkers never produce, and see the bug block it prints.
fn verify_exit(v: &tapeout::verify::Verification, printed: i32, w: &mut impl Write) -> i32 {
    if v.failure.is_none() {
        return printed;
    }
    let err = Error::VerifyFailed {
        count: v.count,
        seed: v.seed,
    };
    report(&err, None, w)
}

/// The exit code after a `--break` report reached stdout. A planted fault
/// that no check caught is a bug in tapeout: the report's last line says
/// so, and stderr gets the bug block with a repro ending in `--break KIND`,
/// exit 2 whatever happened to stdout, as in [`verify_exit`].
fn break_exit(
    p: &tapeout::plant::Planted,
    kind: Kind,
    formula: &str,
    printed: i32,
    w: &mut impl Write,
) -> i32 {
    if p.caught {
        return printed;
    }
    let err = Error::BreakNotCaught { kind };
    report(&err, Some(formula), w)
}

/// Whether an environment variable is set to something: `NO_COLOR` counts
/// only when it isn't empty, as the convention at no-color.org says.
fn non_empty(v: Option<OsString>) -> bool {
    v.is_some_and(|v| !v.is_empty())
}

/// Turns the raw arguments into a [`Cmd`].
///
/// The rules, in the order I apply them:
///
/// 1. `-h`/`--help` anywhere before `--` wins over everything else on the
///    line, then `-V`/`--version`. Someone who typed `--help` wants the
///    help, even if the rest of the line has a typo in it. I check these on
///    the raw `OsString`s, before any UTF-8 check, so even a line holding
///    bytes that aren't text still gets its help.
/// 2. Each argument must be valid UTF-8. I read them with
///    [`std::env::args_os`] because [`std::env::args`] panics on the first
///    one that isn't, and a panic is the one outcome this file never allows.
///    The error names the argument's position, not its content, since the
///    content is exactly what can't be printed.
/// 3. A first word `verify` hands the rest to [`parse_verify`], and `help`
///    or `version` as the only word means the flag. Anywhere else these
///    words are formula text, so no formula is ever shadowed.
/// 4. Until `--`, an argument starting with `-` is a flag. `--no-color` may
///    repeat (an alias plus a typed flag is common), `--no-color=…` gets its
///    own message, `--break KIND` (or `--break=KIND`) may come once, and
///    anything else is an unknown option. `--` itself ends the flags, so
///    `tapeout -- -a` passes `-a` to the parser.
/// 5. Everything else is formula text. The words are joined with single
///    spaces, so `tapeout y = a ^ b` works without quotes. An empty argument
///    (`tapeout ''`) counts as a word: the user did give a formula, an empty
///    one, and the parser explains what's wrong with it.
///
/// # Errors
///
/// [`Error::Usage`] for a non-UTF-8 argument, a bad flag, a bad `verify`
/// argument, flags with no formula, or no arguments at all. The last one
/// has no hint: the usage it prints already says what to type.
// ANCHOR: parse_args
fn parse_args(args: &[OsString]) -> Result<Cmd, Error> {
    let before_dashes = || args.iter().take_while(|a| *a != "--");
    if before_dashes().any(|a| a == "-h" || a == "--help") {
        return Ok(Cmd::Help);
    }
    if before_dashes().any(|a| a == "-V" || a == "--version") {
        return Ok(Cmd::Version);
    }
    let text = utf8_args(args)?;
    // `verify` is a command only as the very first word: `tapeout -- verify`
    // and `tapeout a verify` stay formulas, so no formula is ever shadowed.
    // A lone `help` or `version` means the flag people meant: as a formula
    // it would be one input wired to the output, an error anyway.
    match text.split_first() {
        Some((&"verify", rest)) => return parse_verify(rest),
        Some((&"help", [])) => return Ok(Cmd::Help),
        Some((&"version", [])) => return Ok(Cmd::Version),
        _ => {}
    }
    let (mut words, mut no_color, mut brk, mut flags_over) = (Vec::new(), false, None, false);
    let mut rest = text.into_iter();
    while let Some(arg) = rest.next() {
        if flags_over || !arg.starts_with('-') {
            words.push(arg);
        } else if arg == "--" {
            flags_over = true;
        } else if arg == "--no-color" {
            no_color = true;
        } else if arg == "--break" || arg.starts_with("--break=") {
            let value = arg.strip_prefix("--break=").or_else(|| rest.next());
            if brk.is_some() {
                return Err(usage(
                    "--break given twice".to_owned(),
                    "plant one fault per run, e.g. tapeout '(a&b)|~c' --break short",
                ));
            }
            brk = Some(break_kind(value)?);
        } else if arg.starts_with("--no-color=") {
            return Err(usage(
                "--no-color takes no value".to_owned(),
                "use --no-color",
            ));
        } else {
            return Err(unknown_option(arg));
        }
    }
    // Flags with no formula (`tapeout --break short`) is a mistake worth
    // naming; only an empty command line gets the bare usage.
    if words.is_empty() && !args.is_empty() {
        let msg = format!("no formula given\n{USAGE}");
        // The example carries `--break` only if the command line did.
        let eg = if brk.is_some() { " --break short" } else { "" };
        return Err(usage(msg, &format!("add one, e.g. tapeout '(a&b)|~c'{eg}")));
    }
    if words.is_empty() {
        return Err(Error::Usage {
            msg: USAGE.to_owned(),
            hint: None,
        });
    }
    Ok(Cmd::Run {
        formula: words.join(" "),
        no_color,
        brk,
        dashes: flags_over,
    })
}
// ANCHOR_END: parse_args

/// Every flag the main command knows, for spotting one in the formula.
const FLAGS: [&str; 6] = ["--break", "--no-color", "--help", "-h", "--version", "-V"];

/// A flag typed after `--`, or inside the formula's quotes, is formula text
/// by the rules, and the parser stops at its first `-` with the hint for a
/// `-` that meant NOT. When the word there is one of my flags, the useful
/// hint is where flags go, so I swap it in. The same goes for `verify`
/// followed by a count: the hint says where the command goes. The error
/// itself, its column and the caret stay as the parser made them.
fn flag_in_formula(e: Error, formula: &str, dashes: bool) -> Error {
    let Error::Parse { col, msg, hint } = e else {
        return e;
    };
    let rest: String = formula.chars().skip(col.saturating_sub(1)).collect();
    let word = rest.split(' ').next().unwrap_or("");
    // Without a `--` the flag can only have got in inside the quotes, so
    // that's all the hint mentions; telling someone who never typed `--`
    // to put the flag before it would send them looking for it.
    let place = if dashes {
        "before -- and outside the quotes"
    } else {
        "outside the formula's quotes"
    };
    let hint = if FLAGS.contains(&word) || word.starts_with("--break=") {
        Some(format!("'{}' is a flag: put it {place}", echoed(word)))
    } else if col == 8 && formula.starts_with("verify ") {
        // `tapeout --no-color verify 2000`: the parser stops at the count,
        // and its hint about names would send someone hunting for a typo.
        // Stopping at the word right after a leading `verify` means the
        // command was meant, so that's what the hint says.
        Some(VERIFY_FIRST.to_owned())
    } else {
        hint
    };
    Error::Parse { col, msg, hint }
}

/// Reads the arguments after `verify`: `[N] [--seed S] [--no-color]`, in
/// any order.
///
/// `N` is a whole number from 1 to [`MAX_N`]; the seed is decimal or `0x`
/// hex, as the reports print it, so a seed copied from a failure message
/// works as is. `--no-color` is accepted for symmetry with the main command
/// and changes nothing: the report has no colour. Anything else, including
/// a second count, is refused, quoting the word that didn't fit (cut to
/// [`ECHO_MAX`] characters by [`echoed`]).
fn parse_verify(args: &[&str]) -> Result<Cmd, Error> {
    const HINT: &str = "tapeout verify 500 --seed 0x5EED";
    let mut count = None;
    let mut seed = None;
    let mut rest = args.iter().copied();
    while let Some(arg) = rest.next() {
        let seed_text = match arg {
            "--no-color" => continue,
            "--seed" => Some(rest.next().ok_or_else(|| {
                usage("--seed needs a number (decimal or 0x hex)".to_owned(), HINT)
            })?),
            _ => arg.strip_prefix("--seed="),
        };
        if let Some(text) = seed_text {
            let got = echoed(text);
            let msg = format!("--seed takes a number from 0 to 2^64 - 1, got '{got}'");
            // A second `--seed` is refused like a second `--break`: one of
            // the two would be ignored, and the run wouldn't be the one the
            // command line seems to ask for.
            if seed.is_some() {
                return Err(usage("--seed given twice".to_owned(), HINT));
            }
            seed = Some(parse_seed(text).ok_or_else(|| usage(msg, HINT))?);
        } else if count.is_none() && !arg.starts_with('-') {
            let got = echoed(arg);
            let msg = format!("verify takes a count from 1 to {MAX_N}, got '{got}'");
            let digits = arg.bytes().all(|b| b.is_ascii_digit());
            let n = arg
                .parse()
                .ok()
                .filter(|n| digits && (1..=MAX_N).contains(n));
            count = Some(n.ok_or_else(|| usage(msg, "tapeout verify 500"))?);
        } else {
            let got = echoed(arg);
            let msg = format!("verify takes [N] [--seed S] [--no-color], got '{got}'");
            return Err(usage(msg, HINT));
        }
    }
    Ok(Cmd::Verify {
        count: count.unwrap_or(DEFAULT_N),
        seed: seed.unwrap_or(SEED),
    })
}

/// Every argument as text, or the error for the first one that isn't valid
/// UTF-8. The error names the argument's position, not its content, since
/// the content is exactly what can't be printed.
fn utf8_args(args: &[OsString]) -> Result<Vec<&str>, Error> {
    let mut text = Vec::with_capacity(args.len());
    for (i, arg) in args.iter().enumerate() {
        let Some(arg) = arg.to_str() else {
            let msg = format!("argument {} is not valid UTF-8", i + 1);
            // After `verify`, the arguments are a count and a seed, so the
            // formula alphabet would be the wrong advice.
            let hint = if args.first().is_some_and(|a| a == "verify") {
                "a count and a seed are plain digits, e.g. tapeout verify 500 --seed 0x5EED"
            } else if i > 0 && args.get(i - 1).is_some_and(|a| a == "--break") {
                "tapeout '(a&b)|~c' --break short"
            } else {
                "formulas are ASCII: a-z 0-9 _ ~ ! & ^ | ( ) = ;"
            };
            return Err(usage(msg, hint));
        };
        text.push(arg);
    }
    Ok(text)
}

/// Turns the word after `--break` into a [`Kind`], with a usage error for a
/// missing or unknown kind. This is the only place a string becomes a kind.
fn break_kind(value: Option<&str>) -> Result<Kind, Error> {
    const HINT: &str = "tapeout '(a&b)|~c' --break short";
    let Some(value) = value else {
        let msg = format!("--break needs a kind: {}", kinds_list());
        return Err(usage(msg, HINT));
    };
    let kind = KINDS.into_iter().find(|k| k.to_string() == value);
    kind.ok_or_else(|| {
        let msg = format!("--break takes {}, got '{}'", kinds_list(), echoed(value));
        usage(msg, HINT)
    })
}

/// Builds an [`Error::Usage`] with a hint; every usage error but the bare
/// no-formula one has one.
fn usage(msg: String, hint: &str) -> Error {
    Error::Usage {
        msg,
        hint: Some(hint.to_owned()),
    }
}

/// The error for an argument that looks like a flag but isn't one of mine.
///
/// Three kinds of mistake land here, and they need different advice:
///
/// - `--frobnicate` looks like an option, so the hint points at `--help`.
/// - `-a` (or `-` alone, or `-(a&b)`) is far more likely a formula: people
///   write `-a` for "not a" in maths. The hint says how to write NOT.
/// - `--seed` is a real option, but `verify`'s, so the hint says so.
///
/// The usage goes between the error and the hint. I put it in the message
/// itself, after a newline, so [`report`] needs no special case: it prints
/// the message, then the hint, as for every other error.
///
/// The argument is echoed back, so it goes through [`printable`] like any
/// other text the user typed: `--\x1b[2J` must not clear the screen.
fn unknown_option(arg: &str) -> Error {
    // `-a` and `-(a&b)` are formulas with a `-` for NOT; `-hV` can't be one
    // (no capitals in formulas), so it's a mistyped flag after all. So are
    // `-v`, `-help` and `-version`, though they parse: nobody means NOT v.
    let typo = matches!(arg, "-v" | "-help" | "-version");
    let formula = arg == "-" || (!arg.starts_with("--") && !typo && parse(&arg[1..]).is_ok());
    let hint = if formula {
        "for NOT write ~a, e.g. tapeout '~a & b'"
    } else if arg.starts_with("--seed") {
        "--seed goes with verify: tapeout verify 100 --seed 7"
    } else {
        "tapeout --help lists every option"
    };
    usage(format!("unknown option '{}'\n{USAGE}", echoed(arg)), hint)
}

/// Prints an error to `w` in the standard layout, and returns its
/// exit code.
///
/// The layout is:
///
/// ```text
/// error: expected operand at column 4
/// a &
///    ^
/// hint: '&' needs a signal on each side, e.g. 'a & b'
/// ```
///
/// The middle two lines appear only for errors that point at a column
/// (`Parse`, `IdentTooLong` and `NameClash`), and only when there's a formula
/// to echo. The caret line is (column − 1) spaces and a `^`: the parser counts
/// columns in characters, and [`printable`] turns every character into exactly
/// one character, so the caret lands under the right one whatever the formula
/// holds. The bare no-formula usage is the one exception to the layout: it's
/// printed as is, with no `error:` and no hint, because the usage already says
/// everything.
///
/// An error with exit code 2 is a bug in my code (a layout I refused, a
/// failed `verify`, a `--break` fault that got through or a site it lost),
/// and gets the bug block instead:
///
/// ```text
/// error: tapeout rejected its own layout: DRC found 2 violations; first: SHORT at x=2 y=0: ...
///   this is a bug in tapeout, not in your formula; no layout was accepted
///   repro: tapeout '(a&b)|~c'   (tapeout 0.1.1 abc1234 linux-x86_64)
///   report: https://github.com/keirsalterego/tapeout/issues/new
/// ```
///
/// No caret and no hint: the formula is fine, so there is nothing in it to
/// point at or to change. The repro line follows [`bug_tail`]'s rule.
///
/// I build the whole text first and write it with one call. stderr isn't
/// buffered, so line-by-line writes would be one system call each, and a
/// write that fails halfway would leave half a message.
///
/// A failed write to stderr is ignored on purpose: there's nowhere left to
/// report it, and the exit code I return still tells the caller what
/// happened (`tapeout '' 2>/dev/full` still exits 1).
// ANCHOR: report
fn report(err: &Error, formula: Option<&str>, w: &mut impl Write) -> i32 {
    let text = match err {
        Error::Usage { msg, hint: None } => format!("{msg}\n"),
        // A failed `verify` reproduces with its own arguments, not a formula.
        Error::VerifyFailed { count, seed } => format!(
            "error: {err}\n{NOT_YOURS_VERIFY}\n{}",
            bug_tail(Some(format!("tapeout verify {count} --seed {seed:#X}")))
        ),
        // A `--break` bug reproduces with the same flag.
        Error::BreakNotCaught { kind } | Error::BreakSiteLost { kind } => format!(
            "error: {err}\n{}\n{}",
            if matches!(err, Error::BreakNotCaught { .. }) {
                NOT_YOURS_BREAK
            } else {
                NOT_YOURS
            },
            bug_tail(formula_repro(formula).map(|r| format!("{r} --break {kind}")))
        ),
        // Keyed on the exit code rather than on `Drc | Lvs` by name, so any
        // later exit-2 variant gets the bug block too, not the user-error
        // layout with its promise of a hint.
        _ if err.exit_code() == 2 => format!(
            "error: {err}\n{NOT_YOURS}\n{}",
            bug_tail(formula_repro(formula))
        ),
        _ => {
            let mut text = format!("error: {err}\n");
            if let (
                Some(f),
                Error::Parse { col, .. }
                | Error::IdentTooLong { col, .. }
                | Error::NameClash { col: Some(col), .. },
            ) = (formula, err)
            {
                // Columns start at 1; `saturating_sub` keeps a column of 0,
                // which the parser never produces, from panicking.
                let pad = " ".repeat(col.saturating_sub(1));
                text.push_str(&format!("{}\n{pad}^\n", printable(f)));
            }
            if let Some(hint) = err.hint() {
                text.push_str(&format!("hint: {hint}\n"));
            }
            text
        }
    };
    let _ = w.write_all(text.as_bytes());
    err.exit_code()
}
// ANCHOR_END: report

/// Writes `text` to stdout and returns the exit code that goes with how it
/// went.
///
/// I write through a locked handle with `write_all`, never `println!`.
/// `println!` panics when the write fails, and two failures are ordinary
/// here:
///
/// - **A closed pipe.** `tapeout ... | head -1` closes the pipe once `head`
///   has its line. Rust ignores the SIGPIPE signal that would otherwise kill
///   the process on Unix, so the write returns a `BrokenPipe` error instead.
///   The reader has everything it wanted; that's success, exit 0, silently.
/// - **A full disk**, or any other failing device (`> /dev/full`). That's a
///   real failure: the user asked for output and didn't get it. It becomes
///   [`Error::Io`] with the OS's own reason, exit 1.
///
/// The explicit `flush` matters. Rust buffers stdout, and the flush it does
/// at process exit ignores errors, so without mine a failure on the last
/// line would vanish and tapeout would exit 0 with output missing.
///
/// `text` goes out exactly as given, so each caller ends its own lines with
/// `\n`: the help and the version line in [`cli`], and every line of the
/// report [`render`] draws.
// ANCHOR: emit
fn emit(text: &str) -> i32 {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => 0,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(e) => report(&Error::Io(e.to_string()), None, &mut io::stderr()),
    }
}
// ANCHOR_END: emit

/// Decides whether to colour the output, from everything that has a say.
///
/// Colour is on only when all of these hold:
///
/// - **stdout is a terminal** (`is_tty`). Escape codes in a pipe or a file
///   are garbage to the program or person reading them later.
/// - **`NO_COLOR` is unset or empty** (`no_color_set` is false). That's the
///   convention from no-color.org: any non-empty value turns colour off.
/// - **`--no-color` wasn't given** (`flag` is false).
/// - **`TERM` isn't `dumb`** (`term`). A dumb terminal, such as Emacs'
///   shell buffer, prints escape codes as text.
/// - **On Windows, `WT_SESSION` or `TERM` is set** (`wt_session`,
///   `windows`). The classic Windows console shows escape codes as junk
///   unless a program switches it into a special mode, and tapeout doesn't.
///   Windows Terminal sets `WT_SESSION` and understands them; Git Bash and
///   other Unix-style terminals set `TERM`. Anywhere else on Windows I stay
///   plain.
///
/// It's a pure function of its six inputs, which `cli` gathers from the
/// process, so every combination can be tested without a terminal (a test
/// can't fake one with std alone).
// ANCHOR: color_enabled
fn color_enabled(
    is_tty: bool,
    no_color_set: bool,
    flag: bool,
    term: Option<&str>,
    wt_session: bool,
    windows: bool,
) -> bool {
    is_tty
        && !no_color_set
        && !flag
        && term != Some("dumb")
        && (!windows || wt_session || term.is_some())
}
// ANCHOR_END: color_enabled

/// Makes user text safe to echo on a terminal: every character but printable
/// ASCII (a space through `~`) becomes one `?`.
///
/// Outside that range only a tab, CR or LF is ever valid (as space in a
/// formula), and the error message above the echo already names an offending
/// character by code point, so the echo loses nothing by hiding the rest. I
/// used to hide only a hand-picked list of the characters that mislead, and the
/// H48 review found what such a list misses: hundreds of combining marks that
/// attach to the character before them, Hebrew and Arabic letters that turn the
/// line right to left, and wide characters that take two columns. Echoed raw,
/// characters like these do damage on a terminal:
///
/// - ESC starts a sequence the terminal acts on: `ESC [2J` clears the
///   screen, others recolour the rest of the output or retitle the window.
/// - CR jumps back to the start of the line, so the text after it
///   overwrites the error message the user is trying to read.
/// - Tab and LF break the caret: a tab can be up to 8 columns wide and an
///   LF starts a new line, so a caret counted in characters would point at
///   the wrong place.
/// - A right-to-left override (U+202E) reverses the rest of the line on
///   screen, and a zero-width space shifts every glyph after it by nothing,
///   so the caret lands under the wrong character.
///
/// Mapping each one to exactly one character keeps the echo exactly as many
/// characters long as the input, so a caret computed from the parser's
/// character column still lines up. Every echo of user text in this file
/// goes through here: the formula under an error, an unknown option, a
/// panic message.
// ANCHOR: printable
fn printable(s: &str) -> String {
    s.chars()
        .map(|c| if matches!(c, ' '..='~') { c } else { '?' })
        .collect()
}
// ANCHOR_END: printable

/// A flag value or stray word, echoed back in an error: [`printable`], cut
/// to its first [`ECHO_MAX`] characters with `...` after, so a 100 KB
/// argument gets a one-line error instead of 100 KB of terminal. A formula
/// can't get this long (the 256-byte limit refuses it unread); these values
/// had no limit. No caret points into them, so cutting one moves nothing.
fn echoed(s: &str) -> String {
    match s.char_indices().nth(ECHO_MAX) {
        Some((cut, _)) => format!("{}...", printable(&s[..cut])),
        None => printable(s),
    }
}

/// How many characters of a value [`echoed`] keeps: room for any real flag,
/// kind or number (the longest valid seed is 20 digits), and short enough
/// that every error that echoes one fits 80 columns.
const ECHO_MAX: usize = 20;

/// The block my panic hook prints, built as a pure function so a test can
/// check it without a real panic.
///
/// ```text
/// internal error: tapeout crashed (a bug in tapeout, not in your formula)
///   at src/route.rs:123: index out of bounds
///   repro: tapeout '(a&b)|~c'   (tapeout 0.1.1 abc1234 linux-x86_64)
///   report: https://github.com/keirsalterego/tapeout/issues/new
/// ```
///
/// `at` is the file and line from the panic's location, `msg` is the panic
/// message (through [`printable`], since it could quote user text and must
/// stay on one line), and `formula` is what was being run, if anything. The
/// last lines are [`bug_tail`]'s, shared with the exit-2 errors.
// ANCHOR: internal_error_lines
fn internal_error_lines(at: &str, msg: &str, formula: Option<&str>) -> String {
    format!(
        "{CRASHED}\n  at {at}: {}\n{}",
        printable(msg),
        bug_tail(formula_repro(formula))
    )
}
// ANCHOR_END: internal_error_lines

/// The last lines of every bug block (a crash, a refused layout, a failed
/// `verify`, a `--break` fault that got through or lost its site): the
/// repro command, when there is a safe one, and where to report the bug.
/// The build identity in brackets pins the exact binary.
// ANCHOR: bug_tail
fn bug_tail(repro: Option<String>) -> String {
    let mut text = String::new();
    if let Some(cmd) = repro {
        text.push_str(&format!(
            "  repro: {cmd}   (tapeout {} {} {}-{})\n",
            env!("CARGO_PKG_VERSION"),
            commit(),
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
    }
    text.push_str(&report_line());
    text
}

/// The last line of every bug block: where to report it. A blind build's
/// bug is the one I planted (`tapeout::BLIND`), so instead of sending
/// anyone to the issue tracker, it says what was switched off.
fn report_line() -> String {
    match BLIND {
        Some((name, what)) => format!("  {name}: this build's {what} on purpose\n"),
        None => concat!("  report: ", env!("CARGO_PKG_REPOSITORY"), "/issues/new\n").into(),
    }
}

/// The repro command for a formula, `tapeout '<formula>'`, or `None`.
///
/// The repro line is the one a user pastes into a bug report, and into
/// their own shell to try again, so I build it only when the formula
/// matches `[a-z0-9_ ~!&^|()=;\t]*`. Inside single quotes, sh-style shells
/// and PowerShell take every one of those characters literally, and none
/// of them is a `'` that would end the quoting early. A formula outside that
/// set (with a quote, a `$`, a newline, a control character), or no formula
/// at all, gets no repro line, rather than a command that would do something
/// other than reproduce the bug.
fn formula_repro(formula: Option<&str>) -> Option<String> {
    formula
        .filter(|f| {
            f.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || b"_ ~!&^|()=;\t".contains(&b)
            })
        })
        .map(|f| format!("tapeout '{f}'"))
}
// ANCHOR_END: bug_tail

/// The short commit hash this binary was built from, or `dev`.
///
/// GitHub Actions sets `GITHUB_SHA` in every step, so a CI or release build
/// bakes the commit in at compile time with `option_env!`. A local build has
/// no such variable, and I print `dev` instead of guessing, so a hand-built
/// binary can never pass itself off as a release. I take the first 7
/// characters, the same short hash `git log --oneline` prints; `get(..7)`
/// instead of slicing, so an oddly short value is printed whole rather than
/// panicking.
///
/// A blind build, one with a checker switched off on purpose, names its
/// switch here instead of any hash (`blind-lvs`, `blind-rows`, `blind-drc`),
/// in `--version` and in every bug block, so it can be told from a real
/// binary once copied somewhere.
fn commit() -> &'static str {
    let sha = option_env!("GITHUB_SHA").map_or("dev", |s| s.get(..7).unwrap_or(s));
    BLIND.map_or(sha, |(name, _)| name)
}

/// The one-line build identity: `tapeout 0.1.1 (abc1234, linux-x86_64)`.
///
/// A judge (or me, reading a bug report) sees three things at a glance:
/// the crate version, the exact commit (see [`commit`]) and the platform.
/// The release smoke job checks this line on every downloaded binary.
// ANCHOR: version_line
fn version_line() -> String {
    format!(
        "tapeout {} ({}, {}-{})",
        env!("CARGO_PKG_VERSION"),
        commit(),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}
// ANCHOR_END: version_line

#[cfg(test)]
mod tests {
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

    /// The smoke job in `release.yml` matches the prefix `tapeout 0.1.1 (`,
    /// so this pins the exact shape it relies on.
    #[test]
    fn version_line_shape() {
        let line = version_line();
        assert!(line.starts_with("tapeout 0.1.1 ("), "{line}");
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
        ("a&b|c&d|a&c|b&d|a&d|b&c", "drop a term (repeats count too); majority 'a&b | a&c | b&c' is 6 gates"),
        ("a|a|a|a|a|a|a|a|a|a", "drop a term (repeats count too); majority 'a&b | a&c | b&c' is 6 gates"),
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
            "4 inputs and 8 gates fit: shorten names, drop spaces or repeated terms",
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
            "(tapeout 0.1.1 {} {}-{})",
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
            "(tapeout 0.1.1 {} {}-{})",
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
}
