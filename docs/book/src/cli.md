# The command line: errors, exit codes and hostile input

The pipeline is a library. A judge never sees it. What a judge sees is a process: some arguments go in, some bytes come out on two streams, and the shell gets an exit code. In the Precision lane that process is also where nearly every attempt to break the program lands first: no arguments, an unknown flag, a formula that starts with `-`, an escape sequence, a 30,000-byte argument, bytes that aren't text, a closed pipe, a full disk.

This chapter builds that layer. It's small, and almost all of it is about the cases where something is wrong.

The code is in `src/main.rs` and `src/error.rs`, with the end-to-end tests in `tests/cli.rs`, as of commit `9c5f9d5`. Every output block below was pasted from a build of that commit.

## A thin binary

I keep `main.rs` thin on purpose. The library does all the chip work: `tapeout::run` takes a formula through every stage and hands back a report or an `Error`, and `render` turns the report into text. The binary does the four jobs only a process can do: read the command line, decide on colour, write to stdout and stderr, and pick the exit code.

That split is what makes the CLI testable. Nearly every behaviour is a plain function, `parse_args` from argument list to command, `report` from error to text and exit code, `color_enabled` from six facts to a `bool`, and each has unit tests that call it directly. `tests/cli.rs` then only has to check the plumbing from the outside, by spawning the real binary.

I hold the file to three promises, and each has tests:

1. **Every mistake gets its exact text, a hint and exit code 1.**
2. **No Rust panic message ever reaches the user.**
3. **Output problems are handled, not ignored.**

The rest of the chapter is those three, one at a time.

## Reading the arguments

Here is the argument reader:

```rust,noplayground
{{#include ../../../src/main.rs:parse_args}}
```

The rules, in the order they apply:

- **Before a `--`, `-h` and `--help` win over everything**, then `-V` and `--version`; after `--` they're formula text, like every other word. Someone who typed `--help` wants the help, even if the rest of the line has a typo in it. These are checked on the raw `OsString`s, before any UTF-8 check, so even a line with bytes that aren't text still gets its help. `version_wins` checks that `tapeout -V 'a&b'` prints the version and never runs the formula.
- **Every argument must be valid UTF-8.** I read arguments with `std::env::args_os`, because `std::env::args` panics on the first one that isn't, and a panic is the outcome this file never allows. The error names the argument's position, not its content, since the content is exactly what can't be printed.
- **`verify` is a command only as the very first word.** `tapeout -- verify` and `tapeout a verify` stay formulas, so no formula is ever shadowed by a command name. A lone `help` or `version` means `--help` or `--version`: as formulas they'd be one input wired to the output, which is an error anyway, so nothing that worked is shadowed either. And `--seed` outside `verify` is still an unknown option, but its hint says where it goes.
- **Until `--`, anything starting with `-` is a flag.** `--no-color` may repeat, since an alias plus a typed flag is common. `--break` may not: two would mean one of them is silently ignored, so the second is refused. Commit `32cddb3` gave `verify --seed` the same rule, after a review agent found that `--seed 1 --seed 2` quietly ran seed 2.
- **Everything else is formula text**, joined with single spaces. So `tapeout y = a ^ b` works without quotes (`multiple_args_are_joined`), and flags may come before or after the formula (`flags_anywhere`). An empty argument counts as a word: the user did give a formula, an empty one, and the parser explains what's wrong with it.

Here are some of those rules from the outside:

```text
$ tapeout $'\xff'
error: argument 1 is not valid UTF-8
hint: formulas are ASCII: a-z 0-9 _ ~ ! & ^ | ( ) = ;

$ tapeout '(a&b)|~c' --break short --break open
error: --break given twice
hint: plant one fault per run, e.g. tapeout '(a&b)|~c' --break short

$ tapeout --no-color=1 'a&b'
error: --no-color takes no value
hint: use --no-color
```

No arguments at all is the one usage error with no hint, because the usage it prints already says what to type:

