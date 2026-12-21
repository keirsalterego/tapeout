//! The command line, tested from the outside: the real binary, real
//! arguments, real pipes.
//!
//! These are the tests for the part of tapeout a judge touches first. They
//! pin the exit code and the exact bytes on stderr (and, for a few, that
//! stdout stays empty) for the inputs people try when they want to break a
//! CLI: no arguments, unknown flags, a formula that starts with `-`,
//! control characters, a 30,000-byte argument, bytes that aren't UTF-8, a
//! closed pipe, a full disk.
//!
//! Most error texts are compared whole, not with `contains`: a stray extra
//! line (a second hint, a Rust panic message, an escape character) is
//! exactly the kind of thing a `contains` check would miss.

mod support;

use std::io::Write;
use std::process::Stdio;
use support::{finish, tapeout, tapeout_cmd};

/// The usage block, as printed on stderr with no arguments and
/// after an unknown option.
const USAGE: &str = "usage: tapeout '<formula>'      e.g. tapeout '(a&b)|~c'
       tapeout verify  ·  tapeout --help";

/// The hero formula, the one the README and the book lead with.
const HERO: &str = "(a&b)|~c";

/// The help text. I write it out in full here, instead of importing the
/// binary's copy, so the test is an independent statement of the help: a typo
/// in either copy fails it.
const HELP: &str = "tapeout 0.1.3: a boolean formula in, a verified two-layer chip layout out

usage:
  tapeout '<formula>' [--no-color] [--break KIND]
  tapeout verify [N] [--seed S]  check N random chips (default 10000, about 1 s)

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
";

/// The fallback hint for a character a formula can't use. Characters with
/// a hint of their own (`é`, `+`, a smart quote) end with that instead.
const HINT_CHARS: &str = "hint: formulas use a-z 0-9 _ ~ ! & ^ | ( ) = ; and spaces\n";

/// End to end: a parse error exits 1 and prints the error, the formula, a
/// caret under column 4 (just past the text, where the missing operand
/// belongs) and the hint, and nothing on stdout.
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

