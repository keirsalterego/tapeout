# Property tests and fuzzing

Every chapter in Part II ended with unit tests, and every one of those tests checks an input I picked against an answer I worked out. That's the right first test, but it has a blind spot the size of my imagination: it only covers the cases I thought of. In a parser and a chip flow, most of the interesting cases are ones nobody thought of. A formula where an input folds away *and* another one fans out to three gates, a two-output design whose second output reuses a wire the first one inverted, an XOR chain whose routing needs every track: I didn't write those down, and I don't have to.

A property test states something that must hold for *every* input, and then checks it on as many generated inputs as the time budget allows. "Printing a formula and parsing it back gives the same formula." "The gates compute the formula on every row." "Every planted fault is caught." This chapter is about those properties, the corpus they run over, the oracles that don't trust tapeout's own code, and the fuzzers that hunt for a panic.

The code is in `tests/properties.rs`, `tests/oracles.rs` and `src/generate.rs`, as of commit `9c5f9d5`.

## Random formulas, as text

The property tests, `tapeout verify` and the fuzzers all draw formulas from one generator:

```rust,noplayground
{{#include ../../../src/generate.rs:gen_expr}}
```

The work happens in `gen_node`, which builds a formula with exactly `size` operators by recursion: one time in four a NOT (written `~` or `!` at random, always wrapped in parentheses), otherwise a binary operator with the remaining operators split at random between its two sides, which makes both lopsided chains and balanced trees likely. A leaf is one of `a` to `d`, or one time in ten a constant `0` or `1`, so constant folding gets exercised all the time.

The generator writes **text**, not syntax trees, and that's the most important choice in it. The text is what a user types, so every generated case goes through the lexer and the parser too: spaces around an operator or not, `~` or `!`, and, half the time, no parentheses around a binary expression, leaving precedence to decide what it means. That means the formula may parse to a different tree than the one the generator had in mind. I never compare the two. The oracle, the thing a test takes as the right answer, is always the parsed formula itself, evaluated row by row, against the chip. So I'm free to drop parentheses at random and let the parser's precedence rules take the blame if they're wrong.

The alternative was generating `Expr` trees directly and printing them. That would have been simpler to write, but every generated case would have had exactly the spacing and parentheses of my own printer, and the parser would only ever have seen one style.

The randomness comes from `src/rng.rs`, about 35 lines of code under a long comment: xorshift64*, seeded through splitmix64. tapeout has no dependencies, so `rand` was out, and I needed less than it offers anyway. What I need is that one number, the seed, gives the same sequence on every platform forever, so a failing seed in a bug report still fails a year later on a different machine. xorshift64* has one weak spot, that a state of zero stays zero forever, and seeding through splitmix64 with a fixed non-zero fallback removes it. I rejected a plain linear congruential generator because its low bits repeat with short periods, so every caller would have to remember to read only the high ones, and a larger generator such as xoshiro256** because it's stronger than anything here needs. (`below` reads the high bits anyway, with Lemire's multiply-shift rather than a modulo.)

## One corpus, built once

Every property runs over one shared corpus:

```rust,noplayground
{{#include ../../../src/generate.rs:cases}}
```

Case `i` of `n` gets seed `splitmix64(splitmix64(base) ^ i)` (`case_seed`; the verify chapter says why the base is scrambled first) and size `1 + i · 8 / n` operators. Small cases come first, so a basic bug fails on a tiny, readable formula before the large ones run. The base seed is `TAPEOUT_SEED` or `0x5EED`, and the count is `TAPEOUT_CASES` or 500.

Before the generated cases come the lines of `tests/regressions.txt`: formulas that once broke something, or edge cases I wanted checked on every run from the start. A tautology, `a | ~a`, which the library builds rather than rejects (only the command line refuses it). An input that folds away (`a & 0 | b & c`) and one that cancels out (`a & (b | ~b)`). Two vias of different nets that end up side by side. The widest single-output design that fit the old 8-gate limit, `a^b^c^d^a^b^c^d^a`. Names with digits and underscores. They come first so that a known bug fails on its own readable formula before anything random runs, and `regressions_corpus_passes` runs the five per-design properties on them at once. The file's own header sets the rule for the future: a formula a property test finds goes in with the date, the seed and what broke, and a unit test for it goes into the module that owns the bug.

The corpus is built once per test run and kept in a `OnceLock`, so each formula goes through the pipeline once however many properties look at it. That's what makes it affordable for ten tests to share 500 formulas inside CI's 30-second budget.