```text
$ tapeout
usage: tapeout '<formula>'      e.g. tapeout '(a&b)|~c'
       tapeout verify  ·  tapeout --help
```

tapeout never reads stdin. `piped_stdin_is_ignored` spawns the binary with no arguments and a formula waiting on a pipe, and keeps its own end of the pipe open while it waits: a binary that read stdin would block forever and fail on CI's time limit, and one that took the piped text as its formula would exit 0. It gets the usage and exit 1, at once.

## Two typos that need different advice

An argument that starts with `-` but isn't one of my flags lands in `unknown_option`, and there are two kinds of typo behind it, plus one misplaced option.

```text
$ tapeout --frobnicate
error: unknown option '--frobnicate'
usage: tapeout '<formula>'      e.g. tapeout '(a&b)|~c'
       tapeout verify  ·  tapeout --help
hint: tapeout --help lists every option

$ tapeout -a
error: unknown option '-a'
usage: tapeout '<formula>'      e.g. tapeout '(a&b)|~c'
       tapeout verify  ·  tapeout --help
hint: for NOT write ~a, e.g. tapeout '~a & b'
```

`--frobnicate` looks like an option, so the hint points at `--help`. `--seed` is one, but `verify`'s, so outside `verify` its hint says `--seed goes with verify: tapeout verify 100 --seed 7`. `-a` is far more likely a formula: people write `-a` for "not a" in maths. But not every short word is: `-v`, `-help` and `-version` are what other tools take for verbose, help and version, so they get the `--help` hint, never the NOT one (`dash_a_hints_not` checks all three). An earlier version suggested `--` for that case, which only led to a second error from the parser; the hostile tester flagged it (finding F2 in commit `1752c8c`), and now the hint says how to write NOT. If a formula really does start with `-`, `--` passes it on, and the parser gives the `-` its own hint:

```text
$ tapeout -- -a
error: unexpected '-' at column 1
-a
^
hint: '-' is not an operator here: for NOT write ~a
```

There's one more place a flag can go wrong: inside the formula. A flag typed after `--`, or inside the quotes, is formula text by the rules above, so the parser stops at its `-`. The NOT hint would be wrong there, because the word is one of my flags. `flag_in_formula` keeps the parser's error and caret and swaps in a hint that says where the flag goes:

```text
$ tapeout 'a&b --break short'
error: unexpected '-' at column 5
a&b --break short
    ^
hint: '--break' is a flag: put it outside the formula's quotes

$ tapeout -- 'a&b' --no-color
error: unexpected '-' at column 5
a&b --no-color
    ^
hint: '--no-color' is a flag: put it before -- and outside the quotes
```

The second hint mentions `--` only because the command line had one. Telling someone who never typed `--` to put the flag before it would send them looking for it.

## One error type, one layout

Every way tapeout can say no is one variant of one enum, `Error`, in `src/error.rs`. I chose one enum for the whole crate over one error type per module because the CLI has exactly one thing to do with an error: print it and pick an exit code. With one enum that's one `match`, and the compiler makes me decide the exit code of every new variant the moment I add it, because `Error::exit_code` matches every variant by name with no `_` arm. A `Box<dyn Error>`, or per-stage types wrapped at the top, would let a new failure slip through with a default exit code nobody chose.

`Display` gives the text after `error: ` and `Error::hint` the text after `hint: `. The prefixes belong to the CLI, which is the Rust convention for error messages, and it keeps the messages plain data that tests compare directly. `report` puts them together:

```rust,noplayground
{{#include ../../../src/main.rs:report}}
```

For an error that points at a column, the formula is echoed on the next line with a caret under that column:

```text
$ tapeout 'a &&'
error: unexpected '&' at column 4
a &&
   ^
hint: '&&' is not an operator here: use a single & for AND
```

The whole text is built first and written with one call. stderr isn't buffered, so line-by-line writes would be one system call each, and a write that failed halfway would leave half a message.

## An echo that can't attack the terminal

The echo prints what the user typed, and a hostile input can hold anything. Echoed raw, some characters do real damage:

- ESC starts a sequence the terminal acts on. `ESC [2J` clears the screen; others recolour the rest of the output or retitle the window.
- CR jumps back to the start of the line, so the text after it overwrites the error message.
- A tab can be up to 8 columns wide, so a caret counted in characters lands in the wrong place.
- A right-to-left override (U+202E), or any Hebrew or Arabic letter, reverses the rest of the line on screen, and a zero-width space or a combining accent shifts every glyph after it, so the caret points one glyph off.
- An emoji or a CJK character is one character but two cells wide, so the caret after it lands a cell short.

So every echo of user text goes through one function:

```rust,noplayground
{{#include ../../../src/main.rs:printable}}
```

Every character outside printable ASCII, a space through `~`, becomes exactly one `?`. One for one matters: the echo stays exactly as many characters long as the input, and every character in it is one cell wide, so the caret, placed from the parser's character column, lines up. Nothing is lost by it: outside that range only a tab, CR or LF is ever valid in a formula, and the error message above the echo names the offending character itself. The message line has its own rule, `shown_as_itself` in `src/error.rs`, for whether it can print the character in quotes beside its code point or must give the code point alone:

```text
$ tapeout $'a & \x1b[2J'
error: unexpected U+001B at column 5
a & ?[2J
    ^
hint: formulas use a-z 0-9 _ ~ ! & ^ | ( ) = ; and spaces

$ tapeout $'a ‮& b'
error: unexpected U+202E at column 3
a ?& b
  ^
hint: formulas use a-z 0-9 _ ~ ! & ^ | ( ) = ; and spaces

$ tapeout $'a\t& é'
error: unexpected 'é' (U+00E9) at column 5
a?& ?
    ^
hint: names use the plain letters a-z: retype this one
```

In the last one, the message prints `é` in quotes, because Latin letters are safe to print, with its code point after it: a Cyrillic `а` prints exactly like a Latin `a`, and only the code point (U+0430) shows the difference. It's an error only because names use the plain letters a-z. In the echo, the tab and the `é` each became one `?`, and the caret sits under the `é`'s at column 5.

That took three reviews to get right. At first the message named invisible characters by code point while the echo printed them raw, so a right-to-left override in the formula still reversed the echo line. That was the hostile tester's first finding (F1 in commit `1752c8c`), and the fix made one function, `is_invisible`, the rule for both: a hand-picked list of the characters that mislead, since std has no Unicode tables. The H48 hostile tester ran all 2,020 combining marks through the binary, and 1,514 of them, outside the blocks on the list, still echoed raw and pulled the caret off; the echo then stopped using the list and kept printable ASCII only. The H50 hostile tester and code reviewer found the same holes one line up, in the message, where an Arabic mark printed raw stuck to the quote before it. A list of what misleads can always miss a block, so I turned it around: `shown_as_itself` lists the blocks that are safe to print, Latin, Greek and Cyrillic letters, punctuation, arrows and maths symbols, box drawing, fullwidth ASCII and emoji, and every other character gets only its code point. It can't miss a dangerous character, only show a safe one as a number.

```rust,noplayground
{{#include ../../../src/error.rs:shown_as_itself}}
```

`shown_as_itself_pins_every_edge` checks both edges of every range, from inside and outside (the re-check after H50 found 13 of the 20 edges could move by one with every test still passing, before it was written), `quote_char_follows_its_rule` checks the marks and letters the old list let through, `printable_keeps_only_printable_ascii` does the same for the echo, and `invisible_chars_escaped_in_error_echo` sends fourteen characters through the real binary, from U+202E and a zero-width space to a variation selector and one from each combining-mark block. `control_chars_escaped_in_error_echo` checks that no ESC byte reaches stderr at all.

## Hints that blame the right thing

A hint is only useful if it's about the actual mistake, and the same error can come from different mistakes. The clearest case is a formula that reduces to one input. Typed unquoted in bash, `tapeout a&b` runs `tapeout a` in the background and then tries to run a command called `b`. All tapeout ever sees is `a`:

```text
$ tapeout a
error: output is just input a: nothing to fabricate
hint: if you typed & | ( ) unquoted, the shell ate them: tapeout '(a&b)|~c'
```

A bare name is almost always that accident, so the hint talks about the shell. Two other kinds of input end in the same error, and the shell advice would only confuse the people who typed them. `Error::JustWire` carries a flag for each:

- **`simplified`**: `~~a` and `a&1` were typed in full and only fold down to `a`. Their hint says what the formula became: `it simplifies to input a; use a formula with a gate, e.g. 'a & b'`.
- **`quoted`**: in `y = a` the `=` reached me, and in `(a)` or `a;` the bracket or the `;` did, so the shell kept the text. The parser records whether the whole formula was one name and nothing else (`Design::bare_name`), and `quoted` is the opposite of that. These get `an output needs at least one gate; use a formula with a gate, e.g. 'a & b'`. A bare-wire output among several lands here too, because the `;` between the outputs proves the formula was quoted.

Only the bare name keeps the shell hint, and `wire_hint_matches_input` checks all three. The message names the output only if the user did (`output y is just input a`); `(a)` says `output is just input a`, as `a` does. And `verify` in the wrong place gets a hint of its own:

```text
$ tapeout -- verify
error: output is just input verify: nothing to fabricate
hint: verify runs the self-checks only as the first word: tapeout verify
```

The same hint catches the order mistake. In `tapeout --no-color verify 2000` the flag came first, so `verify` isn't the first word, and the formula `verify 2000` stops at the `2`. A parse error at column 8 of a formula that starts with `verify ` can only be that, so the hint says so (`verify_word_after_double_dash_is_expression`, which also checks that `verify & b c`, a formula that starts with the word but stops somewhere else, keeps the parser's own hint):

```text
$ tapeout --no-color verify 2000
error: unexpected '2' at column 8
verify 2000
       ^
hint: verify runs the self-checks only as the first word: tapeout verify
```

The test `every_user_error_has_hint` runs every exit-1 error through the real code path, the library for formula errors, `parse_args` for command-line ones and `plant` for a `--break` with no site, and checks each one's exact hint as its last line. A write failure gets one too, `check the disk, or the file or pipe the output goes to`, because the fix is where the output goes, not the formula. The one exception is the bare usage, which the test checks has no `hint:` line: the usage it prints already says what to type.

## Exit codes, and whose fault it is

Three codes, and the help prints all three:

- **0**: every check passed, or a `--break` fault was caught.
- **1**: bad input. The user can fix it, so it always has a hint.
- **2**: tapeout rejected its own work. The layout I drew failed my own DRC or LVS, a `verify` design failed a check, or a `--break` fault slipped past every check.

The line between 1 and 2 is a line between blame. An exit-2 error is never the user's fault, and the message says so, with no hint, because a hint would suggest the formula needs changing. `report` gives it a different block, the one sketched in its doc comment: the first line says what the check found, the second says it's my bug ("this is a bug in tapeout, not in your formula; no layout was accepted" for a refused layout; a failed `verify` and an uncaught `--break` fault get a second line of their own), then a `repro:` line with the command and the exact build, then where to report it. I can't paste one from a real run: the router doesn't draw layouts its own checks reject, and the sweep, `verify` and the property tests all depend on that. So I build them by hand. `report_exit_2_has_repro_line` checks the DRC and LVS blocks line for line, and `unreachable_failures_still_report` checks that a failed `verify`, an uncaught `--break` fault and a lost `--break` site each exit 2 with a repro that reruns exactly that command, and that the first two print their own second line. `report_exit_codes` checks the exit code of a sample of variants, and the rest are checked where they're built; `exit_code` has no `_` arm, so a new variant can't get a code I didn't choose.

