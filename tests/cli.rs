//! The command line, tested from the outside: the real binary, real
//! arguments, real pipes.
//!
//! These are the tests for the part of tapeout a judge touches first. They
//! pin the exact bytes on stdout and stderr and the exit code for the inputs
//! people try when they want to break a CLI: no arguments, unknown flags, a
//! formula that starts with `-`, control characters, a 30,000-byte argument,
//! bytes that aren't UTF-8, a closed pipe, a full disk.
//!
//! Most error texts are compared whole, not with `contains`, because the
//! spec (§5.3) fixes every line, and a stray extra line (a second hint, a
//! Rust panic message, an escape character) is exactly the kind of thing a
//! `contains` check would miss.

mod support;

use std::io::Write;
use std::process::Stdio;
use support::{finish, tapeout, tapeout_cmd};

/// The usage block (spec §5.2), as printed on stderr with no arguments and
/// after an unknown option.
///
/// The spec's usage has a `tapeout verify  ·  ` part on the second line;
/// it stays out until `verify` exists, so the usage never offers a command
/// that would fail.
const USAGE: &str = "usage: tapeout '<formula>'      e.g. tapeout '(a&b)|~c'
       tapeout --help";

/// The help text for what has merged so far (spec §5.2): no `verify` lines,
/// no `--break` option, usage part or examples, no two-output `;` line.
///
/// I write it out in full here, instead of importing the binary's copy, so
/// the test is an independent statement of the spec: a typo in either copy
/// fails it.
const HELP: &str = "tapeout 0.1.0: a boolean formula in, a verified two-layer chip layout out

usage:
  tapeout '<formula>' [--no-color]

formula:
  a & b  AND    a | b  OR    a ^ b  XOR    ~a or !a  NOT    ( ) group    0 1
  ~ binds tightest, then &, then ^, then |:  a | b & c  means  a | (b & c)
  y = <formula> names the output (default: out)
  at most 4 inputs, 8 gates, 256 bytes; names are a-z then a-z 0-9 _ (max 8)
  quote it: '...' in bash, zsh and PowerShell; \"...\" in cmd

options:
  --no-color     plain output (also NO_COLOR=1, TERM=dumb, or when piped)
  -h, --help     this help          -V, --version   version and build

exit codes: 0 all checks pass (or --break was caught) · 1 bad input ·
            2 tapeout rejected its own layout (a bug in tapeout; please report)

examples:
  tapeout '(a&b)|~c'
  tapeout 'y = s&a | ~s&b'           2-to-1 multiplexer
";

/// The hint every "formula uses a character it can't" error ends with
/// (spec §5.3 item 15).
const HINT_CHARS: &str = "hint: formulas use a-z 0-9 _ ~ ! & ^ | ( ) = ; and spaces\n";

