//! The `tapeout` command line: arguments in, bytes and an exit code out.
//!
//! I keep it thin: the library does the chip work, and this file reads the
//! arguments, picks colour, writes output and chooses the exit code.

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

/// The help text for `-h`, `--help` or a lone `help`. One literal, so the
/// source reads exactly as printed; `tests/cli.rs` compares its own copy.
// ANCHOR: help
const HELP: &str = concat!(
    "tapeout ",
    env!("CARGO_PKG_VERSION"),
    ": a boolean formula in, a verified two-layer chip layout out

usage:
  tapeout '<formula>' [--no-color] [--break KIND]
  tapeout verify [N] [--seed S]  check N random chips (default 10000, about 4 s)

formula:
  a & b  AND    a | b  OR    a ^ b  XOR    ~a or !a  NOT    ( ) group    0 1
  ~ binds tightest, then &, then ^, then |:  a | b & c  means  a | (b & c)
  y = <formula> names the output (default: out)
  s = a^b; co = a&b  several outputs: separate with ;, name each one
  at most 4 inputs, 15 gates, 256 bytes; names are a-z then a-z 0-9 _ (max 8)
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

/// The short usage, for a missing formula or an unknown option. No trailing
/// newline: it's also used in the middle of a message.
const USAGE: &str = "usage: tapeout '<formula>'      e.g. tapeout '(a&b)|~c'
       tapeout verify  ·  tapeout --help";

/// The first line of my panic hook's block: the crash is my bug, not a typo.
const CRASHED: &str = "internal error: tapeout crashed (a bug in tapeout, not in your formula)";

/// The bug block's second line for a refused layout: the formula is fine.
const NOT_YOURS: &str = "  this is a bug in tapeout, not in your formula; no layout was accepted";

/// The second line for a failed `verify`, whose designs were tapeout's own.
const NOT_YOURS_VERIFY: &str = "  this is a bug in tapeout, not in anything you typed";

/// The second line for a planted fault nothing caught: a layout *was*
/// printed, the damaged one, so [`NOT_YOURS`] would be false.
const NOT_YOURS_BREAK: &str =
    "  this is a bug in tapeout: the fault drawn above got past every check";

/// The formula being run, global because a panic hook can't see locals. It's
/// set once and then only read, so a `OnceLock`: no `unsafe`, no mutex.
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
        /// A `--` ended the flags; only the flag-in-formula hint reads this.
        dashes: bool,
        /// `--break KIND`: the fault to plant, or `None` for a normal run.
        brk: Option<Kind>,
    },
}

/// Runs tapeout and turns any panic into exit code 2.
///
/// My hook prints the bug block, not Rust's `panicked at` noise, and
/// `catch_unwind` exits 2, not 101 (it needs the default `panic = "unwind"`).
/// A stack overflow can't be caught, so the parser caps nesting instead.
// ANCHOR: main
fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|info| {
        let at = info.location().map_or_else(
            || "an unknown place".to_owned(),
            |l| format!("{}:{}", l.file(), l.line()),
        );
        // `panic!` gives a `&str` or a `String`; `panic_any` may give neither.
        let payload = info.payload();
        let msg = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("no message");
        let block = internal_error_lines(&at, msg, FORMULA.get().map(String::as_str));
        // If stderr is gone too, the exit code 2 still tells the caller.
        let _ = io::stderr().write_all(block.as_bytes());
    }));
    let code = std::panic::catch_unwind(cli).unwrap_or(2);
    // `cli` returns 0, 1 or 2; if that ever changed, 2 (a bug) is honest.
    ExitCode::from(u8::try_from(code).unwrap_or(2))
}
// ANCHOR_END: main

/// Reads the arguments, does what they ask, and returns the exit code. All
/// output but `verify`'s progress line goes through [`emit`] or [`report`].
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
    // No input makes tapeout panic, so this debug-only switch lets a test watch
    // the hook work. It comes after `FORMULA` is set so the block can name it.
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
    // `a | ~a` is the same request as `1` and gets the same refusal. Doing it
    // here costs a second parse but keeps `run` the pipeline the oracles test.
    let done = tapeout::parse::parse(formula)
        .and_then(|d| tapeout::refuse_trivial(&d))
        .and_then(|()| match brk {
            None => tapeout::run(formula).map(|r| emit(&render(&r, color))),
            Some(kind) => plant(formula, kind).map(|p| {
                let printed = emit(&render_break(&p, color));
                break_exit(&p, kind, formula, printed, &mut io::stderr())
            }),
        });
    done.unwrap_or_else(|e| {
        let e = flag_in_formula(e, formula, dashes);
        report(&e, Some(formula), &mut io::stderr())
    })
}

/// `tapeout verify`: runs it, prints the report, returns the exit code. On a
/// terminal, stderr gets a progress line so a long run doesn't look hung (in
/// a pipe its `\r`s would be junk). It's cosmetic, so write errors are dropped.
fn run_verify(count: u64, seed: u64) -> i32 {
    let mut err = io::stderr();
    let every = if err.is_terminal() { PROGRESS_EVERY } else { 0 };
    let v = verify_drawing(count, seed, every, &mut err);
    let printed = emit(&verify::report(&v));
    verify_exit(&v, printed, &mut err)
}