The repro line is the one a user pastes into a bug report and into their own shell, so it has to reproduce the bug and do nothing else. `formula_repro` builds `tapeout '<formula>'` only when every byte of the formula is a lowercase letter, a digit or one of `_ ~!&^|()=;` and tab. Inside single quotes, sh-style shells and PowerShell take each of those literally, and none of them is a `'` that would end the quoting early. A formula with a quote, a `$`, a newline or a control character gets no repro line at all, rather than a command that does something other than reproduce the bug. `internal_error_lines_format` tries `a' ; rm -rf ~ '` and `$(x)` among others, and checks that the line is dropped.

The 1-or-2 decision was wrong once. When `--break` found a site to plant a fault and then couldn't find it again in the layout, it used to report the exit-1 "no site" error, which blamed the formula and claimed there was no site when one had just been found. Commit `4103066` gave that case its own exit-2 variant, `BreakSiteLost`.

## Panics: the hook and the net

A panic would be a bug in my code. The first job is to make sure there are none, and the fuzzers in Part III throw millions of inputs at `run` to look for one. The second job is to decide what happens if one gets through anyway:

```rust,noplayground
{{#include ../../../src/main.rs:main}}
```

There are two pieces of netting here, and they do different jobs.

- **The panic hook decides what a panic prints.** Rust's default hook writes `thread 'main' panicked at src/route.rs:123:9:` and a note about `RUST_BACKTRACE`, which looks like a crash because it is one. Mine prints a short block instead: "internal error: tapeout crashed (a bug in tapeout, not in your formula)", where in my code it happened, a repro line and where to report it. The hook runs at the moment of the panic, before anything unwinds, which is the only time the panic's location is still known. The formula it names comes from a `OnceLock` set just before the pipeline starts, because a hook is a plain function with no access to `main`'s variables.
- **`catch_unwind` decides how the process ends.** Without it, a panic in `main` exits with code 101, which nobody's script expects. With it, the unwinding stops here and the process exits 2, the code reserved for "tapeout rejected its own work".

Neither can catch everything. A stack overflow or an out-of-memory abort ends the process without unwinding. The one of those an input could cause, a stack overflow from deep nesting, the parser prevents by refusing nesting past 32 before it recurses (the parsing chapter shows how). The test helper in `tests/support/mod.rs` backs all this up from the outside: every run that goes through its `finish` fails the test if the process died from a signal, if stderr contains `panicked` (Rust's own message, which my hook should make impossible), or if it contains `internal error` (my hook's message, which means a panic happened and was caught). One test skips `finish` on purpose. `a_panic_prints_the_bug_block_and_exits_2` sets `TAPEOUT_TEST_PANIC`, which makes a debug build panic right after it stores the formula, and checks that the bug block comes out, with no `RUST_BACKTRACE` note, and that the process exits 2.

## Writing the output

`println!` panics when its write fails, and two write failures are ordinary for a command-line tool. So nothing in tapeout is written with `println!`; Clippy's `print_stdout` and `print_stderr` lints are set to deny it in `Cargo.toml`. Everything on stdout goes through one function (stderr goes through `report`, and the only writes that skip both are `verify`'s progress line and the panic hook):

```rust,noplayground
{{#include ../../../src/main.rs:emit}}
```

- **A closed pipe is success.** `tapeout '(a&b)|~c' | head -1` closes the pipe once `head` has its line. Rust ignores SIGPIPE, so the write returns a `BrokenPipe` error instead of killing the process. The reader has everything it wanted, so tapeout exits 0, silently (`broken_pipe_no_panic`).
- **A full disk is a failure.** The user asked for output and didn't get it, so it's exit 1 with the operating system's own reason and, like every exit-1 error but the bare usage, a hint:

```text
$ tapeout -V > /dev/full
error: could not write output: No space left on device (os error 28)
hint: check the disk, or the file or pipe the output goes to
```

- **The flush is explicit.** Rust buffers stdout, and the flush it does at exit ignores errors, so without mine a failure on the last line would vanish and tapeout would exit 0 with output missing.

If stderr is the stream that's full, there's nowhere left to report anything, so `report` ignores that write failure on purpose, and the exit code still says what happened: `stderr_full_still_exits_1` sends an empty formula with stderr on `/dev/full` and gets 1.

