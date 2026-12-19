//! Running the real `tapeout` binary from a test, the way a judge runs it.
//!
//! The unit tests in `src/main.rs` call the argument parser and the error
//! printer directly, which is fast and pins every text. What they can't see
//! is the plumbing around them: what the process actually writes to its
//! stdout and stderr, which exit code the operating system reports, and what
//! happens when a stream is closed or full. For those I spawn the binary
//! cargo built for this test run and look at it from the outside.
//!
//! Every spawn but two goes through [`finish`]: the panic test, which wants
//! the crash, and `no_color_env`, which runs tapeout under `script`, read
//! the output themselves. [`finish`] fails the test in three cases that a
//! plain `assert_eq!(code, 1)` would wave through:
//!
//! - **The process was killed by a signal.** On Unix a crash such as a stack
//!   overflow ends the process with SIGSEGV or SIGABRT, and then there is no
//!   exit code at all (`ExitStatus::code` is `None`). I fail with a message
//!   that says so, instead of a confusing `None != Some(1)`.
//! - **stderr contains `panicked`.** Rust's default panic message reads
//!   `thread 'main' (…) panicked at …`. tapeout replaces the panic hook, so
//!   this text should be impossible; if it ever shows up, my hook was
//!   bypassed.
//! - **stderr contains `internal error`.** That is the first line my own
//!   hook prints. It means the binary did panic and caught it, which is the
//!   safety net working, but still a bug in tapeout, never an expected
//!   result.
//!
//! Spawning costs a few milliseconds, so each test spawns only what it
//! needs.

// Helper-only files under `tests/` aren't test functions, so clippy's
// "allow unwrap in tests" setting doesn't reach them; a failed unwrap here
// is a failed test, which is exactly what I want.
#![allow(clippy::unwrap_used, clippy::expect_used)]
// Several test files include this module and each uses a different part of
// it, so in any one of them some item is unused.
#![allow(dead_code)]

use std::ffi::OsStr;
use std::process::{Command, Output};

/// What one run of the binary produced, decoded for easy asserting.
///
/// The streams are decoded lossily: tapeout writes UTF-8, so nothing is
/// lost in practice, and a test that wants to see a stray byte (an escape
/// character, say) still finds it, because only invalid UTF-8 is replaced.
pub struct Run {
    /// The process exit code: 0, 1 or 2 for tapeout.
    pub code: i32,
    /// Everything written to stdout.
    pub stdout: String,
    /// Everything written to stderr.
    pub stderr: String,
}

/// A [`Command`] for the binary cargo built for this test run.
///
/// `CARGO_BIN_EXE_tapeout` is set by cargo for integration tests, so the
/// tests always run the binary from this checkout, never one on `PATH`.
/// Tests that need to wire stdin, stdout or stderr themselves start here.
pub fn tapeout_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tapeout"))
}

/// Runs tapeout with `args` and returns what it printed and its exit code.
///
/// stdin is not connected (that's [`Command::output`]'s default), so a
/// binary that tried to read it would see end of input at once.
///
/// # Panics
///
/// If the binary can't be started, or [`finish`] rejects the run.
pub fn tapeout<I, S>(args: I) -> Run
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    finish(
        tapeout_cmd()
            .args(args)
            .output()
            .expect("could not start tapeout"),
    )
}

/// Checks a finished run for the three failures every CLI test must catch
/// (see the module docs) and decodes it into a [`Run`].
///
/// # Panics
///
/// If the process died from a signal, or its stderr shows a panic.
pub fn finish(out: Output) -> Run {
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let Some(code) = out.status.code() else {
        panic!(
            "tapeout was killed by a signal ({}) instead of exiting; stderr:\n{stderr}",
            out.status
        );
    };
    assert!(
        !stderr.contains("panicked") && !stderr.contains("internal error"),
        "tapeout crashed (exit {code}); stderr:\n{stderr}"
    );
    Run {
        code,
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr,
    }
}
