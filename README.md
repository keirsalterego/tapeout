# tapeout

**Formula in, chip out, proof attached.**

*Code Olympics Winter 2026 · Precision lane. Run it: the box below. Test it: `cargo test`. Why Precision: a chip can't be patched after it's made, so chip design checks every layout twice, against its wiring rules and against its schematic. tapeout does both, then checks the checkers.*

Type a logic formula. Get a chip layout, a machine-checked proof that the wiring computes your formula, and the smallest factory test that catches every stuck wire that can change the answer.

Every proof here is by exhaustion: at most 16 input rows, and every smaller test set tried. That's why the limits are 4 inputs and 8 gates. Then try to break it: every check that says pass has already been attacked.

One Rust binary, zero dependencies (test: `no_dependencies_in_manifest`). Named after the last step of chip design; tapeout stops at a checked layout on a grid, not at a file a factory could use.

![tapeout drawing a full adder, catching a planted short, and running its self-checks](docs/demo.gif)

**Every claim on this page about what tapeout does ends in a test name, and a test fails if that name doesn't exist. Every `tapeout` command in this page's shell blocks is run by the suite, with the exit code its comment gives; `verify` runs in its own test instead, on 3 designs; the default 10,000 takes 1 to 3 s and is timed under Evidence.** (tests: `readme_claims_name_real_tests`, `claim_bullets_name_tests`, `readme_examples_run`, `verify_small_n`)

### The judge's 2-minute path

```sh
git clone https://github.com/keirsalterego/tapeout && cd tapeout
curl -fsSLo tapeout https://github.com/keirsalterego/tapeout/releases/latest/download/tapeout-$(uname -s)-$(uname -m) && chmod +x tapeout
./tapeout '(a&b)|~c'                  # a chip, its proof and its factory test
./tapeout '(a&b)|~c' --break swap     # plant a wiring bug; only LVS can catch it
./tapeout verify                      # self-check 10,000 random chips, no Rust needed
cargo test                            # every default test: ~10 s to build, then 1 to 2 s (Rust 1.87+)
# now try to break it:
./tapeout ''                          # exit 1: expected operand at column 1
./tapeout 'a&b&c&d&e'                 # exit 1: 5 inputs; the limit is 4
./tapeout "‘a&b’"                     # exit 1: typographic quote; type a plain '
./tapeout -a                          # exit 1: unknown option; for NOT write ~a
./tapeout '(a & b'                    # exit 1: expected ')' at column 7
./tapeout '1'                         # exit 1: constant output, nothing to fabricate
```

**Why this is hard.** Before a chip is manufactured it goes through these same steps: synthesis, placement, routing, design-rule checks (DRC), layout-versus-schematic (LVS) and test generation. tapeout runs all of them on your formula. The router writes only geometry, so the layout is re-checked from its routed metal, and the netlist against your formula on every input row, in one binary with no dependencies (tests: `grid_has_no_net_ids`, `extracted_netlist_equals_the_netlist_laid_out`).

### Try it in 30 seconds (no Rust needed)