/// How often the progress line moves, in designs: about a tenth of a second
/// at release speed, so it visibly moves and redrawing costs nothing.
const PROGRESS_EVERY: u64 = 1000;

/// Runs the designs, drawing the progress line into `err` every `every`
/// designs (0: never); apart from [`run_verify`] so a test can pass a buffer.
fn verify_drawing(count: u64, seed: u64, every: u64, err: &mut impl Write) -> verify::Verification {
    let mut drew = false;
    let v = verify_with(count, seed, every, |done| {
        drew = true;
        err.write_all(progress_line(done, count).as_bytes()).ok();
    });
    if drew {
        // Spaces, not the erase-line escape: some Windows consoles print it.
        let blank = " ".repeat(progress_line(count, count).len() - 1);
        err.write_all(format!("\r{blank}\r").as_bytes()).ok();
    }
    v
}

/// One progress line, `\r` first so each overwrites the last.
fn progress_line(done: u64, count: u64) -> String {
    format!("\rverify  {done} of {count} designs")
}

/// The exit code after a `verify` report: a failure is exit 2 with the bug
/// block even if stdout failed too, as a retry can fix a disk but not a bug.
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

/// The exit code after a `--break` report: a fault no check caught is my
/// bug, so as in [`verify_exit`] it gets the bug block and exit 2.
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

