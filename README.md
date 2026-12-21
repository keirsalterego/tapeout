<p align="center"><img src="docs/banner.png" alt="tapeout: formula in, chip out, proof attached. One binary, zero dependencies, Linux, macOS and Windows; beside it, the full adder tapeout drew in the terminal, with DRC, LVS and the factory test all passing." width="100%"></p>

<p align="center"><a href="https://youtu.be/viHqRptGBK4"><b>▶ Watch the 2-minute launch video</b></a><br><sub>recorded at v0.1.1, when the gate limit was 8; its numbers (357 tests, 1,297 mutants) are older than the re-measured ones under <a href="#evidence">Evidence</a></sub></p>

# tapeout

*Code Olympics Winter 2026, Precision lane.* A chip can't be patched after it's made, so chip design checks every layout twice: against its wiring rules and against its schematic. tapeout does both, then checks the checkers.

Type a logic formula. Get a chip layout, a machine-checked proof that the wiring computes your formula, and the smallest factory test that catches every stuck wire that can change the answer.

Every proof here is by exhaustion: I check every input row, 16 at most, and try every smaller test set. That's why a design has at most 4 inputs; it can have up to 15 gates.

One Rust binary, zero dependencies (test: `no_dependencies_in_manifest`). Named after the last step of chip design; tapeout stops at a checked layout on a grid, not at a file a factory could use. How each stage works, with its code, is in [the book](https://keir.is-a.dev/tapeout/).

In numbers, each with the command that reproduces it under [Evidence](#evidence): 364 tests, 98.9% of lines covered, all 1,327 compiling mutants caught, and 10 million fuzzed inputs without a panic.

![tapeout drawing a full adder, catching two swapped wires that only LVS can see, passing its self-checks, then failing them on a build whose LVS was blinded on purpose](docs/demo.gif)

Precision asks for three things, and each has its place here. The edge cases I handle are under [Try to break it](#try-to-break-it), one test per row. What I don't handle is under [Known limits](#known-limits). Every claim about what tapeout does names the test behind it, and every number under [Evidence](#evidence) names the command that reproduces it. The suite fails if a test name here is wrong or a command here stops exiting as its comment says (tests: `readme_claims_name_real_tests`, `claim_bullets_name_tests`, `readme_examples_run`).

## Quick start

```sh
git clone https://github.com/keirsalterego/tapeout && cd tapeout
curl -fsSLo tapeout https://github.com/keirsalterego/tapeout/releases/latest/download/tapeout-$(uname -s)-$(uname -m) && chmod +x tapeout
curl -fsSLO https://github.com/keirsalterego/tapeout/releases/latest/download/SHA256SUMS && grep "$( (sha256sum tapeout 2>/dev/null || shasum -a 256 tapeout) | cut -c1-64)" SHA256SUMS   # prints its line if the binary matches the release's checksum
# no binary for your machine? cargo build --release && cp target/release/tapeout .
./tapeout '(a&b)|~c'                  # a chip, its proof, its factory test
./tapeout '(a&b)|~c' --break swap     # exit 0 = caught, 2 = missed: a wiring bug only the schematic check catches
./tapeout 's = a^b^c; co = a&b | c&(a^b)'   # a full adder, two outputs
./tapeout verify                      # self-check 10,000 random chips
cargo test                            # every default test (Rust 1.87+)
cargo run --features blind-lvs --target-dir target/blind -- verify 20   # exit 2: LVS blinded on purpose; verify catches it
# now try to break it:
./tapeout ''                          # exit 1: expected operand at column 1
./tapeout 'a&b&c&d&e'                 # exit 1: 5 inputs; the limit is 4
./tapeout "‘a&b’"                     # exit 1: a curly quote; type a plain '
./tapeout -a                          # exit 1: unknown option; NOT is ~a
./tapeout '(a & b'                    # exit 1: expected ')' at column 7
./tapeout '1'                         # exit 1: a constant, nothing to build
```

The binary and `tapeout verify` need nothing installed.

On Windows, from a terminal (double-clicking a console app only flashes a window): `curl.exe -fsSLo tapeout.exe https://github.com/keirsalterego/tapeout/releases/latest/download/tapeout-Windows-x86_64.exe`, then `.\tapeout.exe "(a&b)|~c"`.

`cargo test` needs Rust 1.87 or newer ([rustup.rs](https://rustup.rs)): about 5 s to build the tests the first time, then about 6 s to run them. Its 3 ignored tests are larger runs of the same checks, which CI runs on every push: `TAPEOUT_CASES=10000 cargo test --release -- --include-ignored`.

Before a chip is manufactured it goes through these same steps: synthesis, placement, routing, design-rule checks (DRC), layout-versus-schematic (LVS) and test generation. tapeout runs all of them on your formula, and its checkers work every connection out again from the drawn metal alone (test: `extracted_netlist_equals_the_netlist_laid_out`).

tapeout takes at most 4 inputs, 15 gates, 256 bytes, names of up to 8 characters and nesting 32 deep (tests: `rejects_five_inputs`, `gate_limit_is_fifteen`, `len_256_accepted_257_rejected`, `ident_9_chars_rejected`, `rejects_too_deep`). See [Why the limits](#why-the-limits).

| Check | In plain words |
|---|---|
| DRC | wiring rules: no shorts, no breaks, no wire through a cell |
| LVS | the drawn chip computes your formula, pin by pin and row by row |
| ATPG | the factory test: the fewest inputs that catch every stuck wire that can change an output (a stuck-at fault), proved minimal; the rest are listed as redundant (test: `redundancy_reported`) |

## What it prints

The full adder from the quick start, with `--no-color`. It adds the bits a+b+c, with `s` the sum and `co` the carry; `a^b` is built twice, because each output is synthesised separately (see Known limits; test: `no_gate_sharing`).

```text
  ╔════════════════════════════════════╗
  ║  ●──●                              ║
  ║  │●─┼●                             ║
  ║  ││●┼┼─────────●─────────●         ║
  ║  │││││      ●──┼────────●│         ║
  ║  │││││      │ ●┼────────┼┼●        ║
  ║  │││││      │●┼┼●       │││        ║
  ║  │││││      │││││      ●┼┼┼●       ║
  ║  │││││      │││││      │││││       ║
a ║──●││●┼─▒▒▒▒ │││●┼─▒▒▒▒ │●┼┼┼─▒▒▒▒  ║
  ║   ││││▒XR2──●││ │▒ND2──● │││▒XR2───║ s
b ║───●││●─▒▒▒▒  ││ ●─▒▒▒▒   ●┼┼─▒▒▒▒  ║
  ║    │││       ││           ││       ║
c ║────●●┼─▒▒▒▒  ││           ●┼─▒▒▒▒  ║
  ║     ││▒XR2───●│            │▒ND2───║ co
  ║     │●─▒▒▒▒   │            ●─▒▒▒▒  ║
  ║     ││        │                    ║
  ║     ●┼─▒▒▒▒   │                    ║
  ║      │▒ND2────●                    ║
  ║      ●─▒▒▒▒                        ║
  ║                                    ║
  ╚════════════════════════════════════╝
key  ─ lower wire  │ upper wire  ● via  ND2 NAND  NR2 NOR  XR2 XOR  INV NOT
tests (a b c): 100 010 110 001 101 011
DRC   pass  wiring rules: 0 violations
LVS   pass  the drawn chip computes both formulas (pins + 8/8 rows each)
ATPG  pass  factory test: 6 tests catch all 34 catchable stuck wires; no 5 can
```

The picture is drawn tile for tile from the same grid the checkers read (test: `render_matches_grid`); `┼` is two wires crossing without touching. The `tests` line is the factory test: six input rows, read as a b c. A test re-reads this layout from its metal and checks that it adds: on row 111 it gives co=1 s=1, binary 11, which is 3 (test: `truth_tables_match_extracted`).

And a planted fault, `--break swap`, which crosses two wires before routing: on `(a&b)|~c`, inputs `a` and `c` trade places between the two NANDs. The router draws legal wires to the wrong pins, so DRC passes; only LVS, which compares the drawing with the netlist (the gates and wires synthesis built) and with the formula, can catch it. Under the drawing, with an `X` on each crossed pin, it prints:

```text
planted: nets a and c swapped at cell 0 (ND2) pin A and cell 1 (ND2) pin B
DRC   pass     wiring rules: 0 violations
LVS   FAIL     structural: cell 0 (ND2) pin A: expected net a, found net c
               (functional: output out is 0 at a=1 b=0 c=0, should be 1)
ATPG  not run  the layout failed LVS
caught: the planted swap was found by LVS (structural and functional)
```

Both halves of LVS fail: the structural check names the first wrong pin, and the functional check names an input row where the chip, which now computes `(c&b)|~a`, gives the wrong answer (test: `hero_break_blocks_word_for_word`). In `a&b` the only swap crosses one NAND's two inputs, which no row can show; LVS says `functional check passes: NAND is symmetric`, and its structural half alone fails the chip (test: `break_swap_falls_back_to_one_gate`).

## How it is tested

| Level | What is tested | How | Test |
|---|---|---|---|
| The chip | every stuck wire in your layout | exhaustive fault simulation, then the exact minimum test set, checked against every smaller set | `minimum_cross_check` |
| The checker | DRC and LVS themselves | I change one wire or via at a time and require DRC to catch it or a second, independent extractor to prove it harmless, and I swap the wires of every pair of pins before routing, which only LVS can catch: 0 missed (counts under [Evidence](#evidence)) | `sweep_breakdown_has_no_misses`, `relabel_sweep_is_always_caught`, `prop_every_planted_fault_caught` |
| tapeout | its own code | property tests on random designs, every formula up to 2 operators checked against a truth table worked out without the parser, fuzzing, and mutation testing (every code change that compiles caught; see [Evidence](#evidence)) | `prop_atpg_sound_and_minimal`, `all_exprs_up_to_2_ops`, `fuzz_mutated_valid_exprs` |

A self-check you have only ever seen pass proves little, so you can break a checker and watch `tapeout verify` catch it. Each checker has a Cargo feature that switches it off, one at a time; they're off unless asked for, and no release is built with one (test: `release_builds_no_feature`). Each is caught by a different attack:

| Build with | What it switches off | `verify 20` fails at | The attack that catches it | Test |
|---|---|---|---|---|
| `blind-lvs` | LVS's structural half, the pin-by-pin comparison | case 0, `layout edits caught or harmless` | swapping two pins' wires before routing; on `c&b` the swap leaves the answer right, so only the pins could tell | `verify_catches_a_blind_lvs` |
| `blind-rows` | LVS's functional half, the truth-table check | case 0, `LVS structural and functional` | the chip signed off against the formula's complement, every output inverted: every pin matches, only the rows differ | `verify_catches_a_blind_lvs_rows_half` |
| `blind-drc` | DRC, which then reports nothing | case 0, `layout edits caught or harmless` | single edits to the metal: on `c&b` edits DRC must catch reach LVS instead, and an edit only LVS caught fails the check | `verify_catches_a_blind_drc` |

Until a review tried it, a build with no functional half passed `verify`, since every pin swap also breaks the structural half; the complement attack closed that.

The table is for the default seed, and each switch is caught on every seed: with any one of them, `verify 20` fails on all of seeds 0 to 255, and with `blind-drc` so does the full 10,000-design run (each seed checked with `tapeout verify 20 --seed S` and `verify --seed S` in that build). DRC's row used to have a gap, which the hostile review at H62 found. A blind DRC was caught only when a swept edit also got past LVS and changed which pins connect, and on some seeds none did: seeds 87 and 89 passed `verify 20`, and 2, 54 and 172 passed the full run. Once DRC passes, a metal edit can't fail LVS (`drc_clean_edits_never_fail_lvs`), so an edit only LVS caught is one DRC missed, and `layout edits caught or harmless` now fails on it (`a_metal_edit_only_lvs_caught_fails_the_sweep`). The default build's edit counts didn't change.

```sh
cargo run --features blind-lvs --target-dir target/blind -- verify 20   # exit 2
```

```text
verify  20 random designs from seed 0x5EED
failed: case 0 'c&b': layout edits caught or harmless
verify: FAIL
error: verify failed; the 'failed:' line above says where
  this is a bug in tapeout, not in anything you typed
  repro: tapeout verify 20 --seed 0x5EED   (tapeout 0.1.4 blind-lvs linux-x86_64)
  blind-lvs: this build's LVS skips its structural half on purpose
```

A blind binary names its switch in `--version` and in its last line, where a real build says where to report a bug, and two switches at once don't compile (CI's lint job tries each pair). CI runs each test above in its own build: `cargo test --features blind-rows --target-dir target/blind-rows --test cli blind`, and likewise for the other two. Built blind, 30 other tests fail (40 with `blind-drc`), as they should; `--no-fail-fast` shows them all.

Here you could test every input: 8 rows for `(a&b)|~c`. A production chip can have 2^100 rows, so the factory needs the fewest that still catch every stuck wire. Try `./tapeout 'eq = ~(a1^b1) & ~(a0^b0)'` (are two 2-bit numbers equal?): 4 of its 16 inputs suffice, and no 3 do. (test: `atpg_minimum_sizes`)

## Try to break it

Every row below is a test. A user error exits 1 and says how to fix the input, and a parse error points at its column with a caret, except four about the whole formula: too long, too deep, too many inputs, and an input named `out` when the output has no name. In 10 million fuzzed inputs nothing panicked (tests: `fuzz_run_never_panics`, `fuzz_soak`); if something ever does, tapeout prints a bug report and exits 2, not a Rust backtrace (test: `a_panic_prints_the_bug_block_and_exits_2`).

| Attack | What happens | Test |
|---|---|---|
| **Empty** | | |
| no arguments | the usage, exit 1 | `no_args_usage_exit_1` |
| flags but no formula, `tapeout --break short` | no formula given, the usage and a hint | `every_user_error_has_hint` |
| stdin piped in | never read; the usage, at once | `piped_stdin_is_ignored` |
| `''`, `'   '` | expected operand at column 1 / 4 | `rejects_empty` |
| a constant, `'1'` or `'a & 0'` | constant output: nothing to fabricate; the error says what it folded to | `constant_exit_1`, `every_user_error_has_hint` |
| a wire, `'~~a'`, `'a&1'` | it simplifies to input a | `wire_hint_matches_input` |
| unquoted shell, `tapeout a&b` | the shell ate `&b`; the hint shows the quoted form | `bare_wire_hints_quoting` |
| **Malformed** | | |
| unicode, emoji, `é` | named, with its code point; the echo shows it as `?`, with the caret under it | `caret_aligns_after_tab_and_wide_char` |
| a Cyrillic `а`, which looks exactly like `a` | named with its code point, `'а' (U+0430)`, so it can't pass for an `a` | `notation_hints`, `quote_char_follows_its_rule` |
| smart quotes, non-breaking space | named, with a copy-paste hint | `nbsp_and_smart_quotes_clear_error` |
| right-to-left override, zero-width space, any combining mark, Hebrew or Arabic letters | named by code point alone (only a short list of safe blocks prints as itself); the echo shows them as `?`, so nothing reorders the line or moves the caret | `invisible_chars_escaped_in_error_echo`, `quote_char_follows_its_rule`, `printable_keeps_only_printable_ascii` |
| control characters, ANSI escapes | shown as `?`; no escape reaches the terminal | `control_chars_escaped_in_error_echo` |
| a 100 KB `--break`, `--seed` or count value | echoed cut to 20 characters and `...`, one line | `echoed_cuts_long_values` |
| `A`, `+`, `*`, `&&`, `\|\|`, `==`, `!=`, `not a`, `a and b`, `¬a`, `a ∧ b`, `a -> b`, `a <-> b`, `a < b` | a hint with the symbol, or the formula, to write instead | `notation_hints` |
| `a & 10`, `a ^ 0x1` | the constants are the single digits 0 and 1 | `notation_hints` |
| `y=a&b z=a\|b`, a missing `;` | separate outputs with `;` | `notation_hints` |
| non-UTF-8 argument | argument 1 is not valid UTF-8 | `non_utf8_arg_exit_1` |
| unknown flag, `-a` | the usage and a hint; for NOT write `~a` | `unknown_flag_usage`, `dash_a_hints_not` |
| **Huge** | | |
| 30,000 bytes | formula is 30000 bytes; the limit is 256 | `huge_arg` |
| 257 bytes; 128 `é` (256 bytes) | too long; within the byte limit, then refused at column 1, since `é` isn't a name character | `len_256_accepted_257_rejected`, `len_counts_bytes_not_chars` |
| 33 nested `(`, 255 `~` | nesting deeper than 32, no stack overflow (Windows too) | `rejects_too_deep`, `deep_unary_chain` |
| 5 inputs; 16 gates | the limit is 4; too large: 16 gates (max 15) | `rejects_five_inputs`, `gate_limit_is_fifteen` |
| **Ambiguous** | | |
| `a \| b & c` | `a \| (b & c)`: `~` binds tightest, then `&`, `^`, `\|` | `parses_precedence` |
| `tapeout verify` vs `tapeout -- verify`, `tapeout --no-color verify 20` | the command vs. the formula `verify`; after a flag, a hint to put it first | `verify_word_after_double_dash_is_expression` |
| `y = a = b`, a repeated output name | refused, with the column of the second `=` or name | `grammar_edge_cases`, `duplicate_output_rejected` |
| `a & false`, `y = true \| a` | refused: the constants are 0 and 1, and the hint names the digit | `notation_hints` |
| an input or output named `n3` | refused: `n0`, `n1`, ... name the chip's internal wires, and one label must mean one wire | `notation_hints` |
| `--break` or `--seed` twice; `verify +5` | refused: plant one fault per run; one seed per run; a count is plain digits, and a seed is digits or 0x hex | `break_unknown_kind_usage`, `every_user_error_has_hint` |
| a constant that doesn't fold, `a \| ~a`, `a & ~a` | refused like `a \| 1` and `a & 0`, exit 1: the command line reads the truth table before building | `logic_constants_and_wires_refused_like_folded_ones`, `refuse_trivial_is_exactly_the_trivial_tables` |
| `a & a`, `a \| a&b` | refused like `a & 1`: the output always equals input a | `refuse_trivial_by_truth_table`, `refuse_trivial_agrees_with_synth_on_folds` |
| **The environment** | | |
| a closed pipe, `\| head -1` | exit 0, quietly | `broken_pipe_no_panic` |
| stdout on a full disk (`> /dev/full`) | exit 1 with the OS's reason, and a hint to check where the output goes | `stdout_full_errors_cleanly` |
| stderr on a full disk | still exits 1, no panic | `stderr_full_still_exits_1` |
| `NO_COLOR=1`, a pipe, `TERM=dumb` | no colour codes | `color_enabled_truth_table`, `piped_output_has_no_color` |
| **The one DRC can't see** | | |
| `--break swap` | DRC passes, both halves of LVS catch it (output above) | `break_verdict_lines` |
| a fault with nowhere to go: `~a --break swap`, `~a --break short`, `~(a&a) --break open` | refused, exit 1: no two-input cell to swap, no two inputs to short, no wire long enough to cut; with a hint | `break_no_site_exit_1`, `no_site_is_a_clean_error` |

## Known limits

- No gate sharing between or within outputs: `~a&b | ~a&c` builds the inverter of `a` twice, and the full adder builds `a^b` twice (test: `no_gate_sharing`).
- The truth-table refusal is the command line's. Synthesis refuses only what folding finds, so the library's `run` still builds `a | ~a` as two gates and `a & a` as one, with a note that the output never changes or always equals input a: those chips are where ATPG's redundant faults get tested (tests: `rejects_constant`, `constant_output_note`, `wire_by_logic_note`).
- Single stuck-at faults only, not bridges or delays. The minimal test set is minimal for this fault list (stuck at 0 and stuck at 1 on every net, and on every fan-out branch, each extra place a net is read) on this netlist, not for the formula in general (test: `fanout_branches_listed`).
- Dies are larger than a search router's, because every wire gets private tracks: a deep design can be 141 tiles wide (15 XORs in a chain) and 15 one-gate outputs 65 tall, more than a terminal's 80 × 40. The designs on this page fit (test: `showcase_fits_80x40`).
- Two wire ends of different nets can sit side by side in the picture (`●●`) without being connected: the checkers read connections, not adjacency (test: `half_links_and_wrong_way_bits_never_connect`).
- A closed stdout (`>&-`) behaves like `> /dev/null`: Rust's runtime reopens a closed standard stream on `/dev/null` before `main` runs, so there's no error to report (test: `closed_stdout_behaves_like_dev_null`).

**What a pass does not mean.** Cells are black boxes: a `ND2` is assumed to be a NAND, and nothing below the gate level is drawn or checked. The checks read the routed grid; the terminal picture is tied to that grid by `render_matches_grid`. The factory test is minimal for this netlist's stuck-at faults, not for every possible circuit that computes the same formula.

## Evidence

Measured at commit `d281a31` on my laptop (Linux, x86-64, 16 threads), each with the command that reproduces it, after the gate limit went from 8 to 15; the mutation score is one run at `48fd302`, whose code is the same (the commit after it changed only documentation, the version number and one regression-file formula with the counts it moves). Release v0.1.4 is built from a later commit: since the restamp, only documentation, the version number and verify's time in `--help` (about 4 s, not 1) have changed. On the older laptop I started on, every time below is about twice as long.

- **Tests:** 364 in the default run, 6.4 s after the build: 263 unit tests, 50 CLI tests that run the binary, 14 property and fuzz tests, 10 oracle tests (checks against answers worked out independently), 1 snapshot test, 6 tests of this README and the manifest, and 20 doc tests: `cargo test`. Three more CLI tests need a blind build, one per switch, and CI runs each with its feature.
- **Coverage:** 98.9% of lines, 98.7% of regions: `cargo llvm-cov --summary-only` (after `cargo install cargo-llvm-cov` and `rustup component add llvm-tools-preview`). CI fails below 97%.
- **Mutation testing:** cargo-mutants made 1,390 small changes to the code at commit `48fd302`, and the tests caught all 1,327 that compile: 100%, none by timeout. Earlier runs left survivors: real gaps, each now tested, and mutants that computed the same thing as the code, which I rewrote away rather than tell the tool to skip (the book's properties chapter lists them). This run took 81 minutes, sharing the laptop with other checks (the one before it, at 8 gates on an idle laptop, took 28), after `cargo install cargo-mutants`: `TAPEOUT_CASES=100 cargo mutants -j2 --timeout 120`. Every mutant of that run and what happened to it: [`docs/evidence/mutants-48fd302.txt`](docs/evidence/mutants-48fd302.txt).
- **The corruption sweep:** 5,615 single edits on 8 layouts (the six example formulas in `src/generate.rs`, `~(a&b)` and a half adder): 61 caught as SHORT, 766 OPEN, 770 OBSTRUCTION, 198 BOUNDS, 1,861 DANGLING, 1,653 VIA, 306 proven harmless by a second extractor, written separately with union-find, 0 missed (`cargo test sweep_breakdown -- --nocapture`). The larger run CI makes on every push: 377,877 edits on 200 layouts, 0 missed (`TAPEOUT_CASES=10000 cargo test --release --test properties sweep_many_layouts -- --include-ignored --nocapture`).
- **LVS's own sweep:** an edit to the metal that gets past DRC can't change what LVS sees, so the sweep above never reaches LVS. This one lies to the router instead: every pair of sink pins (cell inputs and die outputs) with different nets swaps labels before routing. 15,404 swaps on 184 designs: 8,845 caught by LVS, 6,559 by DRC (1,007 SHORT, 717 OPEN, 4,835 OBSTRUCTION), 0 missed (`cargo test relabel_sweep_is_always_caught -- --nocapture`).
- **verify:** `tapeout verify` checks 10,000 random designs, then attacks 20 of their layouts with 36,011 edits: every single-tile edit, and every swap of two pins' wires before routing, the attack that reaches LVS. 4.2 s with the static release binary (v0.1.3, musl's allocator is the slower part), 2.5 s built from source with `cargo build --release`: `tapeout verify`.
- **Every small formula:** all 2,565 formulas with at most 2 operators over `a, b, c, 0, 1` pass or are clean user errors; all 14,133 with at most 3 operators over `a, b, c` were run, 14,127 pass and exactly the 6 bare wires are refused. The command line also refuses by truth table: of the 2,565 it refuses 1,524, exactly those whose table is all 0s, all 1s or one input's (`refuse_trivial_is_exactly_the_trivial_tables`). All three run with `cargo test --release --test oracles -- --include-ignored --nocapture`.
- **Routing can't fail:** every one of the 467 designs the property tests build (`tests/regressions.txt`, designs with 1 to 8 outputs that once broke something, then the generated cases) routes and passes, in 221 die sizes, from 11×6 up to 141 tiles wide (141×27) and 43 tiles tall (72×43): `cargo test --test properties prop_always -- --nocapture`.
- **Fuzzing:** 10,000 random and mutated inputs per default run, 0 panics (`fuzz_run_never_panics`, `fuzz_mutated_valid_exprs`). The soak: 10 million inputs (5 million random strings, 5 million generated formulas with 1 to 3 characters changed), 0 panics, 40 s in release: `TAPEOUT_CASES=5000000 cargo test --release --test properties fuzz_soak -- --ignored --nocapture`.
- **Same output on every OS:** the output of this page's designs is byte-identical on Linux, macOS and Windows (test: `snapshots_match`, run on all three in CI).

## How it works

One module per stage, each a function from the last stage's output to its own:

- **parse** is a hand-written recursive-descent parser that refuses 257 bytes unread and stops at 33 levels of nesting, so nothing can overflow the stack (tests: `rejects_too_deep`, `deep_unary_chain`).
- **synth** folds constants, then maps the formula onto NAND, NOR, XOR and inverter cells with a dynamic program that tracks each node's cost in both polarities, because CMOS gates invert: a NAND takes four transistors, an AND six (test: `dp_gate_counts`).
- **place** puts each gate in a column by its logic depth and orders each column by where its outputs go (tests: `hero_placement_by_hand`, `every_column_follows_its_sinks`).
- **route** is a channel router where every wire gets its own private tracks (tests: `tracks_are_private`, `prop_always_routes_and_passes`).
- **extract** rediscovers every connection from the drawn metal alone (test: `grid_has_no_net_ids`).
- **drc** checks six wiring rules, and the sweep makes each of them fire (test: `sweep_breakdown_has_no_misses`); **lvs** rebuilds the netlist from the metal and compares it with the formula, structurally and on every row (tests: `extracted_netlist_equals_the_netlist_laid_out`, `lvs_two_outputs`).
- **atpg** simulates every single stuck-at fault on every row at once (all 16 rows in one 16-bit word), then finds the smallest set of rows that catches them all (tests: `prop_fault_sim_matches_literal_injection`, `minimum_cross_check`).
- **render** draws the die; **plant** (`--break`) damages it on purpose; **sweep** and **verify** attack the checkers (tests: `snapshots_match`, `prop_every_planted_fault_caught`, `verify_small_n`).

| Stage | File | Code lines | Contract |
|---|---|---|---|
| parse | `src/parse.rs`, `src/parse/hints.rs` | 562 | formula text → named outputs, or an error with a column and a hint |
| synth | `src/synth.rs` | 251 | design → netlist of INV, ND2, NR2, XR2 gates; `simulate` |
| place | `src/place.rs` | 189 | netlist → cells and pins on a grid |
| route | `src/route.rs` | 215 | placement → two-layer metal, with no net names stored |
| extract | `src/extract.rs` | 89 | metal → connected components and the pins on each |
| drc | `src/drc.rs` | 243 | metal + pins → wiring-rule violations |
| lvs | `src/lvs.rs` | 162 | metal + pins → the netlist drawn, checked against the formula |
| atpg | `src/atpg.rs` | 169 | netlist → fault list, detection sets, minimum test set |
| render | `src/render.rs` | 249 | report → the drawing and the lines under it |
| plant | `src/plant.rs` | 232 | `--break`: a planted fault and which check caught it |
| corrupt, sweep | `src/corrupt.rs`, `src/oracle.rs`, `src/sweep.rs` | 370 | the edit injector, the union-find oracle, the corruption sweep |
| verify | `src/verify.rs`, `src/generate.rs`, `src/rng.rs` | 416 | `tapeout verify`: random designs and the self-checks, inside the binary |
| CLI | `src/main.rs`, `src/error.rs` | 748 | arguments, errors, exit codes, output plumbing |
| pipeline | `src/lib.rs` | 172 | formula → report: the stages above in order, and the checks between them |

4,067 lines of code in `src/` outside tests: each file up to the `#[cfg(test)]` that declares its unit tests, which live beside it in `<module>/tests.rs`, without blank or comment lines (`for f in src/*.rs src/parse/*.rs; do case "$f" in */tests.rs) ;; *) sed '/^#\[cfg(test)\]/,$d' "$f";; esac; done | grep -cvE '^\s*(//|$)'`); every stage's module opens with what the stage does in chip terms, and [the book](https://keir.is-a.dev/tapeout/) walks through each with its code.

## Design decisions

Each choice, and what it cost:

- No dependencies: nothing to download, and I wrote the parser, the design generator and its random numbers myself.
- No net names in the grid: a router bug can't hide in the router's bookkeeping, and the checkers rebuild every connection from the metal.
- Private tracks for every wire: routing can't fail, and dies come out wider.
- Proof by exhaustion, at the price of the limits ([Why the limits](#why-the-limits)).
- A second method behind each checker, written separately: union-find against flood-fill extraction, a scalar fault simulator against the bit-parallel one, a brute-force subset search against the cover table, and textbook results (a 2-input NAND needs exactly 3 tests, an n-input AND or OR n + 1; tests: `nand2_textbook`, `atpg_textbook_and_or`).

## Why the limits

At most 4 inputs keep every proof exhaustive: 2^4 = 16 rows, so LVS checks every row of every output, and the minimum factory test is found by trying every subset of rows (2^16 of them) rather than by a heuristic. Above 4 inputs that search stops being instant: 5 inputs make 2^32 subsets. The gate limit was 8 until the review panel after submission called it the entry's main weakness; 15 is the most that keeps the factory test's verdict within 80 columns, since 15 gates make at most 98 stuck wires and 16 could make 104, and the fault list fits one 128-bit word. The 256-byte limit fits 15 one-gate outputs with 8-character names written without spaces (239 bytes), and it turns away a 30 KB argument before reading a character. (tests: `rejects_five_inputs`, `gate_limit_is_fifteen`, `huge_arg`, `len_256_accepted_257_rejected`, `eight_outputs_with_long_names_fit`)

## What already exists

Production chips go through these steps in tools like [OpenROAD](https://theopenroadproject.org) and [LibreLane](https://github.com/librelane/librelane) (the flow behind [Tiny Tapeout](https://tinytapeout.com)), [Qflow](https://opencircuitdesign.com/qflow/), and the university suite [Alliance](https://github.com/lip6/alliance). ATPG tools such as [Atalanta](https://github.com/hsluoyz/Atalanta) and [Fault](https://fault.readthedocs.io/en/stable/) make the factory tests (exact minimum test sets are known work too: Flores, Neto and Marques-Silva gave an exact method in 2001, [doi:10.1145/502175.502186](https://doi.org/10.1145/502175.502186)), and [Logisim](https://cburch.com/logisim/) draws circuit diagrams from formulas. tapeout is a miniature of the whole path, from formula to checked layout to minimal test, in one binary that draws the result in your terminal. It teaches and checks the same steps at a size where every proof is exhaustive, and replaces none of them.

## Build from source

```sh
cargo run --release -- '(a&b)|~c'
```

A cold release build takes under 3 seconds; there is nothing to download. Built with Rust 1.98; CI also runs `cargo test` on 1.87, the oldest supported version.

## Platform notes

| Shell | Quote the formula with | Example |
|---|---|---|
| bash, zsh | single quotes (`!` breaks inside double quotes in bash) | `./tapeout '(a&b)\|~c'` |
| PowerShell | single quotes | `.\tapeout.exe '(a&b)\|~c'` |
| cmd | double quotes (`^` is cmd's escape character) | `.\tapeout.exe "(a&b)\|~c"` |

bash, zsh and PowerShell split an unquoted `;`, and zsh refuses an unquoted `*` with "no matches found". If quotes reach tapeout itself (cmd keeps single quotes), the error says so (test: `notation_hints`).

Colour turns off for a pipe or a file, a non-empty `NO_COLOR`, `TERM=dumb` and `--no-color` (tests: `color_enabled_truth_table`, `piped_output_has_no_color`). A binary downloaded with a browser on macOS may need `xattr -d com.apple.quarantine tapeout`. There is no Linux-on-ARM binary; build it from source (the `curl` line fails cleanly there, because of `-f`).

## How I used AI tools

I built tapeout with Claude Code (Anthropic's coding agent, running Claude Opus 5.5).

- **Before kickoff**, as the rules allow, I wrote the design and the test plan with its help: the pipeline, the limits, every error message and the test tables. No code was written before 18 December, 18:00 UTC.
- **In the two hours after kickoff**, Claude Code agents wrote the stages in parallel from that plan, each in its own git branch, and I reviewed and merged them. That's why the history shows the pipeline working about 90 minutes after kickoff. Every commit is timestamped inside the window.
- **After that**, the code and tests were written in a single session, and independent review agents acted as judges: a hostile tester, a fresh-clone reviewer and a code reviewer. Their findings were fixed, each in its own commit, and every finding about what tapeout does got a test (for example `invisible_chars_escaped_in_error_echo`); a finding about wording was fixed in the text it was about.
- The [book](https://keir.is-a.dev/tapeout/) (source in `docs/book/`) was drafted by an agent from the code and checked against it; its code samples are included from `src/`, so they can't drift.
- The [launch video](https://youtu.be/viHqRptGBK4) was made with AI tools too. Its voice is AI-generated with Kokoro (the `af_heart` voice, run locally), and I composed it with HyperFrames from vhs recordings of tapeout itself. Every claim in it was one this README made at v0.1.1, when it was recorded; the numbers have been measured again since (357 tests then, 364 now).
- **After submitting**, on the morning of 21 December, I had review agents judge it again the way the organisers describe, 5 to 8 minutes each, and Claude Code fixed what they found, each fix in its own commit, all before the deadline.

## Licence

MIT.
