# The rules I set myself

Before kickoff I wrote down two kinds of rules. One kind limits what tapeout accepts. The other governs how I write the code. This chapter covers both, with the reason behind each, and ends with the idea that shapes the whole test suite: every answer tapeout gives gets checked against a second source that was built a different way.

Some of these rules were enforced by the project's configuration from the start, and the day-zero chapter shows those files. The rest belonged to code I hadn't written yet, so this chapter, like the rest of Part I, speaks as of kickoff: where it says "planned", a later chapter shows the code.

## What tapeout accepts

These are the limits a user meets. tapeout checks the length before anything else, depth and names while it parses, then the outputs and inputs, and the gate count after synthesis.

| # | Limit | Value |
|---|---|---|
| 1 | Formula length | at most 256 bytes |
| 2 | Nesting depth | at most 32; every `(` and every `~` or `!` counts one level |
| 3 | Names | a lowercase letter, then lowercase letters, digits or `_`; at most 8 characters (`a1` and `b0` are fine); `n` followed only by digits is later reserved for the chip's internal wires |
| 4 | Outputs | one for now; a two-output design such as a full adder is planned, with every output named. (Built since: outputs are separated by `;`, each one named, and only the gate limit caps how many.) |
| 5 | Distinct inputs | at most 4 |
| 6 | Gates after synthesis | at most 15 |

### Why 4 inputs