/// Turns the raw arguments into a [`Cmd`]; every error is an [`Error::Usage`].
///
/// `--help`, then `--version`, before any `--` beat the rest of the line, even
/// a typo or non-UTF-8: whoever typed them wants that. `--no-color` may repeat,
/// since an alias plus a typed flag is common. Other words are joined with
/// spaces, so `tapeout y = a ^ b` works unquoted; an empty one counts, so the
/// parser can explain `tapeout ''`.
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
    // `verify` is a command only as the first word, so no formula is ever
    // shadowed. A lone `help` or `version` would be a bad formula anyway.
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
    // Flags alone get named; only an empty command line gets the bare usage.
    if words.is_empty() && !args.is_empty() {
        let msg = format!("no formula given\n{USAGE}");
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

/// Swaps in a better hint when the parser stopped at one of my flags, or at a
/// count after `verify`, typed inside the formula: there the parser's hint
/// (about NOT, or names) would mislead. The error and caret stay as they were.
fn flag_in_formula(e: Error, formula: &str, dashes: bool) -> Error {
    let Error::Parse { col, msg, hint } = e else {
        return e;
    };
    let rest: String = formula.chars().skip(col.saturating_sub(1)).collect();
    let word = rest.split(' ').next().unwrap_or("");
    // Without `--`, the flag can only be inside the quotes; I don't send
    // someone who never typed `--` looking for one.
    let place = if dashes {
        "before -- and outside the quotes"
    } else {
        "outside the formula's quotes"
    };
    let hint = if FLAGS.contains(&word) || word.starts_with("--break=") {
        Some(format!("'{}' is a flag: put it {place}", echoed(word)))
    } else if col == 8 && formula.starts_with("verify ") {
        // Column 8 is right after a leading `verify `: the command was meant.
        Some(VERIFY_FIRST.to_owned())
    } else {
        hint
    };
    Error::Parse { col, msg, hint }
}

/// Reads the arguments after `verify`: `[N] [--seed S] [--no-color]`, in any
/// order. The seed is decimal or `0x` hex, as the reports print it, so one
/// copied from a failure works as is. `--no-color` is there for symmetry.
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
            // A second `--seed` is refused: one of the two would be ignored.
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

/// Every argument as text, or an error naming the first non-UTF-8 one by
/// position, as its content can't be printed. `std::env::args` would panic
/// instead, which is why [`cli`] reads `args_os`.
fn utf8_args(args: &[OsString]) -> Result<Vec<&str>, Error> {
    let mut text = Vec::with_capacity(args.len());
    for (i, arg) in args.iter().enumerate() {
        let Some(arg) = arg.to_str() else {
            let msg = format!("argument {} is not valid UTF-8", i + 1);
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

/// Turns the word after `--break` into a [`Kind`], or a usage error for a
/// missing or unknown kind.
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

/// Builds an [`Error::Usage`] with a hint.
fn usage(msg: String, hint: &str) -> Error {
    Error::Usage {
        msg,
        hint: Some(hint.to_owned()),
    }
}

/// The error for an argument that looks like a flag but isn't one of mine.
/// `-a` is more likely NOT and `--seed` is `verify`'s, so each gets its own
/// hint. The usage rides in the message, so [`report`] needs no special case.
fn unknown_option(arg: &str) -> Error {
    // `-v`, `-help` and `-version` parse as formulas, but nobody means NOT v.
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

/// Prints an error to `w` and returns its exit code.
///
/// A user error gets `error:`, the formula with a caret under the column, and
/// a `hint:`; an exit-2 error is my bug and gets the bug block instead. It's
/// one write, as stderr is unbuffered and a write failing halfway would leave
/// half a message. If that fails there's nowhere left to say so, so I don't.
// ANCHOR: report
fn report(err: &Error, formula: Option<&str>, w: &mut impl Write) -> i32 {
    let text = match err {
        Error::Usage { msg, hint: None } => format!("{msg}\n"),
        Error::VerifyFailed { count, seed } => format!(
            "error: {err}\n{NOT_YOURS_VERIFY}\n{}",
            bug_tail(Some(format!("tapeout verify {count} --seed {seed:#X}")))
        ),
        Error::BreakNotCaught { kind } | Error::BreakSiteLost { kind } => format!(
            "error: {err}\n{}\n{}",
            if matches!(err, Error::BreakNotCaught { .. }) {
                NOT_YOURS_BREAK
            } else {
                NOT_YOURS
            },
            bug_tail(formula_repro(formula).map(|r| format!("{r} --break {kind}")))
        ),
        // Keyed on the exit code, not `Drc | Lvs`, so a new exit-2 variant
        // gets the bug block too.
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
                // The caret lines up because `printable` maps each character
                // to one; `saturating_sub` just stops a column 0 panicking.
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

/// Writes `text` to stdout and returns the exit code for how it went.
///
/// Not `println!`, which panics when a write fails. A closed pipe (`| head`)
/// is the reader saying "enough", so exit 0; Rust ignores SIGPIPE, so it
/// arrives as `BrokenPipe`. Anything else, like a full disk, is exit 1. I
/// flush myself because the flush at exit ignores errors.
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

/// Decides whether to colour the output, as a pure function so tests can
/// cover every case without a terminal. `TERM=dumb` (Emacs' shell buffer)
/// prints escapes as text, and on Windows only Windows Terminal (`WT_SESSION`)
/// or a Unix-style terminal (`TERM`) shows them, not the classic console.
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

/// Makes user text safe to echo on a terminal: every character outside
/// printable ASCII (space to `~`) becomes one `?`.
///
/// Raw, ESC can clear the screen, CR overwrites the error, tab and LF throw
/// the caret off, and combining marks, right-to-left text and wide characters
/// move glyphs. The error names a bad character by code point anyway, and
/// one `?` each keeps the caret lined up. Every echo of user text goes here.
// ANCHOR: printable
fn printable(s: &str) -> String {
    s.chars()
        .map(|c| if matches!(c, ' '..='~') { c } else { '?' })
        .collect()
}
// ANCHOR_END: printable

/// A flag value or stray word for an error, [`printable`] and cut to
/// [`ECHO_MAX`] characters so a huge argument still gets a one-line error.
/// No caret points into these, so cutting one moves nothing.
fn echoed(s: &str) -> String {
    match s.char_indices().nth(ECHO_MAX) {
        Some((cut, _)) => format!("{}...", printable(&s[..cut])),
        None => printable(s),
    }
}

/// How many characters [`echoed`] keeps: enough for any real flag, kind or
/// number (a seed has at most 20 digits), and short enough for 80 columns.
const ECHO_MAX: usize = 20;

/// The block my panic hook prints, pure so a test can check it without a
/// panic. `msg` goes through [`printable`], as it may quote user text.
// ANCHOR: internal_error_lines
fn internal_error_lines(at: &str, msg: &str, formula: Option<&str>) -> String {
    format!(
        "{CRASHED}\n  at {at}: {}\n{}",
        printable(msg),
        bug_tail(formula_repro(formula))
    )
}
// ANCHOR_END: internal_error_lines

/// The last lines of every bug block: the repro command, if there's a safe
/// one, and where to report it. The build identity pins the exact binary.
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

/// Where to report a bug. A blind build's bug is the one I planted
/// (`tapeout::BLIND`), so it says what was switched off instead.
fn report_line() -> String {
    match BLIND {
        Some((name, what)) => format!("  {name}: this build's {what} on purpose\n"),
        None => concat!("  report: ", env!("CARGO_PKG_REPOSITORY"), "/issues/new\n").into(),
    }
}

/// The repro command `tapeout '<formula>'`, only for a formula within
/// `[a-z0-9_ ~!&^|()=;\t]`, which single quotes keep literal in sh-style
/// shells and PowerShell; anything else would do more than reproduce the bug.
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

/// The short commit hash from CI's `GITHUB_SHA`. A local build says `dev`
/// and a blind build names its switch, so neither passes for a release;
/// `get(..7)` prints an oddly short value whole instead of panicking.
fn commit() -> &'static str {
    let sha = option_env!("GITHUB_SHA").map_or("dev", |s| s.get(..7).unwrap_or(s));
    BLIND.map_or(sha, |(name, _)| name)
}

/// The one-line build identity: `tapeout 0.1.4 (abc1234, linux-x86_64)`.
/// The release smoke job checks it on every downloaded binary.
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
#[path = "main/tests.rs"]
mod tests;