/// The echo turns a tab, and every other character outside printable
/// ASCII, into one `?`, so the caret lands under the bad character's `?`
/// at column 5: a tab echoed as itself would push the text right by up to
/// 8 columns. The message above names the character, so the echo hides
/// nothing. Bytes and characters give the same column here, since the
/// lexer stops at the first non-ASCII character and everything before an
/// error is ASCII; `col` in `src/parse.rs` counts characters anyway.
#[test]
fn caret_aligns_after_tab_and_wide_char() {
    let r = tapeout(["a\t& é"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        "error: unexpected 'é' (U+00E9) at column 5\na?& ?\n    ^\n\
         hint: names use the plain letters a-z: retype this one\n"
    );
    // An emoji is 4 bytes and, in most terminals, two cells wide; echoed
    // as one `?`, it takes one cell like everything else, so a caret after
    // it would line up too.
    let r = tapeout(["a\t& 😀 & b"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        format!("error: unexpected '😀' (U+1F600) at column 5\na?& ? & b\n    ^\n{HINT_CHARS}")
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

/// The echo hides the invisible characters the error names: a right-to-left
/// override, a zero-width space, a byte-order mark and a tag character each
/// become one `?`, so nothing reorders the line on screen and the caret
/// still points at the culprit.
#[test]
fn invisible_chars_escaped_in_error_echo() {
    for (bad, code) in [
        ('\u{202e}', "U+202E"),
        ('\u{200b}', "U+200B"),
        ('\u{feff}', "U+FEFF"),
        ('\u{e0041}', "U+E0041"),
        ('\u{34f}', "U+034F"),
        ('\u{301}', "U+0301"),
        ('\u{3164}', "U+3164"),
        ('\u{fe0f}', "U+FE0F"),
        // The combining marks outside U+0300-036F, one from each block,
        // and the other zero-width attachers.
        ('\u{1ab0}', "U+1AB0"),
        ('\u{1dc0}', "U+1DC0"),
        ('\u{20d0}', "U+20D0"),
        ('\u{fe20}', "U+FE20"),
        ('\u{17b4}', "U+17B4"),
        ('\u{1bca1}', "U+1BCA1"),
    ] {
        let r = tapeout([format!("a {bad}& b")]);
        assert_eq!(r.code, 1);
        assert!(!r.stderr.contains(bad), "{code} echoed raw");
        assert!(
            r.stderr.starts_with(&format!(
                "error: unexpected {code} at column 3\na ?& b\n  ^\n"
            )),
            "{:?}",
            r.stderr
        );
    }
}

/// An unknown long option prints the error, the usage and the hint that
/// points at `--help`, and exits 1.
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

/// `-a` is the most likely way to type "NOT a" by mistake, so its hint
/// says how to write NOT. (A formula that really starts with `-` goes after
/// `--`; `double_dash_allows_leading_dash` covers that.)
#[test]
fn dash_a_hints_not() {
    let r = tapeout(["-a"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        format!(
            "error: unknown option '-a'\n{USAGE}\nhint: for NOT write ~a, e.g. tapeout '~a & b'\n"
        )
    );
    // `-v`, `-help` and `-version` parse as a NOT too, but they are flags
    // typed with one dash, so the hint points at the help, not at `~`.
    for arg in ["-v", "-help", "-version"] {
        let r = tapeout([arg]);
        assert_eq!(r.code, 1);
        assert!(
            r.stderr
                .ends_with("hint: tapeout --help lists every option\n"),
            "{arg}: {}",
            r.stderr
        );
    }
}

/// After `--`, `-a` is formula text, so the error comes from the parser
/// (the `-` at column 1), not from the option reader.
#[test]
fn double_dash_allows_leading_dash() {
    let r = tapeout(["--", "-a"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        "error: unexpected '-' at column 1\n-a\n^\nhint: '-' is not an operator here: for NOT write ~a\n"
    );
}

/// A flag after `--` is formula text too, but the hint says it's a flag and
/// where it goes, on both paths: a plain run and a `--break` run.
#[test]
fn flag_after_double_dash_gets_the_flag_hint() {
    let plain = tapeout(["--", "a&b", "--help"]);
    assert_eq!(plain.code, 1);
    assert_eq!(
        plain.stderr,
        "error: unexpected '-' at column 5\na&b --help\n    ^\n\
         hint: '--help' is a flag: put it before -- and outside the quotes\n"
    );
    let planted = tapeout(["--break", "short", "--", "a&b", "--no-color"]);
    assert_eq!(planted.code, 1);
    assert!(
        planted
            .stderr
            .ends_with("hint: '--no-color' is a flag: put it before -- and outside the quotes\n"),
        "{}",
        planted.stderr
    );
}

/// `--no-color` may be given more than once (an alias plus a typed flag is
/// common); the repeat is not an error.
#[test]
fn repeated_no_color_ok() {
    let r = tapeout(["--no-color", "--no-color", "a&b"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
}

/// `--no-color=1` gets its own message, not "unknown option", because the
/// option is known and only the value is wrong.
#[test]
fn no_color_with_value_is_usage() {
    let r = tapeout(["--no-color=1", "a&b"]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        "error: --no-color takes no value\nhint: use --no-color\n"
    );
}

/// `-V` wins over a formula next to it: the version prints and the formula
/// is never run.
#[test]
fn version_wins() {
    let r = tapeout(["-V", "a&b"]);
    assert_eq!(r.code, 0);
    assert!(r.stdout.starts_with("tapeout 0.1.3"), "{}", r.stdout);
    assert_eq!(r.stdout.lines().count(), 1, "no chip after the version");
}

/// `-h` prints exactly the help, on stdout, within 80 columns, and exits 0;
/// `-V` prints the one-line build identity.
#[test]
fn help_and_version() {
    let r = tapeout(["-h"]);
    assert_eq!(r.code, 0);
    assert_eq!(r.stdout, HELP);
    assert_eq!(r.stderr, "");
    assert!(HELP.lines().all(|l| l.chars().count() <= 80), "{HELP}");

    let r = tapeout(["-V"]);
    assert_eq!(r.code, 0);
    assert!(r.stdout.starts_with("tapeout 0.1.3 ("), "{}", r.stdout);
    assert_eq!(r.stdout.lines().count(), 1, "{}", r.stdout);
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

/// Every way to make output, the same five for the full-disk test below:
/// the help, the version, a chip, a planted fault and a `verify` run each
/// write through their own call, so each one has to meet a dead stdout the
/// same way.
const EVERY_OUTPUT: [&[&str]; 5] = [
    &["--help"],
    &["-V"],
    &["(a&b)|~c"],
    &["(a&b)|~c", "--break", "swap"],
    &["verify", "3"],
];

/// A reader that closed early (`tapeout --help | head -c0`) has everything
/// it wanted, so tapeout exits 0 without a word, and in particular without
/// the panic `println!` would raise on a closed pipe.
#[test]
fn broken_pipe_no_panic() {
    for args in EVERY_OUTPUT {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let r = finish(tapeout_cmd().args(args).stdout(writer).output().unwrap());
        assert_eq!(r.code, 0, "{args:?}: {}", r.stderr);
        assert_eq!(r.stderr, "", "{args:?}: a closed reader gets no error");
    }
}

/// stdout on a full disk (`/dev/full` answers every write with ENOSPC) is
/// a real failure: exit 1, the OS's own reason, and a hint to check where
/// the output goes.
#[cfg(target_os = "linux")]
#[test]
fn stdout_full_errors_cleanly() {
    for args in EVERY_OUTPUT {
        let full = std::fs::File::options()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let r = finish(tapeout_cmd().args(args).stdout(full).output().unwrap());
        assert_eq!(r.code, 1, "{args:?}");
        assert_eq!(
            r.stderr,
            "error: could not write output: No space left on device (os error 28)\n\
             hint: check the disk, or the file or pipe the output goes to\n",
            "{args:?}"
        );
    }
}

/// A *closed* stdout (`tapeout -V >&-`) behaves exactly like `> /dev/null`:
/// exit 0, no panic. That's Rust's runtime, not tapeout: on Unix, before
/// `main` runs, it reopens any closed standard descriptor on `/dev/null`, so
/// later file opens can't land on descriptor 1 by accident. There is no
/// write error left to report, and the README lists this as a known limit
/// rather than claim a check that can't exist without `unsafe`.
#[cfg(unix)]
#[test]
fn closed_stdout_behaves_like_dev_null() {
    let r = finish(
        std::process::Command::new("sh")
            .args(["-c", "exec \"$0\" -V >&-", env!("CARGO_BIN_EXE_tapeout")])
            .output()
            .unwrap(),
    );
    assert_eq!(r.code, 0);
    assert_eq!(r.stderr, "");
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
/// character is parsed and isn't echoed back.
#[test]
fn huge_arg() {
    let r = tapeout(["a".repeat(30_000)]);
    assert_eq!(r.code, 1);
    assert_eq!(
        r.stderr,
        "error: formula is 30000 bytes; the limit is 256\nhint: 4 inputs and 15 gates fit: shorten names, drop spaces or repeated terms\n"
    );
}

/// An argument that isn't valid UTF-8 (a stray `0xFF` byte on Unix, a lone
/// surrogate on Windows) is an error naming its position, not a panic
/// (`std::env::args` would panic on it).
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

/// The half adder, two outputs over two inputs, runs and exits
/// 0. Synthesis builds it in 3 gates: XR2 for the sum, and for the carry a
/// NAND and an inverter (cheaper than a NOR of two inverted inputs).
#[test]
fn half_adder_3_gates() {
    let src = "s = a^b; co = a&b";
    let d = tapeout::parse::parse(src).unwrap();
    assert_eq!(tapeout::synth::synth(&d).unwrap().gates.len(), 3);
    assert_eq!(tapeout(["--no-color", src]).code, 0);
}

/// Both forms of the full adder (6 gates: 3 XR2 and 3 ND2; and
/// the 8-gate majority-carry form) route, pass DRC, and pass LVS with the
/// two-output wording, on every input row of both outputs.
#[test]
fn full_adder_routes_and_passes() {
    for src in [
        "s = a^b^c; co = a&b | c&(a^b)",
        "s = a^b^c; co = a&b | a&c | b&c",
    ] {
        let r = tapeout(["--no-color", src]);
        assert_eq!(r.code, 0, "{src}: {}", r.stderr);
        assert!(
            r.stdout
                .contains("\nDRC   pass  wiring rules: 0 violations\n"),
            "{src}"
        );
        assert!(
            r.stdout.contains(
                "\nLVS   pass  the drawn chip computes both formulas (pins + 8/8 rows each)\n"
            ),
            "{src}"
        );
    }
}

/// With two outputs, a constant or bare-wire output is named in its error, so
/// the user knows which of the outputs to fix.
#[test]
fn per_output_constant_named() {
    let r = tapeout(["s = a^b; co = 0"]);
    assert_eq!(r.code, 1);
    assert!(
        r.stderr
            .starts_with("error: output co is always 0: nothing to fabricate\n"),
        "{}",
        r.stderr
    );
    let r = tapeout(["s = a^b; co = a"]);
    assert_eq!(r.code, 1);
    assert!(
        r.stderr
            .starts_with("error: output co is just input a: nothing to fabricate\n"),
        "{}",
        r.stderr
    );
}

/// The 15-gate budget counts both outputs together. A 3-input XOR of a, b
/// and d with "at least two of a, b, c and d" is exactly 15 gates and
/// fits; a 4-input XOR with the same second output is 16 and is refused.
#[test]
fn two_outputs_4_inputs_15_gates() {
    let fits = "x = a^b^d; y = a&b|c&d|a&c|b&d|a&d|b&c";
    let d = tapeout::parse::parse(fits).unwrap();
    assert_eq!(tapeout::synth::synth(&d).unwrap().gates.len(), 15);
    assert_eq!(tapeout(["--no-color", fits]).code, 0);
    let r = tapeout(["x = a^b^c^d; y = a&b|c&d|a&c|b&d|a&d|b&c"]);
    assert_eq!(r.code, 1);
    assert!(
        r.stderr
            .starts_with("error: too large: 16 gates (max 15)\n"),
        "{}",
        r.stderr
    );
}

/// A small `verify` run passes every check, exits 0, and ends on the PASS
/// line.
#[test]
fn verify_small_n() {
    let r = tapeout(["verify", "3", "--seed", "1"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let last = r.stdout.lines().last().unwrap();
    assert!(last.starts_with("verify: PASS  3 designs · "), "{last}");
}

/// The checkers are checked. Built with `--features blind-lvs`, LVS skips
/// its structural half, so a swap of two pins that leaves the answer alone
/// gets through it, and `verify` must fail on the first design it sweeps,
/// exiting 2 as for any bug in tapeout. The binary must say it's blind, in
/// `-V` and in the bug block, so nobody files the planted bug as a real one.
///
/// `--break swap` still prefers a swap that changes the answer, so on the
/// hero it plants `a` and `c` crossed and the functional half alone catches
/// it. On `a^b` the only swap crosses the XOR's own two inputs, which
/// changes nothing a row can show: it gets past the blind LVS, and the
/// report must say "caught: NO" and exit 2.
///
/// The default build isn't blind, so the default run leaves this test out;
/// CI runs it with `cargo test --features blind-lvs --test cli blind`. It's
/// the only pin for five behaviours of the blind path (the H50 code review
/// broke each one and the default run stayed green): `swap_site` keeping a
/// swap that passes, the `caught: NO` line, its exit 2, and the `blind-lvs`
/// marks in `-V` and the bug block. A plain `cargo test` can't see them.
#[cfg(feature = "blind-lvs")]
#[test]
fn verify_catches_a_blind_lvs() {
    let what = "LVS skips its structural half";
    blind_build_fails_verify(
        "blind-lvs",
        what,
        "case 0 'c&b': layout edits caught or harmless",
    );
    let r = tapeout(["--no-color", "(a&b)|~c", "--break", "swap"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let lvs = "LVS   FAIL     functional: output out is 0 at a=1 b=0 c=0, should be 1\n";
    assert!(r.stdout.contains(lvs), "{}", r.stdout);
    let caught = "caught: the planted swap was found by LVS (functional)\n";
    assert!(r.stdout.ends_with(caught), "{}", r.stdout);
    let r = tapeout(["--no-color", "a^b", "--break", "swap"]);
    assert_eq!(r.code, 2, "{}", r.stderr);
    let missed = "caught: NO, the planted swap passed every check\n";
    assert!(r.stdout.ends_with(missed), "{}", r.stdout);
}

/// Built with `--features blind-rows`, LVS skips its functional half, and
/// `verify` must fail on its first design. The sweeps can't show it: every
/// pin swap also breaks the structural half, which still runs, and a layout
/// edit is caught by DRC or leaves the netlist as it was. What catches it
/// is check 2's second attack, the chip signed off against the formula's
/// complement, which only the rows can refuse. The H50 re-check found that
/// before the attack, this build passed `verify`. CI runs it with
/// `--features blind-rows`.
#[cfg(feature = "blind-rows")]
#[test]
fn verify_catches_a_blind_lvs_rows_half() {
    let what = "LVS skips its functional half";
    blind_build_fails_verify(
        "blind-rows",
        what,
        "case 0 'c&b': LVS structural and functional",
    );
}

/// Built with `--features blind-drc`, DRC reports nothing, and `verify` must
/// fail where the corruption sweep's metal edits start getting through: on
/// case 0 every edit is still caught by LVS or proven harmless, on case 1
/// one is neither. CI runs it with `--features blind-drc`.
#[cfg(feature = "blind-drc")]
#[test]
fn verify_catches_a_blind_drc() {
    let failed = "case 0 'c&b': layout edits caught or harmless";
    blind_build_fails_verify("blind-drc", "DRC reports no violations", failed);
}

/// What every blind build must do: name its switch in `-V`, fail `verify 20`
/// with exit 2 on the `failed:` line given, and end the bug block by saying
/// what was switched off, never with the issue tracker.
#[cfg(any(feature = "blind-lvs", feature = "blind-rows", feature = "blind-drc"))]
fn blind_build_fails_verify(name: &str, what: &str, failed: &str) {
    let v = tapeout(["-V"]);
    let label = format!("tapeout {} ({name}, ", env!("CARGO_PKG_VERSION"));
    assert!(v.stdout.starts_with(&label), "{}", v.stdout);
    let r = tapeout(["verify", "20"]);
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(
        r.stdout
            .ends_with(&format!("failed: {failed}\nverify: FAIL\n")),
        "{}",
        r.stdout
    );
    let blind = format!("  {name}: this build's {what} on purpose\n");
    assert!(r.stderr.ends_with(&blind), "{}", r.stderr);
    assert!(!r.stderr.contains("/issues/new"), "{}", r.stderr);
}

/// A run long enough to move the progress line draws none when stderr isn't
/// a terminal: in a log file its `\r` frames would pile up as junk. Here
/// stderr is a pipe, and 1,000 designs is one full interval.
#[test]
fn verify_draws_no_progress_into_a_pipe() {
    let r = tapeout(["verify", "1000"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert_eq!(r.stderr, "");
    let last = r.stdout.lines().last().unwrap();
    assert!(last.starts_with("verify: PASS  1000 designs · "), "{last}");
}

/// Bad `verify` arguments exit 1, with a message naming the word that didn't
/// fit.
#[test]
fn verify_bad_args_exit_1() {
    for (args, first) in [
        (
            vec!["verify", "abc"],
            "error: verify takes a count from 1 to 100000, got 'abc'",
        ),
        (
            vec!["verify", "0"],
            "error: verify takes a count from 1 to 100000, got '0'",
        ),
        (
            vec!["verify", "100001"],
            "error: verify takes a count from 1 to 100000, got '100001'",
        ),
        (
            vec!["verify", "--seed", "zz"],
            "error: --seed takes a number from 0 to 2^64 - 1, got 'zz'",
        ),
        (
            vec!["verify", "5", "x"],
            "error: verify takes [N] [--seed S] [--no-color], got 'x'",
        ),
    ] {
        let r = tapeout(args.clone());
        assert_eq!(r.code, 1, "{args:?}");
        assert_eq!(r.stderr.lines().next(), Some(first), "{args:?}");
    }
}

/// One seed, one run. Two runs with the same arguments print the same bytes
/// once the time at the end of the last line is removed, and a different
/// seed draws different designs.
#[test]
fn verify_same_seed_same_output() {
    let strip = |s: String| {
        s.rsplit_once(" · ")
            .map(|(head, _)| head.to_owned())
            .unwrap_or(s)
    };
    let a = tapeout(["verify", "3", "--seed", "7"]);
    let b = tapeout(["verify", "3", "--seed", "7"]);
    assert_eq!(a.code, 0);
    // Another seed must give other designs, so a CLI that ignored `--seed`
    // (deterministic too, and so invisible to the comparison above) fails
    // here: the edit count on the PASS line depends on the layouts drawn.
    let other = tapeout(["verify", "3", "--seed", "8"]);
    let edits = |s: &str| {
        s.lines()
            .last()
            .and_then(|l| l.split(" · ").nth(1))
            .map(str::to_owned)
    };
    assert_ne!(edits(&a.stdout), edits(&other.stdout));
    assert!(edits(&a.stdout).is_some_and(|e| e.ends_with(" edits")));
    assert_eq!(strip(a.stdout), strip(b.stdout));
}

/// `short`, `open` and `swap` on the hero and the 6-gate full adder all exit
/// 0 (the fault was caught), with the `planted:` line right before the check
/// lines, exactly one FAIL, the later checks `not run`, the last line saying
/// who caught it, and every line of the block within 80 columns. With
/// 8-character names, the longest the README allows, a DRC, LVS or
/// `planted:` line runs past 80; the rest of it goes on under the message,
/// so every line of every kind still fits.
#[test]
fn break_verdict_lines() {
    for src in [HERO, "s = a^b^c; co = a&b | c&(a^b)"] {
        for kind in ["short", "open", "swap"] {
            let r = tapeout(["--no-color", src, "--break", kind]);
            assert_eq!(r.code, 0, "{src} {kind}: {}", r.stderr);
            let lines: Vec<&str> = r.stdout.lines().collect();
            let at = lines.iter().position(|l| l.starts_with("planted: "));
            let block = &lines[at.expect("no planted: line") + 1..];
            let n = block.len();
            assert_eq!(block.iter().filter(|l| l.contains(" FAIL ")).count(), 1);
            assert!(block.iter().all(|l| l.chars().count() <= 80), "{block:?}");
            // Which check fails, by kind: a short or a cut is a wiring
            // fault DRC sees; a swap leaves the wiring legal, so DRC passes
            // and LVS catches it twice, the wrong row on a line of its own.
            let by = if kind == "swap" {
                assert_eq!(n, 5, "{block:?}");
                assert!(block[0].starts_with("DRC   pass "), "{block:?}");
                assert!(block[1].starts_with("LVS   FAIL     structural: "));
                assert!(block[2].starts_with("               (functional: output "));
                "LVS (structural and functional)"
            } else {
                assert_eq!(n, 4, "{block:?}");
                assert!(block[0].starts_with("DRC   FAIL "), "{block:?}");
                assert_eq!(block[1], "LVS   not run  the layout failed DRC");
                "DRC"
            };
            assert!(block[n - 2].starts_with("ATPG  not run "), "{src} {kind}");
            assert_eq!(
                block[n - 1],
                format!("caught: the planted {kind} was found by {by}"),
                "{src} {kind}"
            );
        }
    }
    let long = "carry_ou = carry_in ^ input_bb; sum_bits = carry_in & input_bb";
    for kind in ["short", "open", "swap", "stuck"] {
        let r = tapeout(["--no-color", long, "--break", kind]);
        assert_eq!(r.code, 0, "{kind}: {}", r.stderr);
        assert!(
            r.stdout.lines().all(|l| l.chars().count() <= 80),
            "{}",
            r.stdout
        );
        if kind == "swap" {
            let fold = "found net\n               carry_in\n               (functional";
            assert!(r.stdout.contains(fold), "{}", r.stdout);
        }
    }
}

/// `a&b` is one NAND and an inverter, and no crossing of its wires changes
/// the answer without feeding a gate its own output. So `--break swap` falls
/// back to the NAND's own two inputs: the function survives, LVS says why,
/// and only its structural half fails the chip. Both `X`s land on that cell.
#[test]
fn break_swap_falls_back_to_one_gate() {
    let r = tapeout(["--no-color", "a&b", "--break", "swap"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let block: Vec<&str> = r
        .stdout
        .lines()
        .skip_while(|l| !l.starts_with("planted: "))
        .collect();
    assert_eq!(
        block,
        [
            "planted: nets a and b swapped at cell 0 (ND2) pin A and cell 0 (ND2) pin B",
            "DRC   pass     wiring rules: 0 violations",
            "LVS   FAIL     structural: cell 0 (ND2) pin A: expected net a, found net b",
            "               (functional check passes: NAND is symmetric)",
            "ATPG  not run  the layout failed LVS",
            "caught: the planted swap was found by LVS (structural)",
        ]
    );
    assert_eq!(drawing(&r.stdout).matches('X').count(), 2, "{}", r.stdout);
}

/// The drawing marks the fault with an `X` on the tile `planted:` names, so
/// the picture shows the damage itself: the middle of the bridge on the west
/// edge for a short, the cut wire for an open. Rows count from the top of
/// the die, columns from its west edge, after the input-name column. A swap
/// crosses two pins, so it gets two `X`s, one on each, and its `planted:`
/// line names the two pins instead of a tile, so its key line leaves out
/// how to count tiles.
#[test]
fn break_marks_the_spot() {
    let at = |out: &str, x: usize, y: usize| {
        // The outline adds a row on top; the hero's one-letter labels plus a
        // space and the outline's `║` put tile 0 at column 3.
        out.lines().nth(y + 1).and_then(|l| l.chars().nth(3 + x))
    };
    let swap = tapeout(["--no-color", HERO, "--break", "swap"]);
    assert_eq!(
        drawing(&swap.stdout).matches('X').count(),
        2,
        "{}",
        swap.stdout
    );
    assert_eq!(
        (at(&swap.stdout, 7, 5), at(&swap.stdout, 16, 7)),
        (Some('X'), Some('X'))
    );
    assert!(
        swap.stdout
            .contains("at cell 0 (ND2) pin A and cell 1 (ND2) pin B\n")
    );
    // Nothing under a swap prints a coordinate, so its key line doesn't say
    // how to count tiles.
    assert!(
        swap.stdout
            .contains("\n     X the planted fault\nplanted: ")
    );
    for (kind, x, y) in [("short", 0, 6), ("open", 3, 0)] {
        let r = tapeout(["--no-color", HERO, "--break", kind]);
        assert_eq!(at(&r.stdout, x, y), Some('X'), "{kind}: {}", r.stdout);
        assert_eq!(drawing(&r.stdout).matches('X').count(), 1, "{kind}");
        let named = format!(" at x={x} y={y}");
        assert!(
            r.stdout
                .lines()
                .any(|l| l.starts_with("planted: ") && l.ends_with(&named)),
            "{kind}: {}",
            r.stdout
        );
        // Under the key, one more line says what the `X` is.
        assert!(
            r.stdout.contains(
                "\n     X the planted fault (x=0 y=0 is the top-left tile; x grows right, y down)\n"
            ),
            "{kind}"
        );
    }
}

/// The drawing part of a `--break` screen: every line before the key, which
/// spells `XR2` and `XOR` and so has `X`s of its own.
fn drawing(stdout: &str) -> String {
    stdout
        .lines()
        .take_while(|l| !l.starts_with("key "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Formulas with no site for the fault get a clean error, a hint, and
/// exit 1. `~(a&a)` builds (one NAND with both pins on `a`, an inverter by
/// logic but not a wire, so the command line keeps it), and none of its
/// wires is long enough to cut.
#[test]
fn break_no_site_exit_1() {
    for (src, kind, first) in [
        (
            "~a",
            "swap",
            "error: --break swap: no two-input cell with two different inputs to swap",
        ),
        (
            "~(a&a)",
            "swap",
            "error: --break swap: no two-input cell with two different inputs to swap",
        ),
        (
            "~a",
            "short",
            "error: --break short: needs two inputs to short together",
        ),
        (
            "~(a&a)",
            "open",
            "error: --break open: no wire long enough to cut",
        ),
    ] {
        let r = tapeout([src, "--break", kind]);
        assert_eq!(r.code, 1, "{src} {kind}");
        assert_eq!(r.stderr.lines().next(), Some(first));
        assert!(r.stderr.contains("\nhint: "), "{}", r.stderr);
    }
}

/// A formula that is a constant or a wire by logic, not by folding, gets
/// exactly what its folded twin gets at the command line, `--break` or
/// not: `a | ~a` what `a | 1` gets, `a & a` what `a & 1` gets. The library
/// still builds them (`constant_output_note`), because ATPG's redundant
/// faults need chips like that to be tested on.
#[test]
fn logic_constants_and_wires_refused_like_folded_ones() {
    let first = "error: constant output (always 1): nothing to fabricate";
    for (by_logic, by_folding) in [
        (&["a | ~a"][..], &["a | 1"][..]),
        (
            &["a & ~a", "--break", "stuck"],
            &["a & 0", "--break", "stuck"],
        ),
        (&["a & a"], &["a & 1"]),
        (&["x = b & (a | b); y = a & c"], &["x = b & 1; y = a & c"]),
    ] {
        let (r, folded) = (tapeout(by_logic), tapeout(by_folding));
        assert_eq!((r.code, folded.code), (1, 1), "{by_logic:?}");
        assert_eq!(r.stderr, folded.stderr, "{by_logic:?}");
        assert!(r.stdout.is_empty(), "{by_logic:?}: {}", r.stdout);
    }
    assert_eq!(tapeout(["a | ~a"]).stderr.lines().next(), Some(first));
}

/// A misspelled kind, a missing one and a second `--break` are
/// usage errors, exit 1.
#[test]
fn break_unknown_kind_usage() {
    for (args, first) in [
        (
            vec![HERO, "--break", "frob"],
            "error: --break takes short, open, swap or stuck, got 'frob'",
        ),
        (
            vec![HERO, "--break"],
            "error: --break needs a kind: short, open, swap or stuck",
        ),
        (
            vec![HERO, "--break", "short", "--break", "open"],
            "error: --break given twice",
        ),
    ] {
        let r = tapeout(args.clone());
        assert_eq!(r.code, 1, "{args:?}");
        assert_eq!(r.stderr.lines().next(), Some(first), "{args:?}");
    }
}

/// `--help` names every kind in `KINDS`.
#[test]
fn break_kinds_in_help() {
    let help = tapeout(["--help"]).stdout;
    let kinds = tapeout::plant::KINDS.map(|k| k.to_string());
    assert!(help.contains(&kinds.join(" ")), "{help}");
}

/// On every example and the adder, the stuck wire is caught by at least one
/// FAIL row of the factory test, and the `X` sits on the tile `planted:`
/// names, right after the name of the cell that drives the stuck wire.
#[test]
fn break_stuck_caught_on_examples() {
    let mut formulas: Vec<&str> = tapeout::generate::EXAMPLES.to_vec();
    formulas.push("s = a^b^c; co = a&b | c&(a^b)");
    for src in formulas {
        let r = tapeout(["--no-color", src, "--break", "stuck"]);
        assert_eq!(r.code, 0, "{src}: {}", r.stderr);
        assert!(r.stdout.contains("  FAIL\n"), "{src}");
        assert!(
            r.stdout
                .lines()
                .last()
                .unwrap()
                .starts_with("caught: the planted stuck wire ")
        );
        // XOR cells draw `XR2`; the marker is the one other `X`.
        let die = drawing(&r.stdout);
        let marks = die.matches('X').count() - die.matches("XR2").count();
        assert_eq!(marks, 1, "{src}");
        // `planted:` comes right after the `X` line under the key, then the
        // `tests` line with the input order.
        let lines: Vec<&str> = r.stdout.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.starts_with("planted: "))
            .unwrap();
        assert!(
            lines[at - 1].starts_with("     X the planted fault ("),
            "{src}"
        );
        assert!(lines[at + 1].starts_with("tests ("), "{src}");
        // The `planted:` line names the stuck net's tile; the `X` is on it,
        // right after the name of the cell that drives the net.
        let tile = lines[at].split_once("(x=").unwrap().1;
        let (x, y) = tile.split_once(')').unwrap().0.split_once(" y=").unwrap();
        let (x, y): (usize, usize) = (x.parse().unwrap(), y.parse().unwrap());
        let row: Vec<char> = lines[y + 1].chars().collect();
        assert_eq!(row[3 + x], 'X', "{src}");
        let cell: String = row[x..3 + x].iter().collect();
        assert!(
            ["ND2", "NR2", "XR2", "INV"].contains(&cell.as_str()),
            "{src}: {cell}"
        );
    }
}

/// Flags may come after the formula: `'a&b' --no-color` runs
/// the formula `a&b`, rather than reading `--no-color` as formula text.
#[test]
fn flags_anywhere() {
    let r = tapeout(["a&b", "--no-color"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
}

/// The MVP: the hero passes, and the DRC and LVS verdict lines
/// appear exactly, one after the other. No check mark anywhere: the
/// verdict is in words.
#[test]
fn mvp_example_passes() {
    let r = tapeout(["--no-color", HERO]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let lines: Vec<&str> = r.stdout.lines().collect();
    assert!(
        lines.windows(2).any(|w| w
            == [
                "DRC   pass  wiring rules: 0 violations",
                "LVS   pass  the drawn chip computes your formula (pins + 8/8 rows)",
            ]),
        "{}",
        r.stdout
    );
    assert!(!r.stdout.contains('✓'));
}

/// A verdict line is a promise that the checks ran and passed, so a run
/// that exits 1 (a constant output, a syntax error) prints none: nothing
/// at all on stdout.
#[test]
fn verdict_only_on_exit_0() {
    for f in ["1", "a &"] {
        let r = tapeout([f]);
        assert_eq!(r.code, 1, "{f}");
        assert!(
            !r.stdout.lines().any(|l| l.starts_with("DRC   ")),
            "{f}: {}",
            r.stdout
        );
        assert_eq!(r.stdout, "", "{f}");
    }
}

/// An input that a constant switched off is named in a note, so the user
/// knows why the chip has fewer pins than their formula has names.
#[test]
fn unused_input_note() {
    let r = tapeout(["--no-color", "a & 0 | b & c"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout
            .lines()
            .any(|l| l == "note: input a does not affect the output"),
        "{}",
        r.stdout
    );
}

/// The same note when the input drops out by logic rather than by a
/// constant: `b | ~b` is always 1, so `b` can't change the output. (`a &
/// (b|~b)` alone is just `a` by logic, which the command line refuses; the
/// `c` keeps a gate in it.)
#[test]
fn semantic_dont_care_note() {
    let r = tapeout(["--no-color", "a & c & (b|~b)"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout
            .lines()
            .any(|l| l == "note: input b does not affect the output"),
        "{}",
        r.stdout
    );
}

/// A constant output has nothing to build, exit 1.
#[test]
fn constant_exit_1() {
    let r = tapeout(["1"]);
    assert_eq!(r.code, 1);
    assert!(
        r.stderr
            .starts_with("error: constant output (always 1): nothing to fabricate\n"),
        "{}",
        r.stderr
    );
}

/// `tapeout a&b|~c` unquoted in bash runs `tapeout a` in the background;
/// all tapeout sees is `a`. The hint says so and shows the
/// quoting.
#[test]
fn bare_wire_hints_quoting() {
    let r = tapeout(["a"]);
    assert_eq!(r.code, 1);
    assert!(
        r.stderr.ends_with(
            "hint: if you typed & | ( ) unquoted, the shell ate them: tapeout '(a&b)|~c'\n"
        ),
        "{}",
        r.stderr
    );
}

/// After `--` or a flag, `verify` is a formula with one input named
/// `verify`, never the subcommand, and the hint says where the word goes
/// instead of blaming the shell.
#[test]
fn verify_word_after_double_dash_is_expression() {
    for args in [&["--", "verify"][..], &["--no-color", "verify"]] {
        let r = tapeout(args);
        assert_eq!(r.code, 1);
        assert_eq!(
            r.stderr,
            "error: output is just input verify: nothing to fabricate\n\
             hint: verify runs the self-checks only as the first word: tapeout verify\n",
            "{args:?}"
        );
    }
    // With a count after it, the parser stops at the count instead. Its own
    // hint would be about names; the word is still in the wrong place.
    for args in [
        &["--no-color", "verify", "2000"][..],
        &["--", "verify", "20"],
    ] {
        let r = tapeout(args);
        assert_eq!(r.code, 1);
        assert!(
            r.stderr.starts_with("error: unexpected '2' at column 8\n"),
            "{args:?}: {}",
            r.stderr
        );
        assert!(
            r.stderr.ends_with(
                "hint: verify runs the self-checks only as the first word: tapeout verify\n"
            ),
            "{args:?}: {}",
            r.stderr
        );
    }
    // A formula with an input named `verify` that stops anywhere else keeps
    // the parser's own hint: here the missing operator before `c`.
    let r = tapeout(["verify & b c"]);
    assert!(
        r.stderr.starts_with("error: expected an operator"),
        "{}",
        r.stderr
    );
    assert!(!r.stderr.contains("first word"), "{}", r.stderr);
}

/// `tapeout y = a ^ b` with no quotes arrives as five arguments; they're
/// joined with single spaces into one formula. Running only the first word
/// would fail (`y` is a bare wire), so exit 0 shows all five arrived, and
/// the output pin drawn as `y` (not the default `out`) shows the `y =` part
/// was read as the name, not dropped.
#[test]
fn multiple_args_are_joined() {
    let r = tapeout(["--no-color", "y", "=", "a", "^", "b"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(r.stdout.lines().any(|l| l.ends_with("║ y")), "{}", r.stdout);
    assert!(r.stdout.contains("computes your formula (pins + 4/4 rows)"));
}

/// A panic anywhere prints the bug block and exits 2: no Rust backtrace,
/// and not the 101 a panicking `main` would give. Nothing an input does
/// panics, so a debug build of tapeout (the one `cargo test` runs) panics on
/// purpose when `TAPEOUT_TEST_PANIC` is set, right after storing the
/// formula; a release build has no such switch, so this test is debug-only.
#[cfg(debug_assertions)]
#[test]
fn a_panic_prints_the_bug_block_and_exits_2() {
    // Not through `finish`, which fails any run that crashed: crashing is
    // the point here.
    let out = tapeout_cmd()
        .env("TAPEOUT_TEST_PANIC", "1")
        .arg("a&b")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(out.stdout.is_empty());
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(
        lines[0],
        "internal error: tapeout crashed (a bug in tapeout, not in your formula)"
    );
    // The location is the compiler's own path, so Windows prints
    // `src\main.rs`; I compare with `/` everywhere.
    let at = lines[1].replace('\\', "/");
    assert!(
        at.starts_with("  at src/main.rs:") && at.ends_with(": TAPEOUT_TEST_PANIC is set"),
        "{stderr}"
    );
    assert!(
        lines[2].starts_with("  repro: tapeout 'a&b'   (tapeout "),
        "{stderr}"
    );
    assert!(!stderr.contains("RUST_BACKTRACE"), "{stderr}");
}

/// Every way to turn colour off works on a real terminal, not only in a
/// pipe (which turns colour off by itself): `NO_COLOR=1` (no-color.org),
/// `TERM=dumb` and `--no-color`. The binary runs under `script`, which gives
/// it a pseudo-terminal, and every run must exit 0 and print the chip, so a
/// crash can't pass for "no escape codes". Linux only, where `script` comes
/// with util-linux; a machine without it skips the test and says so, except
/// in CI (which sets `CI`), where a skip would hide the test.
#[cfg(target_os = "linux")]
#[allow(clippy::print_stderr)] // the skip note, shown with --nocapture
#[test]
fn no_color_env() {
    // One run on a pseudo-terminal, with one variable set and maybe a flag;
    // it gives the number of escape codes on stdout.
    let escapes = |(var, value): (&str, &str), flag: &str| {
        let cmd = format!("'{}' '{HERO}' {flag}", env!("CARGO_BIN_EXE_tapeout"));
        let out = std::process::Command::new("script")
            .args(["-qec", &cmd, "/dev/null"])
            .env("NO_COLOR", "")
            .env("TERM", "xterm")
            .env(var, value)
            .output()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{var}={value} {flag}: {text}");
        assert!(text.contains("LVS"), "{var}={value} {flag}: {text}");
        Ok::<_, std::io::Error>(text.matches("\x1b[").count())
    };
    let Ok(on) = escapes(("NO_COLOR", ""), "") else {
        assert!(
            std::env::var_os("CI").is_none(),
            "`script` is missing in CI"
        );
        eprintln!("no_color_env: skipped, `script` is not installed");
        return;
    };
    assert!(on > 0, "a terminal with NO_COLOR empty gets colour");
    for (env, flag) in [
        (("NO_COLOR", "1"), ""),
        (("TERM", "dumb"), ""),
        (("NO_COLOR", ""), "--no-color"),
    ] {
        assert_eq!(escapes(env, flag).unwrap(), 0, "{env:?} {flag}");
    }
}

/// Output going to a pipe or a file has no escape codes, even without
/// `--no-color`, so `tapeout ... > chip.txt` gives a clean file.
#[test]
fn piped_output_has_no_color() {
    let r = tapeout([HERO]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(!r.stdout.contains("\x1b["), "{:?}", r.stdout);
}

/// A bare wire gets one of three hints here, and the right one depends on
/// what was typed: a bare `a` was probably cut short by the shell; `~~a`
/// and `a&1` were typed in full and only simplify to a wire; and `y = a`,
/// `(a)` and `a;` show the shell kept the text, so the output just needs a
/// gate. (The fourth, for the word `verify`, has its own test.)
#[test]
fn wire_hint_matches_input() {
    let shell = "hint: if you typed & | ( ) unquoted, the shell ate them: tapeout '(a&b)|~c'\n";
    let simplifies = "hint: it simplifies to input a; use a formula with a gate, e.g. 'a & b'\n";
    // An `=`, a bracket or a `;` reached me, so the formula was quoted and
    // the shell can't be to blame for it.
    let named =
        "hint: an output needs at least one gate; use a formula with a gate, e.g. 'a & b'\n";
    for (f, hint) in [
        ("a", shell),
        ("~~a", simplifies),
        ("a&1", simplifies),
        ("y = a", named),
        ("out = a", named),
        ("(a)", named),
        ("a;", named),
    ] {
        let r = tapeout([f]);
        assert_eq!(r.code, 1, "{f}");
        assert!(r.stderr.ends_with(hint), "{f}: {}", r.stderr);
    }
}

/// Every word the argument fuzzer draws from. It's built to hit the
/// parser's corners, not to be random noise: `--no-color` alone and with a
/// value; `--break` alone, with `=`, with an empty value, with every kind
/// and with one that doesn't exist; `--seed` with seeds in and out of
/// range; counts in and out of range; `--` and lone dashes; the empty
/// string; and a few characters that have broken CLIs before (a
/// right-to-left override, an emoji, a typographic quote). `-h`, `--help`,
/// `-V` and `--version` are not in the list.
const ARG_WORDS: [&str; 33] = [
    "--no-color",
    "--no-color=1",
    "--break",
    "--break=",
    "--break=short",
    "--break=open",
    "--break=swap",
    "--break=stuck",
    "short",
    "open",
    "swap",
    "stuck",
    "frob",
    "--seed",
    "0x5EED",
    "18446744073709551616",
    "zz",
    "2",
    "0",
    "100001",
    "--",
    "-",
    "-a",
    "--frobnicate",
    "",
    " ",
    "(a&b)|~c",
    "s = a^b; co = a&b",
    "a &&",
    "y =",
    "\u{202e}a&b",
    "a & 😀",
    "\u{2018}a\u{2019}",
];

/// 56 random argument lists through the real binary, each of 0 to 5 words
/// drawn from [`ARG_WORDS`] or a generated formula (sometimes with one
/// character knocked out). Every run must end the way the exit-code table
/// says a user can make it end: 0 (a chip, a caught `--break` or a
/// `verify` pass) or 1 (bad input, with a message). A crash, a signal or a
/// panic fails inside [`finish`]; an exit 2 fails here, because exit 2
/// means tapeout rejected its own layout or missed a planted fault, which
/// no argument list should be able to cause.
///
/// `verify` as the first word gets a count of 2 right after it, so the run
/// checks 2 designs instead of the default 10,000, which in a debug build
/// would take longer than the rest of the suite.
#[test]
fn fuzz_cli_args() {
    use tapeout::generate::{DEFAULT_SEED, gen_design};
    use tapeout::rng::Rng;
    let mut rng = Rng::new(DEFAULT_SEED ^ 0xC11);
    let mut pick = |n: usize| usize::try_from(rng.below(n as u64)).unwrap();
    let mut codes = [0; 2];
    for case in 0..56 {
        let mut args: Vec<String> = Vec::new();
        for _ in 0..pick(6) {
            args.push(if pick(4) == 0 {
                let size = u32::try_from(1 + pick(8)).unwrap();
                let mut f = gen_design(&mut Rng::new(DEFAULT_SEED ^ case), size);
                // Every other generated formula loses one character, which
                // turns most of them into a parse error at a real column.
                if pick(2) == 0 && !f.is_empty() {
                    f.remove(pick(f.len()).min(f.len() - 1));
                }
                f
            } else {
                ARG_WORDS[pick(ARG_WORDS.len())].to_owned()
            });
        }
        if pick(8) == 0 {
            args.insert(0, "verify".to_owned());
        }
        if args.first().is_some_and(|a| a == "verify") {
            args.insert(1, "2".to_owned());
        }
        let r = tapeout(&args);
        assert!(
            r.code == 0 || r.code == 1,
            "case {case}: tapeout {args:?} exited {}\nstderr:\n{}",
            r.code,
            r.stderr
        );
        codes[usize::from(r.code == 1)] += 1;
        if r.code == 1 {
            assert!(
                r.stderr.starts_with("error: ") || r.stderr.starts_with("usage: "),
                "case {case}: {args:?}\n{}",
                r.stderr
            );
        }
    }
    // Both outcomes must show up, or the fuzzer only exercises one path:
    // all exit 1 would mean it never got a chip built at all. With this seed
    // it's 5 full runs and 51 clean errors; the floors leave room below.
    assert!(
        codes[0] >= 3 && codes[1] >= 20,
        "exit 0 / exit 1 counts: {codes:?}"
    );
}