/// Spec §5.3 item 2 end to end: a parse error exits 1 and prints the error,
/// the formula, a caret under column 4 (just past the text, where the
/// missing operand belongs) and the hint, and nothing on stdout.
#[test]
fn parse_error_exit_1_with_caret() {
    let r = tapeout(["a &"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        "error: expected operand at column 4\na &\n   ^\nhint: '&' needs a signal on each side, e.g. 'a & b'\n"
    );
    assert_eq!(r.stdout, "");
}

/// The caret counts characters, and the echo turns a tab into one `?`
/// (spec §5.8), so the caret still lands under `é` at column 5: a tab
/// echoed as itself would push the text right by up to 8 columns, and `é`
/// counted as its 2 UTF-8 bytes would push the caret one too far.
#[test]
fn caret_aligns_after_tab_and_wide_char() {
    let r = tapeout(["a\t& é"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        format!("error: unexpected 'é' at column 5\na?& é\n    ^\n{HINT_CHARS}")
    );
}

/// A formula holding `ESC [2J` (the "clear screen" sequence) must not clear
/// the judge's screen when tapeout echoes it back: the echo shows `?[2J`
/// and no ESC byte reaches stderr at all.
#[test]
fn control_chars_escaped_in_error_echo() {
    let r = tapeout(["a & \x1b[2J"]);
    assert_eq!(r.code, 1);
    assert!(!r.stderr.contains('\x1b'), "{:?}", r.stderr);
    assert_eq!(
        r.stderr,
        format!("error: unexpected U+001B at column 5\na & ?[2J\n    ^\n{HINT_CHARS}")
    );
}

/// Spec §5.3 item 28: an unknown long option prints the error, the usage
/// and the hint that points at `--help`, and exits 1.
#[test]
fn unknown_flag_usage() {
    let r = tapeout(["--frobnicate"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        format!(
            "error: unknown option '--frobnicate'\n{USAGE}\nhint: tapeout --help lists every option\n"
        )
    );
}

/// Spec §5.3 item 29: `-a` is the most likely way to type "NOT a" by
/// mistake, so its hint says how to write NOT and how to pass a formula
/// that really starts with `-`.
#[test]
fn dash_a_hints_not() {
    let r = tapeout(["-a"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        format!(
            "error: unknown option '-a'\n{USAGE}\nhint: for NOT write ~a, or put -- before a formula that starts with -\n"
        )
    );
}

/// After `--`, `-a` is formula text, so the error comes from the parser
/// (the `-` at column 1), not from the option reader.
#[test]
fn double_dash_allows_leading_dash() {
    let r = tapeout(["--", "-a"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        format!("error: unexpected '-' at column 1\n-a\n^\n{HINT_CHARS}")
    );
}

/// `--no-color` may be given more than once (an alias plus a typed flag is
/// common); the repeat is not an error.
#[test]
fn repeated_no_color_ok() {
    let r = tapeout(["--no-color", "--no-color", "a&b"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
}

/// Spec §5.3 item 30: `--no-color=1` gets its own message, not "unknown
/// option", because the option is known and only the value is wrong.
#[test]
fn no_color_with_value_is_usage() {
    let r = tapeout(["--no-color=1", "a&b"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        "error: --no-color takes no value\nhint: use --no-color\n"
    );
}

/// `-V` wins over a formula next to it (spec §5.1): the version prints and
/// the formula is never run.
#[test]
fn version_wins() {
    let r = tapeout(["-V", "a&b"]);
    assert_eq!(r.code, 0);
    assert!(r.stdout.starts_with("tapeout 0.1.0"), "{}", r.stdout);
}

/// `-h` prints exactly the help for what has merged so far, on stdout, and
/// exits 0; `-V` prints the one-line build identity.
#[test]
fn help_and_version() {
    let r = tapeout(["-h"]);
    assert_eq!(r.code, 0);
    assert_eq!(r.stdout, HELP);
    assert_eq!(r.stderr, "");

    let r = tapeout(["-V"]);
    assert_eq!(r.code, 0);
    assert!(r.stdout.starts_with("tapeout 0.1.0 ("), "{}", r.stdout);
}

/// No arguments: exactly the usage on stderr, exit 1, and no `hint:` line,
/// because the usage already says what to type.
#[test]
fn no_args_usage_exit_1() {
    let no_args: [&str; 0] = [];
    let r = tapeout(no_args);
    assert_eq!(r.code, 1);
    assert_eq!(r.stderr, format!("{USAGE}\n"));
    assert_eq!(r.stdout, "");
}

/// A reader that closed early (`tapeout --help | head -c0`) has everything
/// it wanted, so tapeout exits 0 without a word, and in particular without
/// the panic `println!` would raise on a closed pipe.
#[test]
fn broken_pipe_no_panic() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let r = finish(tapeout_cmd().arg("--help").stdout(writer).output().unwrap());
    assert_eq!(r.code, 0, "{}", r.stderr);
}

/// stdout on a full disk (`/dev/full` answers every write with ENOSPC) is
/// a real failure: spec §5.3 item 41, exit 1, the OS's own reason, no hint.
#[cfg(target_os = "linux")]
#[test]
fn stdout_full_errors_cleanly() {
    let full = std::fs::File::options()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let r = finish(tapeout_cmd().arg("-V").stdout(full).output().unwrap());
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        "error: could not write output: No space left on device (os error 28)\n"
    );
}

/// With stderr on a full disk there's nowhere left to report anything, but
/// the exit code still has to say "bad input". Exit 1 (and not 2, or 101,
/// or a signal) also shows no panic happened, since stderr can't be read.
#[cfg(target_os = "linux")]
#[test]
fn stderr_full_still_exits_1() {
    let full = std::fs::File::options()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let r = finish(tapeout_cmd().arg("").stderr(full).output().unwrap());
    assert_eq!(r.code, 1);
}

/// tapeout never reads stdin: with no arguments and a formula waiting on a
/// pipe, it prints the usage and exits 1 straight away.
///
/// I keep my end of the pipe open while I wait. A binary that read stdin
/// would block here forever (and CI's time limit would fail the run), and
/// one that took the piped text as its formula would exit 0; this test
/// catches both.
#[test]
fn piped_stdin_is_ignored() {
    let mut child = tapeout_cmd()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    // The child may already have exited and closed the pipe, so a failed
    // write is fine; what matters is how it exited.
    let _ = stdin.write_all(b"a&b\n");
    let r = finish(child.wait_with_output().unwrap());
    drop(stdin);
    assert_eq!(r.code, 1);
    assert_eq!(r.stderr, format!("{USAGE}\n"));
}

/// A 30,000-byte argument is refused by its length before a single
/// character is parsed (spec §5.3 item 17) and isn't echoed back.
#[test]
fn huge_arg() {
    let r = tapeout(["a".repeat(30_000)]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        "error: formula is 30000 bytes; the limit is 256\nhint: 4 inputs and 8 gates fit easily in 256 bytes; remove repeated terms\n"
    );
}

/// A NUL byte can't be part of a command-line argument on any OS, so the
/// spawn itself fails before tapeout runs. This pins that the case is the
/// OS's to refuse, and that asking for it is an error, not a test panic.
#[test]
fn nul_in_arg_rejected_by_os() {
    let spawned = tapeout_cmd().arg("a\0b").output();
    assert!(spawned.is_err(), "the OS accepted a NUL in an argument");
}

/// Spec §5.3 item 31: an argument that isn't valid UTF-8 (a stray `0xFF`
/// byte on Unix, a lone surrogate on Windows) is an error naming its
/// position, not a panic (`std::env::args` would panic on it).
#[test]
fn non_utf8_arg_exit_1() {
    #[cfg(unix)]
    let bad = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(b"\xff").to_owned()
    };
    #[cfg(windows)]
    let bad = {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0xD800])
    };
    let r = tapeout([bad]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        "error: argument 1 is not valid UTF-8\nhint: formulas are ASCII: a-z 0-9 _ ~ ! & ^ | ( ) = ;\n"
    );
}

/// The CLI half of Task 12's guard test: a second output is refused with
/// exit 1 and the caret on the `;` at column 8 (the parser's half lives in
/// `parse.rs`).
#[test]
fn semicolon_rejected_until_merged() {
    let r = tapeout(["s = a^b; co = a&b"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        "error: multiple outputs are not supported in this build\ns = a^b; co = a&b\n       ^\nhint: run one output at a time, e.g. 'co = a & b'\n"
    );
}

/// Flags may come after the formula (spec §5.1): `'a&b' --no-color` runs
/// the formula `a&b`, rather than reading `--no-color` as formula text.
#[test]
fn flags_anywhere() {
    let r = tapeout(["a&b", "--no-color"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
}