Two details there came from thinking about how a judge would run it. A malformed `TAPEOUT_CASES` fails the test at once with a message, never a silent fallback to 500: someone who types `TAPEOUT_CASES=1e6` should not see a green run of the wrong size. And a property that fails on a formula ends with the same three lines, the problem, the case and its formula, and the exact command that reruns it:

```text
  rerun: TAPEOUT_SEED=0x5EED TAPEOUT_CASES=500 cargo test --test properties prop_synth_preserves_function
```

## The properties

Each property is a plain function over one accepted case, returning `Err` with what broke. The named tests run one property each over the whole corpus, and `regressions_corpus_passes` runs the five per-design properties (round-trip, function, factory test, verdict width and the referee) over the regression file; the other tests see those lines as part of the corpus.

**Printing and parsing round-trip** (`prop_print_parse_roundtrip`). The parser's tree is printed back to text by a `Display` implementation, and parsing that text must give the same tree:

```rust,noplayground
{{#include ../../../src/parse.rs:printer}}
```

The printer puts in only the parentheses the parser's precedence needs. A child that binds more loosely than its parent needs them: `(a|b)&c`. So does a *right* child that binds equally, because the parser groups `a&b&c` as `(a&b)&c`, so `a&(b&c)` has to keep its parentheses to mean the same tree. That `<` on the left and `<=` on the right is exactly the kind of rule that's easy to get backwards, and the property pins it against the parser: if either side drifts, some generated formula round-trips to a different tree.

**Synthesis preserves the function** (`prop_synth_preserves_function`). Synthesis's `simulate` on the netlist must equal the parser's `eval` on the formula, on every row, for every output. The rows run over the formula's inputs, each mapped onto the netlist's with `project_row`. Walking only the netlist's own rows would miss an input that synthesis wrongly dropped: `eval` reads a missing name as false, so the two would agree on every row they compared.

**The factory test is sound and minimal** (`prop_atpg_sound_and_minimal`). The chosen rows catch every catchable stuck wire, a wire called redundant is caught by no row, and no set of one row fewer catches them all. The minimality search is a plain loop over subsets, written in the test file, independent of ATPG's cover table. `tapeout verify` runs the same check, and its chapter explains why one row fewer is enough.

**Routing never fails** (`prop_always_routes_and_passes`). Every generated design is either accepted, which means routed, DRC-clean and LVS-clean, or rejected with exit 1 as bad input. An exit-2 error on any case fails the test. This is the routing chapter's claim that the router can't fail, checked on the whole corpus. It also prints a histogram of die sizes, and on the default corpus it pins every number the README quotes from it: 467 designs routed and passed, in 221 die sizes, the smallest 11×6, the widest 141×27 and the tallest 72×43 tiles.

**Every planted fault is caught** (`prop_every_planted_fault_caught`). All four `--break` kinds on every accepted design: caught, or cleanly refused for having no site. The `--break` chapter describes it.

**The referee agrees with the extractor** (`prop_oracle_agrees_with_extract`). The referee is a second extractor, a union-find written apart from the flood-fill one the checks use; the next chapter introduces it. The two must connect the same pins on every accepted layout, as the sweep needs them to.

**Every verdict line fits 80 columns** (`verdict_lines_fit_80_cols`). The verdict lines are what a judge reads first, and a wrapped line is harder to read.

**Output is deterministic** (`prop_deterministic`). Running the first 200 accepted formulas a second time draws exactly the same picture, colour codes included. If anything in the pipeline depended on hash order or the clock, two runs would differ. There's no `HashMap` or `HashSet` in tapeout's own code today (the one `HashSet` under `src/` is in a unit test that counts seeds), and this test would catch one whose order reached the output.

**At least half are accepted** (`prop_at_least_half_accepted`). This one guards all the others. Every property skips rejected formulas, so a change that made most formulas rejected would leave every other property passing while checking almost nothing. The test fails if fewer than half the generated cases are accepted, and also if any is refused for a reason other than `fair_rejection`'s three (a constant, a bare wire, too many gates). Before that second condition, a parser that started refusing valid formulas would have passed as long as half the cases still got through. It also refuses `TAPEOUT_CASES=0`, which would otherwise make every property pass on nothing.

## Oracles from outside the code

The properties above check tapeout against itself: synthesis against the parser's `eval`, ATPG against a subset search. If the parser misread a formula, synthesis would faithfully build the misreading, and both would agree. `tests/oracles.rs` adds checks where the right answer comes from somewhere tapeout's code can't influence.