- **macOS or Linux:** the `curl` line above, then `./tapeout 's = a^b^c; co = a&b | c&(a^b)'`. That's a full adder: it adds the bits a+b+c, with `s` the sum and `co` the carry. `a^b` is built twice, because each output is synthesised separately (see Known limits; test: `no_gate_sharing`). The suite checks it: the layout, re-read from its metal, adds. Row 111 gives co=1 s=1, binary 11, which is 3. (test: `truth_tables_match_extracted`)
- **Windows (PowerShell or cmd):** `curl.exe -fsSLo tapeout.exe https://github.com/keirsalterego/tapeout/releases/latest/download/tapeout-Windows-x86_64.exe`, then `.\tapeout.exe "(a&b)|~c"`. Run it from a terminal; double-clicking a console app only flashes a window.
- **Tests:** `./tapeout verify` (1 to 3 s) or `cargo test`. `cargo test` runs the whole suite in 1 to 2 s once built (the count is under Evidence); cargo also reports 3 ignored, the larger runs of the same checks, which CI runs on every push: `TAPEOUT_CASES=10000 cargo test --release -- --include-ignored`. `cargo test` needs Rust 1.87 or newer (a one-command install at [rustup.rs](https://rustup.rs)); the binary and `tapeout verify` need nothing.

Limits: 4 inputs, 8 gates, 256 bytes, names of up to 8 characters, nesting up to 32 deep (tests: `rejects_five_inputs`, `dp_gate_counts`, `len_256_accepted_257_rejected`, `ident_9_chars_rejected`, `rejects_too_deep`). See [Why the limits](#why-the-limits).

| Check | In plain words |
|---|---|
| DRC | wiring rules: no shorts, no breaks, no wire through a cell |
| LVS | the drawn chip computes your formula, pin by pin and row by row |
| ATPG | the factory test: the fewest inputs that catch every stuck wire that can change an output (a stuck-at fault), proved minimal; the rest are listed as redundant (test: `redundancy_reported`) |

### Tested three levels deep

| Level | What is tested | How | Test |
|---|---|---|---|
| The chip | every stuck wire in your layout | exhaustive fault simulation, then the exact minimum test set, checked against every smaller set | `minimum_cross_check` |
| The checker | DRC and LVS themselves | every single wire and via edit near the metal is caught or proved harmless by a second, independent extractor, on 8 layouts in every `cargo test`, 200 in CI and 20 in each `tapeout verify`; on 179 designs, every swap of two pins' wires is caught; `--break` shows one live, and on random designs every kind with a place to plant is caught (a kind with none is refused, with a hint) | `sweep_breakdown_has_no_misses`, `relabel_sweep_is_always_caught`, `prop_every_planted_fault_caught` |
| tapeout | its own code | property tests on random designs, every formula up to 2 operators checked against a truth table worked out without the parser, fuzzing, and mutation testing (98.2% of the 1,266 code changes that compile caught, at `304a088`; each survivor explained under Evidence) | `prop_atpg_sound_and_minimal`, `all_exprs_up_to_2_ops`, `fuzz_mutated_valid_exprs` |

**Why not test every input?** Here you could: 8 rows for the formula above. A production chip can have 2^100 rows, so the factory needs the fewest that still catch every stuck wire. Try `./tapeout 'eq = ~(a1^b1) & ~(a0^b0)'` (are two 2-bit numbers equal?): 4 of its 16 inputs suffice, and no 3 do. (test: `atpg_minimum_sizes`)

---

## What it prints

The full adder, with `--no-color`:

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

Each tile shows exactly its own metal: `─` is the lower wire layer, `│` the upper one, `┼` the two crossing without touching, `●` a via joining them. Cells are shaded blocks with their name (`XR2` is an XOR, `ND2` a NAND). The picture is drawn from the same grid the checkers read, tile for tile (test: `render_matches_grid`). The `tests` line is the factory test: six input rows, here read left to right as a b c.

And a planted fault, `--break swap`, which swaps the two inputs of one NAND before routing. The router draws perfectly legal wires to the wrong pins, so DRC passes; only LVS, which compares the drawing with the formula, can catch it. Under the die, marked with an `X`, it prints:

```text
planted: nets a and b swapped on cell 0 (ND2) pins A and B at x=7 y=5
DRC   pass     wiring rules: 0 violations
LVS   FAIL     structural: cell 0 (ND2) pin A: expected net a, found net b
               (functional check passes: NAND is symmetric)
ATPG  not run  the layout failed LVS
caught: the planted swap was found by LVS (structural)
```

The functional check alone would have passed it: a NAND gives the same answer with its inputs swapped. The structural check, pin by pin, doesn't. (test: `hero_break_blocks_word_for_word`)

## Why the limits

At most 4 inputs keep every proof exhaustive: 2^4 = 16 rows, so LVS checks every row of every output, and the minimum factory test is found by trying every subset of rows (2^16 of them) rather than by a heuristic. Above 4 inputs that search stops being instant. The 8-gate limit keeps every fault list within one 64-bit word (56 faults at most) and every die small enough to draw in a terminal. The 256-byte limit is far above what 4 inputs and 8 gates need with short names (8 one-gate outputs with 8-character names come to 239 bytes, so write those without spaces), and it turns away a 30 KB argument before reading a character. (tests: `rejects_five_inputs`, `huge_arg`, `len_256_accepted_257_rejected`, `eight_outputs_with_long_names_fit`)

## How it works

One module per stage, each a function from the last stage's output to its own:

- **parse** reads the formula with a hand-written recursive-descent parser. A formula over 256 bytes is turned away before a character is read, and the parser counts nesting and stops at 33 levels, so no formula can overflow the stack (tests: `rejects_too_deep`, `deep_unary_chain`).
- **synth** folds constants, then maps the formula onto NAND, NOR, XOR and inverter cells with a dynamic program that tracks the cost of each node in both polarities, because CMOS gates invert: NAND and NOR take four transistors each, AND and OR six (test: `dp_gate_counts`).
- **place** puts each gate in a column by its logic depth and orders each column by where its outputs go (tests: `hero_placement_by_hand`, `every_column_follows_its_sinks`).
- **route** is a channel router where every wire gets its own private tracks, so routing can't fail: no search, no rip-up. The cost is area (tests: `tracks_are_private`, `prop_always_routes_and_passes`).
- **extract** rediscovers every connection from the drawn metal alone: the grid stores no net names, so the checkers never trust the router (test: `grid_has_no_net_ids`).
- **drc** checks six wiring rules, and the sweep makes each of them fire (test: `sweep_breakdown_has_no_misses`); **lvs** rebuilds the netlist from the metal and compares it with the formula, structurally and on every row (tests: `extracted_netlist_equals_the_netlist_laid_out`, `lvs_two_outputs`).
- **atpg** simulates every single stuck-at fault on every row at once (all 16 rows in one 16-bit word), then finds the smallest set of rows that catches them all (tests: `prop_fault_sim_matches_literal_injection`, `minimum_cross_check`).
- **render** draws the die; **plant** (`--break`) damages it on purpose; **sweep** and **verify** attack the checkers (tests: `snapshots_match`, `prop_every_planted_fault_caught`, `verify_small_n`).

| Stage | File | Code lines | Contract |
|---|---|---|---|
| parse | `src/parse.rs`, `src/parse/hints.rs` | 548 | formula text → named outputs, or an error with a column and a hint |
| synth | `src/synth.rs` | 253 | design → netlist of INV, ND2, NR2, XR2 gates; `simulate` |
| place | `src/place.rs` | 193 | netlist → cells and pins on a grid |
| route | `src/route.rs` | 216 | placement → two-layer metal, with no net names stored |
| extract | `src/extract.rs` | 89 | metal → connected components and the pins on each |
| drc | `src/drc.rs` | 244 | metal + pins → wiring-rule violations |
| lvs | `src/lvs.rs` | 156 | metal + pins → the netlist drawn, checked against the formula |
| atpg | `src/atpg.rs` | 166 | netlist → fault list, detection sets, minimum test set |
| render | `src/render.rs` | 245 | report → the drawing and the lines under it |
| plant | `src/plant.rs` | 220 | `--break`: a planted fault and which check caught it |
| corrupt, sweep | `src/corrupt.rs`, `src/oracle.rs`, `src/sweep.rs` | 351 | the edit injector, the union-find oracle, the corruption sweep |
| verify | `src/verify.rs`, `src/generate.rs`, `src/rng.rs` | 436 | `tapeout verify`: random designs and the self-checks, inside the binary |
| CLI | `src/main.rs`, `src/error.rs` | 762 | arguments, errors, exit codes, output plumbing |
| pipeline | `src/lib.rs` | 114 | formula → report: the stages above in order, and the checks between them |

3,993 lines of code in `src/` outside tests: each file up to where its tests start at `#[cfg(test)]`, without blank or comment lines (`for f in src/*.rs src/parse/*.rs; do sed '/^#\[cfg(test)\]/,$d' "$f"; done | grep -cvE '^\s*(//|$)'`); with tests and comments, the code is mostly explanation: every stage's module opens with what the stage does in chip terms. The [book](docs/book/src/SUMMARY.md) walks through each stage in more detail.

## Try to break it

Every row below is a test. Every user error exits 1 with a hint saying how to fix the input (bare `tapeout` prints the usage instead, which already says what to type), and a parse error also points at its column with a caret, except the four about the formula as a whole: too long, nested too deep, too many inputs, and an input named `out` while the output has no name; nothing a user types makes tapeout panic, and a panic anywhere would print a bug report and exit 2, never a Rust backtrace (test: `a_panic_prints_the_bug_block_and_exits_2`, which makes a debug build panic on purpose).

| Attack | What happens | Test |
|---|---|---|
| **Empty** | | |
| no arguments | the usage, exit 1 | `no_args_usage_exit_1` |
| flags but no formula, `tapeout --break short` | no formula given, the usage and a hint | `every_user_error_has_hint` |
| stdin piped in | never read; the usage, at once | `piped_stdin_is_ignored` |
| `''`, `'   '` | expected operand at column 1 / 4 | `rejects_empty` |
| a constant, `'1'` or `'a & 0'` | constant output: nothing to fabricate; the error says what it folded to | `constant_exit_1`, `every_user_error_has_hint` |
| a wire, `'~~a'`, `'a&1'` | it simplifies to just input a | `wire_hint_matches_input` |
| unquoted shell, `tapeout a&b` | the shell ate `&b`; the hint says to quote | `bare_wire_hints_quoting` |
| **Malformed** | | |
| unicode, emoji, `é` | named, with its code point and the caret under it | `caret_aligns_after_tab_and_wide_char` |
| a Cyrillic `а`, which looks exactly like `a` | named with its code point, `'а' (U+0430)`, so it can't pass for an `a` | `notation_hints`, `quote_char_follows_its_rule` |
| smart quotes, non-breaking space | named, with a copy-paste hint | `nbsp_and_smart_quotes_clear_error` |
| right-to-left override, zero-width space, combining accent, Hangul filler | named by code point; shown as `?` in the echo, so nothing reorders the line or moves the caret | `invisible_chars_escaped_in_error_echo` |
| control characters, ANSI escapes | shown as `?`; no escape reaches the terminal | `control_chars_escaped_in_error_echo` |
| a 100 KB `--break`, `--seed` or count value | echoed cut to 40 characters and `...`, one line | `echoed_cuts_long_values` |
| uppercase, `+`, `*`, `'`, `-` | a hint for each notation | `notation_hints` |
| `&&`, `\|\|`, `==`, `!=` | a hint naming the operator to use | `notation_hints` |
| `not a`, `a and b`, `¬a`, `a ∧ b`, `a -> b`, `a <-> b` | a hint with the symbol, or the formula, to write instead | `notation_hints` |
| `a & 10`, `a ^ 0x1` | the constants are the single digits 0 and 1 | `notation_hints` |
| `y=a&b z=a\|b`, a missing `;` | separate outputs with `;` | `notation_hints` |
| non-UTF-8 argument | argument 1 is not valid UTF-8 | `non_utf8_arg_exit_1` |
| unknown flag, `-a` | the usage and a hint; for NOT write `~a` | `unknown_flag_usage`, `dash_a_hints_not` |
| **Huge** | | |
| 30,000 bytes | formula is 30000 bytes; the limit is 256 | `huge_arg` |
| 257 bytes; 128 `é` (256 bytes) | refused as too long; passes the length check, because the limit counts bytes, then refused at column 1, since `é` isn't a name character | `len_256_accepted_257_rejected`, `len_counts_bytes_not_chars` |
| 33 nested `(`, 255 `~` | nesting deeper than 32, no stack overflow (Windows too) | `rejects_too_deep`, `deep_unary_chain` |
| 5 inputs; 13 gates | the limit is 4; too large: 13 gates (max 8) | `rejects_five_inputs`, `dp_gate_counts` |
| **Ambiguous** | | |
| `a \| b & c` | `a \| (b & c)`: `~` binds tightest, then `&`, `^`, `\|` | `parses_precedence` |
| `tapeout verify` vs `tapeout -- verify` | the command vs. the formula `verify` | `verify_word_after_double_dash_is_expression` |
| `y = a = b`, a repeated output name | refused, with the column of the second `=` or name | `grammar_edge_cases`, `duplicate_output_rejected` |
| `a & false`, `y = true \| a` | refused: the constants are 0 and 1, and the hint names the digit | `notation_hints` |
| an input or output named `n3` | refused: `n0`, `n1`, ... name the chip's internal wires, and one label must mean one wire | `notation_hints` |
| `--break` or `--seed` twice; `verify +5` | refused: plant one fault per run; one seed per run; a count is plain digits, and a seed is digits or 0x hex | `break_unknown_kind_usage`, `every_user_error_has_hint` |
| a constant that doesn't fold, `a \| ~a` | built, with a note that the output is always 1 (only folding refuses a constant; see Known limits) | `rejects_constant`, `constant_output_note` |
| `a & a`, `a \| a&b` | built, with a note that the output always equals input a | `wire_by_logic_note` |
| **The environment** | | |
| a closed pipe, `\| head -1` | exit 0, quietly | `broken_pipe_no_panic` |
| stdout on a full disk (`> /dev/full`) | exit 1 with the OS's reason, and a hint to check where the output goes | `stdout_full_errors_cleanly` |
| stderr on a full disk | still exits 1, no panic | `stderr_full_still_exits_1` |
| `NO_COLOR=1`, a pipe, `TERM=dumb` | no colour codes | `color_enabled_truth_table`, `piped_output_has_no_color` |
| **The one that needs both checks** | | |
| `--break swap` | DRC passes, LVS catches it (output above) | `break_verdict_lines` |

## Evidence

Measured at commit `f31efbd` on my laptop (Linux, x86-64, 16 threads), each with the command that reproduces it, except the mutation score, which is one 40-minute run at `304a088`. On the older laptop I started on, every time below is about twice as long.

- **Tests:** 338 in the default run, 1.1 s after the build: 240 unit tests, 51 CLI tests that run the binary, 12 property and fuzz tests, 9 oracle tests, 1 snapshot test, 5 tests of this README and the manifest, and 20 doc tests: `cargo test`.
- **Coverage:** 98.9% of lines, 98.8% of regions: `cargo llvm-cov --summary-only` (after `cargo install cargo-llvm-cov` and `rustup component add llvm-tools-preview`). CI fails below 97%.
- **Mutation testing:** cargo-mutants made 1,333 small changes to the code at commit `304a088`, and the tests caught 1,243 of the 1,266 that compile: 98.2% (3 of them by hanging in a loop, which counts as caught). I checked each of the 23 survivors by hand, and none can change what tapeout does: 11 swap `|` and `^` on bits that never overlap, 6 sit behind a guard that already rules their case out, 4 change arithmetic whose result is only compared, in a way that keeps every comparison's order, and 2 add a pair of a thing with itself, which a later step skips. About 40 minutes, after `cargo install cargo-mutants`: `TAPEOUT_CASES=100 cargo mutants -j2 --timeout 120`.
- **The corruption sweep:** 5,615 single edits on 8 layouts (the six examples, `~(a&b)` and a half adder): 61 caught as SHORT, 766 OPEN, 770 OBSTRUCTION, 198 BOUNDS, 1,861 DANGLING, 1,653 VIA, 306 proven harmless by the union-find extractor, 0 missed (`cargo test sweep_breakdown -- --nocapture`). CI's tier 2: 201,175 edits on 200 layouts, 0 missed (`TAPEOUT_CASES=10000 cargo test --release --test properties sweep_many_layouts -- --include-ignored --nocapture`).
- **LVS's own sweep:** an edit to the metal that gets past DRC can't change what LVS sees, so the sweep above never reaches LVS. This one lies to the router instead: every pair of sink pins (cell inputs and die outputs) with different nets swaps labels before routing. 6,149 swaps on 179 designs: 3,322 caught by LVS, 2,827 by DRC (571 SHORT, 459 OPEN, 1,797 OBSTRUCTION), 0 missed (`cargo test relabel_sweep_is_always_caught -- --nocapture`).
- **verify:** `tapeout verify` checks 10,000 random designs and 20,220 edits in 1.2 s with the static release binary (0.8 s built from source with `cargo build --release`): `tapeout verify`.
- **Every small formula:** all 2,565 formulas with at most 2 operators over `a, b, c, 0, 1` pass or are clean user errors; all 14,133 with at most 3 operators over `a, b, c` were run, 14,127 pass and exactly the 6 bare wires are refused: `cargo test --release --test oracles -- --include-ignored`.
- **Routing can't fail:** every one of the 434 designs the property tests build (the regression file, with 1 to 8 outputs, then the generated cases) routes and passes, in 113 die sizes, from 11×6 up to 78 tiles wide (78×20) and 37 tiles tall (17×37): `cargo test --test properties prop_always -- --nocapture`.
- **Fuzzing:** 10,000 random and mutated inputs per default run, 0 panics (`fuzz_run_never_panics`, `fuzz_mutated_valid_exprs`). The soak: 10 million inputs (5 million random strings, 5 million generated formulas with 1 to 3 characters changed), 0 panics, 30 s in release: `TAPEOUT_CASES=5000000 cargo test --release --test properties fuzz_soak -- --ignored`.
- **Same output on every OS:** the showcase output is byte-identical on Linux, macOS and Windows (test: `snapshots_match`, run on all three in CI).

## What already exists

Production chips go through these steps in tools like [OpenROAD](https://theopenroadproject.org) and [LibreLane](https://github.com/librelane/librelane) (the flow behind [Tiny Tapeout](https://tinytapeout.com)), [Qflow](https://opencircuitdesign.com/qflow/), and the university suite [Alliance](https://github.com/lip6/alliance). ATPG tools such as [Atalanta](https://github.com/hsluoyz/Atalanta) and [Fault](https://fault.readthedocs.io/en/stable/) make the factory tests (exact minimum test sets are known work too: Flores, Neto and Marques-Silva gave an exact method in 2001, [doi:10.1145/502175.502186](https://doi.org/10.1145/502175.502186)), and [Logisim](https://cburch.com/logisim/) draws circuit diagrams from formulas. tapeout is a miniature of the whole path, from formula to checked layout to minimal test, in one dependency-free binary that draws the result in your terminal. It teaches and checks the same steps at a size where every proof is exhaustive. It replaces none of them.

## Build from source

```sh
cargo run --release -- '(a&b)|~c'
```

A cold build takes under 3 seconds; there is nothing to download. Built with Rust 1.98; CI also runs `cargo test` on 1.87, the oldest supported version.

## Platform notes

| Shell | Quote the formula with | Example |
|---|---|---|
| bash, zsh | single quotes (`!` breaks inside double quotes in bash) | `./tapeout '(a&b)\|~c'` |
| PowerShell | single quotes | `.\tapeout.exe '(a&b)\|~c'` |
| cmd | double quotes (`^` is cmd's escape character) | `.\tapeout.exe "(a&b)\|~c"` |

bash, zsh and PowerShell split an unquoted `;`, and zsh refuses an unquoted `*` with "no matches found". If quotes reach tapeout itself (cmd keeps single quotes), the error says so (test: `notation_hints`).

Colour turns off for a pipe or a file, with `NO_COLOR` set to anything but the empty string, with `TERM=dumb`, and with `--no-color` (tests: `color_enabled_truth_table`, `piped_output_has_no_color`). A binary downloaded with a browser on macOS may need `xattr -d com.apple.quarantine tapeout`. There is no Linux-on-ARM binary; build it from source (the `curl` line fails cleanly there, because of `-f`).

## Design decisions

Each stage's choice, with its reason, is under [How it works](#how-it-works), and what it costs is under [Known limits](#known-limits): std only, a grid that stores no net names, a mapper that tracks both polarities, a router that can't fail, and ATPG by exhaustion. The decision that ties them together:

- **The checkers are checked by something independent:** a union-find extractor written separately from the flood-fill one, a scalar fault simulator against the bit-parallel one, a brute-force subset search against the cover table, and textbook results: a 2-input NAND needs exactly 3 tests, an n-input AND or OR exactly n + 1 (tests: `nand2_textbook`, `atpg_textbook_and_or`).

## Known limits

- No gate sharing between or within outputs: `~a&b | ~a&c` builds the inverter of `a` twice, and the full adder builds `a^b` twice (test: `no_gate_sharing`).
- Only folding refuses a constant: `a & 0` folds to 0 and is refused, but `a & ~a` (always 0) and `a | ~a` (always 1) don't fold, so they're built, with a note that the output never changes. Likewise `a & a` is built, with a note that it always equals input a, while `a & 1` folds to a wire and is refused (tests: `rejects_constant`, `constant_output_note`, `wire_by_logic_note`, `wire_hint_matches_input`).
- Single stuck-at faults only, not bridges or delays. The minimal test set is minimal for this fault list (stuck at 0 and stuck at 1 on every net, and on every fan-out branch) on this netlist, not for the formula in general (test: `fanout_branches_listed`).
- Dies are larger than a search router's, because every wire gets private tracks. A deep random design can be up to 78 tiles wide, past 80 terminal columns, and an 8-output one 37 tiles tall (44 lines); the designs on this page all fit 80 × 40 (test: `showcase_fits_80x40`).
- Two wire ends of different nets can sit side by side in the picture (`●●`) without being connected: the checkers read connections, not adjacency (test: `half_links_and_wrong_way_bits_never_connect`).
- A closed stdout (`>&-`) behaves like `> /dev/null`: Rust's runtime reopens a closed standard stream on `/dev/null` before `main` runs, so there's no error to report (test: `closed_stdout_behaves_like_dev_null`).

**What a pass does not mean.** Cells are black boxes: a `ND2` is assumed to be a NAND, and nothing below the gate level is drawn or checked. The checks read the routed grid; the terminal picture is tied to that grid by `render_matches_grid`. The factory test is minimal for this netlist's stuck-at faults, not for every possible circuit that computes the same formula.

## How I used AI tools

I built tapeout with Claude Code (Anthropic's coding agent, running Claude Opus 5.5).

- **Before kickoff**, as the rules allow, I wrote the design and the test plan with its help: the pipeline, the limits, every error message and the test tables. No code was written before 18 December, 18:00 UTC.
- **In the two hours after kickoff**, Claude Code agents wrote the stages in parallel from that plan, each in its own git branch, and I reviewed and merged them. That's why the history shows the pipeline working about 90 minutes after kickoff. Every commit is timestamped inside the window.
- **After that**, the code and tests were written in a single session, and independent review agents acted as judges: a hostile tester, a fresh-clone reviewer and a code reviewer. Their findings were fixed, each in its own commit, and every finding about what tapeout does got a test (for example `invisible_chars_escaped_in_error_echo`); a finding about wording was fixed in the text it was about.
- The [book](docs/book/src/SUMMARY.md) in `docs/book/` was drafted by an agent from the code and checked against it; its code samples are included from `src/`, so they can't drift. The launch video's voice is AI-generated (Kokoro) and the video was composed with HyperFrames.

I can walk through every stage; the book is that walk-through.

## Licence

MIT. 3,993 lines of Rust outside tests, not counting comments and blank lines (the command is under How it works).