Everything tapeout says about a design is proved by exhaustion. Not "I sampled some inputs and they looked fine", but "I tried every input". With n inputs there are 2^n input patterns, so 4 inputs means 16. LVS compares the layout with the formula on every pattern. Fault simulation runs every stuck wire against every one of them. (A stuck wire, or stuck-at fault, is a wire that's permanently 0 or permanently 1; the crash course explains them properly.)

The hardest exhaustive job is the factory test: find the fewest input patterns that catch every stuck wire that can be caught, and prove that no smaller set does it. My plan for that is direct. For every subset of the input patterns, work out which faults it catches, then take the smallest subset that catches them all. With 16 patterns there are 2^16 = 65,536 subsets. Storing one 64-bit word per subset takes 512 KiB, which is small and quick to fill (128-bit words since the gate limit went to 15, so 1 MiB). With a fifth input there would be 32 patterns and 2^32 = 4,294,967,296 subsets, and the same table would need 32 GiB. This exact search stops being quick as soon as a fifth input arrives, so the limit is 4.

### Why 8 gates, and then 15

This is the limit I planned, and it held until the review panel after submission named it as the entry's main weakness: one reviewer's first formula needed 11 gates. Nothing that makes a pass a proof needed 8, so the limit is now 15, for the reason at the end of this section. The plan said:

Eight gates buys a similar guarantee for the fault list. Each gate has at most two inputs. With 4 input wires and 8 gate outputs, a design has at most 12 nets (a net is one connected wire), and each net can be stuck at 0 or at 1, so there are at most 24 faults on whole nets. Where a net feeds more than one place, each branch can be stuck on its own as well, and 8 gates have at most 16 input pins, which adds at most 32 branch faults. That's 56 faults at most, so the set of faults one input pattern catches fits in a single 64-bit word. It's also why the subset table above needs only one word per entry.

At 15 gates the same count gives at most 19 nets and 30 input pins, so 98 faults, which fit one 128-bit word. 15 is the most that keeps the factory test's verdict line within 80 columns: `ATPG  pass  factory test: 16 tests catch all 98 catchable stuck wires; no 15 can` is exactly 80, and 16 gates could make 104 faults, one column more. Each output still needs a gate of its own, so a design can have 15 outputs, and the simulators' output words went from 8 bits to 16 (`fifteen_outputs_each_keep_their_bit`).

### Why the length and depth limits

These two protect the program from hostile input rather than from big designs.

Length is checked before anything else, so a 30,000-byte argument is turned away without being parsed. 256 bytes is plenty for 4 inputs and 15 gates, and still fits 15 one-gate outputs with 8-character names written without spaces. The limit counts bytes, not characters: `é` takes two bytes in UTF-8, so 129 of them already come to 258 bytes, over the limit.

Depth is about the stack. The parser I'm planning is recursive descent, which means each `(`, `~` or `!` is one function call deeper than the last. The parser counts its depth and stops at 32 before it recurses any further, so the recursion never goes deeper than 32 levels, whatever the input. One planned test feeds it 255 `~` in a row, the deepest nesting a 256-byte formula can hold, and that test has to pass on Windows, which gives the main thread a smaller stack (1 MB by default) than Linux and macOS usually do.

## Rules for the code

### No dependencies

The previous chapter gave the reasons. The rule itself is simple: `Cargo.toml` has no `[dependencies]`, `[dev-dependencies]` or `[build-dependencies]` table, and a planned test fails if one appears. (It exists now: `no_dependencies_in_manifest`.)

### Lints, and why each one exists

These are in `Cargo.toml`, `clippy.toml` and `src/lib.rs` from the very start of the build.

| Lint | Level | Why |
|---|---|---|
| `unsafe_code` | forbid | tapeout has no need for unsafe code. `forbid` is stronger than `deny`: nothing further down can switch it back off with an `#[allow]`. |
| `clippy::unwrap_used`, `clippy::expect_used` | deny | `unwrap()` and `expect()` panic on `None` or `Err`. Outside tests, every failure has to become an error value with a message. |
| `clippy::print_stdout`, `clippy::print_stderr` | deny | `println!` and `eprintln!` panic when the write fails, for example when stdout is a pipe whose reader has gone away, or a full disk. All output goes through `writeln!` instead, which hands the failure back as an error I can handle. |
| `clippy::too_many_lines` | warn, above 60 lines | every function fits on one screen and reads top to bottom. Clippy's default threshold is 100; `clippy.toml` lowers it to 60. |
| `missing_docs`, `clippy::missing_docs_in_private_items` | deny, in `Cargo.toml` (since `3910804`; on day zero it was `#![warn(missing_docs)]` in `src/lib.rs`) | every item, public or private, has a doc comment. |

None of these clippy lints is on by default; `Cargo.toml` turns each one on. CI runs clippy with `-D warnings`, which turns every warning into an error there, so `too_many_lines`, the one set to "warn", still fails the build.

Tests are the exception for `unwrap` and `expect`: `clippy.toml` allows them in tests, because a panic inside a test is a failing test, which is exactly what should happen.

### Panics are bugs

No input a judge can type should reach a panic. The lints above remove the commonest ways in. Beyond them, where a judge's input decides a size, the arithmetic is checked rather than allowed to overflow.

There's one more layer, planned for the command-line chapter. The binary will install a panic hook and run the real work inside `std::panic::catch_unwind`, so any panic that gets past everything else becomes exit code 2 and a short message: this is a bug in tapeout, not in your formula, and, where it can, the command that reproduces it. That only works if panics unwind, which is Rust's default. I leave the `panic` setting alone in `Cargo.toml`, because `panic = "abort"` would end the process before `catch_unwind` could do anything.

The exit codes follow the same idea:

| Code | Meaning |
|---|---|
| 0 | every check passed (or a fault I planted on purpose was caught, or help or the version was printed) |
| 1 | bad input: the error says what's wrong and how to fix it |
| 2 | tapeout rejected its own layout, or crashed: a bug in tapeout, never the user's fault |

### Determinism

Same input, byte-identical output, on every run and every operating system. Tests compare text, a bug report has to reproduce, and a judge who runs a command twice should see the same thing twice. In practice that means:

- No iteration over a `HashMap` or `HashSet` in anything that reaches the output. The standard library seeds its hasher with random keys, so iteration order can change from one run to the next. `Vec` and `BTreeMap` have a fixed order.
- Every ordering in the pipeline is fixed: the order gates are numbered in, the order wires get their tracks, the order faults are listed in.
- Random tests use my own seeded generator (xorshift64\*, seeded through splitmix64), and every failure prints its seed and a command that reruns it.
- The repository stores text files with LF line endings on every operating system, so a Windows checkout doesn't put carriage returns into the files the tests read.

### Comments that teach

Every module opens with a doc comment that explains its chip-design idea in plain words, says where it sits in the pipeline, gives the main decision and the alternative I rejected, and states the invariants the rest of the code relies on. Every item, public or private, gets a doc comment. Comments inside functions say why, never what. When I take a shortcut, a `// shortcut:` comment names the limit and when I'd change it.

The model is the same as for this book: Philipp Oppermann's posts, which teach the idea while showing the code. Comments don't count toward the size limits below, so length costs nothing. Padding does: every sentence has to teach something.

### Size

Before kickoff I set myself at most 3,500 lines of code in `src/`, at most 500 in any one module, and at most 60 in any one function, counting only code outside the tests, so comments, blank lines and tests are free. The function limit is the clippy lint above, and every push checks it. The module limit held: the largest, `src/main.rs`, has 465 lines of code outside its tests. The total didn't. The full adder, `verify`, `--break` and the hint tables took `src/` past 3,500, and partway through the build I raised that limit to 4,000 instead of cutting features. Commit `b22f4b4` trimmed three lines to get back under the new limit, and `src/` reached 4,000 exactly when the `blind-lvs` switch in the `verify` chapter went in. The H50 reviews then took it down to 3,986: the list of characters an error message mustn't print raw kept missing whole blocks, and the list of blocks it may print that replaced it is shorter. Their fixes and the re-check's brought it back to 3,998. It had 4,026 at the freeze, twenty-six over. The last changes before the freeze answered the H50 re-check's finding that `verify` passed with LVS's functional half switched off: the attack that catches that, and the `blind-rows` and `blind-drc` switches that let anyone watch each checker get caught, took 18 lines, and the `compile_error!` that says why two switches don't build together took 10 more. I could have found twenty-six by squeezing code that rustfmt spreads out, but that would have meant churning mutation-tested code the night before the freeze to meet a number I set myself; I kept the lines and wrote this down instead. The review panel after submission found two gaps worth more than the number, and closing them took it to 4,067: 2 lines for `verify` to catch a blind DRC on every seed, and 39 for the command line to refuse a formula like `a | ~a` the way it refuses `1`. The README's code tour gives the command, and `readme_line_counts_match_the_code` keeps that number measured. I want a program a judge can read end to end.

### No clocks in tests

No test asserts anything about wall-clock time. A slow CI runner would turn a correct program red. Time budgets are enforced from outside the tests instead: on Linux, CI runs `cargo test` under `timeout 30`.

### Small commits

Each commit is small, with a conventional message (`feat(route): ...`) and a body that says why. Where it's practical, one commit lands one green test. I push only green commits, no commit is older than 18:00 UTC on 18 December, and my planning notes stay outside the repository. The brief asks for a history that shows the build, and this is how I give it one.

## Tests that don't trust the code they test

A test is only as good as the source of its expected answer. If the expected answer is computed by the same code that's under test, the test can only show that the code agrees with itself. So for each kind of answer tapeout gives, I plan a second source, built a different way, and the tests compare the two. Testing people call that second source an oracle. Here are the ones I'm planning:

1. **The formula against the gates.** Evaluate the parsed formula directly, and compare it on every input pattern with a simulation of the synthesised gates, and with a simulation of the circuit read back from the layout.
2. **Truth tables written by hand** for a few showcase designs, compared with the circuit read back from the layout.
3. **Two ways to read connectivity.** The extractor flood-fills the metal. A separate union-find pass works out which pins connect, sharing nothing with the extractor except the constants that say which way a wire runs.
4. **Two fault simulators.** One forces a single fault and runs one input pattern at a time. The other runs all the patterns at once with bitwise operations.
5. **A plain loop against the minimum test set.** For a minimum of k tests, try every set of k − 1 patterns and check that none of them catches every fault.
6. **Answers from outside the project.** A 2-input NAND gate needs exactly the tests 11, 01 and 10, and an n-input AND or OR gate needs exactly n + 1 tests. Those results come from testing textbooks, not from me, and the crash course shows where they come from.

The suite will also have snapshots: saved copies of the program's output, compared on every run to catch accidental changes to the drawing. They are never evidence. A snapshot says the output didn't change, not that it was right.

The tests run at three sizes:

| Tier | How it runs | What's in it |
|---|---|---|
| 1 | `cargo test`, the one command for judges | unit tests, 500 random designs, thousands of fuzz inputs, the command-line tests; 20 seconds is the target |
| 2 | its own CI job, in release mode | the same checks at 10,000 random designs, plus the bigger tests that `cargo test` skips by default |
| 3 | long runs on my machine | the numbers quoted in the README, each with the commit it ran on |

Every test that `cargo test` skips by default carries its reason in its `#[ignore]` attribute, so cargo prints why it was skipped.

## What's next

The rules lean on chip-design words I haven't explained yet: gates, nets, DRC, LVS, stuck-at faults, test sets. The next chapter is a crash course in all of them, worked by hand on `(a&b)|~c`.