**Truth tables written by hand**, for the designs the README shows, compared against the chip LVS rebuilt from the metal:

```rust,noplayground
{{#include ../../../tests/oracles.rs:truth_tables}}
```

Two tables aren't written out at all, because they're arithmetic: the full adder's is `2·co + s = a + b + c`, and the comparator's is `eq = (a == b)` on two 2-bit numbers. Anyone can check those in their head.

**Metamorphic properties**: pairs of inputs whose answers must relate in a known way, for reasons that have nothing to do with how tapeout works. The first two run on 300 generated designs; the De Morgan check draws 1,000 random pairs of its own and must compare more than 200 of them.

- `prop_rename_vars`: renaming the inputs a→h, b→g, c→f, d→e reverses their order, so with two or four inputs every input moves to a different pin row (with three, all but the middle one) and the layout really changes. The gate count and the factory test's size must not, and the renamed design must still pass.
- `prop_whitespace_invariant`: a space after every operator and bracket and a tab in front can't change a single byte of the output.
- `prop_demorgan_equivalent`: `~(x&y)` and `~x|~y` are the same function, so tapeout must accept or reject both alike and, when it accepts, draw two chips with the same truth table.

**The two fault simulators agree** (`injection_matches_fault_sim_on_designs`): on every fault of 300 designs, forcing the wire in the scalar simulator changes the output on exactly the rows the bit-parallel one said.

And two tests that check the test machinery. `generator_reaches_every_feature` fails if the generator stops making any of the shapes the checks need to see: all four gate kinds, a wire that fans out, a redundant stuck wire, a design of the full 15 gates, `!` as well as `~`, named outputs and two outputs. A generator that quietly stopped making one of these would leave a hole in every random test at once. `many_outputs_pass` goes past the generator's two outputs, to designs with three, four and eight.

## Every small formula there is

Random sampling finds the bugs that are common. For small inputs I can do better than sample: I can try all of them.

```rust,noplayground
{{#include ../../../tests/oracles.rs:bounded_exhaustive}}
```

`all_exprs` builds every fully parenthesised expression with exactly a given number of operators: a leaf, `~x`, and `(x & y)`, `(x | y)` and `(x ^ y)` for every way of splitting the remaining operators between the two sides. Fully parenthesised means each string has exactly one parse, so the count is exact: over `a, b, c, 0, 1` that's 5 leaves, 80 formulas with one operator and 2,480 with two, 2,565 in all, run in the default suite. In CI's tier 2, every formula with at most 3 operators over `a, b, c` runs: 14,133 of them. Exactly 6 are refused, the ones that are only a wire (`a`, `b`, `c`, `~~a`, `~~b`, `~~c`), and the other 14,127 are drawn, routed and pass every check.

The important part is what each formula is checked against. The enumerator works out every formula's truth table while it builds the text, as an 8-bit mask, with Rust's own `!`, `&`, `|` and `^`. `a` is 1 on the odd rows, `0xAA`, and `(a & b)` is `0xAA & 0xCC`. It never parses anything. So a precedence or evaluation bug in tapeout's parser can't agree with it by accident. Every drawn chip must match the mask on all 8 rows, a constant must have the mask's value, and a bare wire must be the mask's input.

That wasn't true at first. The first version only checked that each formula was accepted or cleanly refused, and what the formula meant came from tapeout's own parser and `eval`. A review of the tests pointed that out: the exhaustive run was exhaustive about crashes but trusted the parser about meaning. Commit `077d32d` added the masks.

## Fuzzing: hunting for a panic

The properties check answers on valid input. The fuzzers check one thing on input that is mostly garbage: that `run` returns `Ok` or `Err` for every string and never panics. Each input runs inside `catch_unwind`, and the first panic fails the test with the input that caused it.

- `fuzz_run_never_panics` sends 5,000 random strings of 0 to 300 characters, drawn from every printable ASCII character, the operators again so they're common, a NUL, and a two-, a three- and a four-byte UTF-8 character, because UTF-8 boundaries are where column arithmetic goes wrong. Most are rejected at once, which is the point: it's looking for the one that panics instead.
- `fuzz_mutated_valid_exprs` sends 5,000 generated formulas with 1 to 3 random single-character edits: an insertion, a deletion or a replacement, drawn from the grammar's own characters plus the ones most likely to confuse it (a non-breaking space, an emoji, control characters, `-` and `;`). Nearly valid input reaches much deeper into the parser and synthesis than random noise does.