One case I can't handle, and the README says so. A *closed* stdout (`tapeout -V >&-`) behaves exactly like `> /dev/null`: before `main` runs, Rust's runtime on Unix reopens any closed standard descriptor on `/dev/null`, so there's no write error left to report. `closed_stdout_behaves_like_dev_null` pins that behaviour, so it can't change without my noticing.

## Colour

Whether to colour is a pure function of six facts that `cli` gathers from the process:

```rust,noplayground
{{#include ../../../src/main.rs:color_enabled}}
```

Colour is on only when stdout is a terminal, `NO_COLOR` is unset or empty (the no-color.org convention), `--no-color` wasn't given, `TERM` isn't `dumb`, and, on Windows, `WT_SESSION` or `TERM` is set. The classic Windows console shows escape codes as junk unless a program switches it into a special mode, and tapeout doesn't; Windows Terminal sets `WT_SESSION`, and Git Bash and other Unix-style terminals set `TERM`.

Making it a function of its inputs, instead of reading the environment inside it, is what lets it be tested at all: a test can't fake a terminal with std alone. `color_enabled_truth_table` runs all 96 combinations (five switches and three `TERM` values) and compares them with the 7 that turn colour on, listed by hand rather than by restating the rule. From the outside, `piped_output_has_no_color` checks that no escape code reaches a pipe, and `no_color_env` runs the binary on a pseudo-terminal under `script` (Linux only) and checks that it gets colour with `NO_COLOR` empty and none with `NO_COLOR=1`, `TERM=dumb` or `--no-color`. Every one of those runs must exit 0 and print the chip, so a crash can't pass for "no escape codes". On a machine without `script` the test skips itself, except in CI, where a skip would hide it and fails instead.

## Help and version

The help text is one string literal, `HELP`, because every character of it is fixed, down to the column where the example descriptions start, and a literal is the only form where what I read in the source is exactly what the user gets. `tests/cli.rs` holds a second, independent copy and compares the two, so a typo in either fails a test.

The version line is `tapeout 0.1.0 (dev, linux-x86_64)` on my laptop. A CI or release build bakes in the first 7 characters of the commit from `GITHUB_SHA`; a local build has no such variable and prints `dev` instead of guessing, so a hand-built binary can never pass itself off as a release.

## Fuzzing the argument list

The unit tests check the arguments I thought of. `fuzz_cli_args` checks some I didn't. It builds 56 random argument lists of 0 to 5 words, drawn from 33 words chosen to hit the parser's corners (each flag alone, with `=`, with an empty value and a wrong one, every `--break` kind and a made-up one, counts and seeds in and out of range, `--`, lone dashes, the empty string, a right-to-left override, an emoji, a typographic quote) and from generated formulas, about half of them, picked at random, with one character knocked out. One list in eight starts with `verify`, which gets a count of 2 so a debug build doesn't spend seconds on it.

Every run must end the way the exit-code table says a user can make it end: 0, or 1 with a stderr that starts with `error: ` or `usage: `. Exit 2 fails the test, because no argument list should be able to make tapeout reject its own work. The test also checks that both outcomes show up (at least 3 exit-0 runs and 20 exit-1 runs), so a fuzzer that never got a chip built would fail instead of passing on half its job.

## How it's tested

At commit `9c5f9d5` there are 15 unit tests in `src/main.rs`, 9 in `src/error.rs`, and 49 tests in `tests/cli.rs` that run the real binary, plus the three that need a blind build (the verify chapter's switches), which CI runs one feature at a time. All of them pass at that commit, on my Linux machine and in CI on Linux, macOS and Windows. The README's "Try to break it" table names a test for every row, and `readme_claims_name_real_tests` fails if any of those names stops being a real test.

## What's next

That's Part II: a formula goes in, a checked chip and its factory test come out, and anything else gets a message that says what to fix. Part III turns the checks on themselves. If DRC and LVS say pass, how do I know they would ever say fail?