The default run is 10,000 inputs. The ignored `fuzz_soak` runs both fuzzers at any scale. The README's soak number is 10 million inputs, 5 million of each kind, with 0 panics, in 30 s on a release build, measured at commit `b0a4150` with the rest of its Evidence. The command line has a fuzzer of its own, `fuzz_cli_args`, which the command-line chapter describes.

## Two tiers

`cargo test` runs everything above at its default size: 500 cases, 5,000 inputs per fuzzer, and every formula up to 2 operators. Three tests are marked `#[ignore]` because they take longer: `sweep_many_layouts` (the corruption sweep on 200 layouts), `fuzz_soak`, and `all_exprs_up_to_3_ops_over_abc`. CI's tier-2 job runs the whole suite in release mode with the ignored tests included and 10,000 cases:

```text
TAPEOUT_CASES=10000 cargo test --release -- --include-ignored
```

CI passed on commit `0030f4f`, tier 2 included.

## Tests that test the tests

A test suite can pass because the code is right or because the tests are weak, and from the outside the two look the same. Two things in this project push back on that. The first is in this chapter already: the guards like `prop_at_least_half_accepted` and `generator_reaches_every_feature`, which fail when a test would otherwise pass on nothing.

The second is mutation testing: a tool changes the code in small ways, flipping a comparison or deleting a line, and reruns the tests; a change no test notices is a gap. A partial mutation run during the event found a few, and commit `8d2d2b2` added the tests that kill them. The sweep chapter has another example: weakening the referee's mutual-link rule to "either side" passed every test until commit `cd35920` gave it single-bit edits. Late on the second day a full run at `327ec45` scored 98.1% and left 25 survivors. Four were real gaps, now tested. Two were in an error that named no output when the user had named one (`errors_name_a_named_output`). One was the cost that synthesis's dynamic program gives a formula, which nothing compared with the gates it then builds; `generated_formulas_keep_their_function` now checks the two are equal on every design it builds from its 500 generated formulas. The last was the hint for a `"` in the middle of a formula, which no test told apart from the hint for one at the very start. The other 21 could never be caught, because the mutant computes the same thing: ten of them were `|` turned into `^` on bits that never overlap. Rather than tell the tool to skip them, I rewrote each spot so the mutant doesn't exist, and only where the code reads as well or better: sums of distinct bits, literal masks, a barycenter that turned out to be one row, a row bounds check that repeated what the lookup after it already refuses, and an input check that walks each row with the input off against the same row with it on. The run at `0391f8d` made 1,330 mutants and the tests caught all 1,262 that compile, 3 of them by hanging in a loop until the timeout, which counts as caught. Then `--break swap` changed to cross wires between cells, and the full run at `4de8488` left one survivor, a real gap: in `sink_pin`, which names a pin from its index, `k -= cell.pins.len()` turned into `k /= cell.pins.len()` names the right pin on the running example by luck, since index 4 minus 3 and index 4 over 3 are both 1. `full_adder_swap_names_pins_across_cells` pins a pin past two whole cells, where the two differ. The run after it, at `5ac1963`, made 1,348 mutants, and the tests caught all 1,274 that compile, 3 by timeout. A run over only the code changed since found one more real gap: in the hint for `y= >b`, the guard that reads a `>` as the second half of `=>` only when it comes right after the `=` had no case on the far side of it, and that formula is now one. The full run at the freeze commit, `9c5f9d5`, made 1,371 mutants, and the tests caught all 1,297 that compile, the same 3 by timeout. After the review panel, a run cut short at `3442619` found one more real gap, in the new truth-table refusal: `d.outputs.len() > 1` turned into `< 1` passed every test, because no case had a trivial output called `out` beside a second output, the one place the count decides whether the error names it. `refuse_trivial_by_truth_table` has that case now. The run at `30e1a03` made 1,390 mutants and the tests caught all 1,315 that compile, 3 by timeout; the last full run, at `48fd302` after the gate limit went to 15, also made 1,390, and the tests catch all 1,327 that compile, none by timeout. The tool runs from outside the project and never becomes a dependency. A few mutants make a test allocate without end, so on a machine with less than 16 GB I run the tests through a cargo runner that caps their memory (`ulimit -v 2500000`).

## What's next

Properties and fuzzers attack the pipeline with inputs. The next chapter attacks the checkers with damaged layouts: the corruption sweep tries every small edit near the metal and asks whether DRC and LVS notice.
