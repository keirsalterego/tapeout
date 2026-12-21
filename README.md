<p align="center"><img src="docs/banner.png" alt="tapeout: formula in, chip out, proof attached. One binary, zero dependencies, Linux, macOS and Windows; beside it, the full adder tapeout drew in the terminal, with DRC, LVS and the factory test all passing." width="100%"></p>

<p align="center"><a href="https://youtu.be/viHqRptGBK4"><b>▶ Watch the 2-minute launch video</b></a><br><sub>recorded at v0.1.1; the numbers below are newer</sub></p>

# tapeout

[![ci](https://github.com/keirsalterego/tapeout/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/keirsalterego/tapeout/actions/workflows/ci.yml?query=branch%3Amain) [![mutants](https://github.com/keirsalterego/tapeout/actions/workflows/mutants.yml/badge.svg?branch=main)](https://github.com/keirsalterego/tapeout/actions/workflows/mutants.yml?query=branch%3Amain)

*Code Olympics Winter 2026, Precision lane.*

Type a logic formula. Get a chip layout drawn in your terminal, a machine-checked proof that the wiring computes your formula, and the smallest factory test that catches every stuck wire. Then plant a fault with `--break` and watch the checks catch it.

Every proof is by exhaustion: every input row and every smaller test set, which is why a design has at most 4 inputs and 15 gates. One Rust binary, zero dependencies (test: `no_dependencies_in_manifest`). [The book](https://keir.is-a.dev/tapeout/) walks through each stage with its code.

**364 tests · 98.9% of lines covered · 1,314 of 1,315 mutants caught, 0 missed · 10 million fuzzed inputs without a panic.** Coverage and mutation scores come from CI runs anyone can open ([Evidence](#evidence)).

![tapeout drawing a full adder, catching two swapped wires that only LVS can see, passing its self-checks, then failing them on a build whose LVS was blinded on purpose](docs/demo.gif)

Every edge case I handle is a row under [Try to break it](#try-to-break-it), what I don't handle is under [Known limits](#known-limits), and every claim names its test. The suite fails if a named test doesn't exist or a command below stops exiting as its comment says (tests: `readme_claims_name_real_tests`, `claim_bullets_name_tests`, `readme_examples_run`).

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

The binary and `tapeout verify` need nothing installed. `cargo test` needs Rust 1.87 or newer ([rustup.rs](https://rustup.rs)) and takes about 6 s after the build. On Windows: `curl.exe -fsSLo tapeout.exe https://github.com/keirsalterego/tapeout/releases/latest/download/tapeout-Windows-x86_64.exe`, then `.\tapeout.exe "(a&b)|~c"`.

tapeout runs the steps a chip goes through before it's made: synthesis, placement, routing, then three checks. Its checkers work every connection out again from the drawn metal alone (test: `extracted_netlist_equals_the_netlist_laid_out`).

| Check | In plain words |
|---|---|
| DRC | wiring rules: no shorts, no breaks, no wire through a cell |
| LVS | the drawn chip computes your formula, pin by pin and row by row |
| ATPG | the factory test: the fewest inputs that catch every stuck wire that can change an output, proved minimal; the rest are listed as redundant (test: `redundancy_reported`) |

Limits: 4 inputs, 15 gates, 256 bytes, names up to 8 characters, nesting 32 deep (tests: `rejects_five_inputs`, `gate_limit_is_fifteen`, `len_256_accepted_257_rejected`, `ident_9_chars_rejected`, `rejects_too_deep`).

## What it prints

The full adder from the quick start, with `--no-color`: `s` is the sum of a+b+c and `co` the carry.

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

The picture is drawn tile for tile from the grid the checkers read (test: `render_matches_grid`). The `tests` line is the factory test: six input rows, read as a b c (test: `truth_tables_match_extracted`).

`--break swap` crosses two wires before routing. The router draws legal wires to the wrong pins, so DRC passes and only LVS can catch it:

```text
planted: nets a and c swapped at cell 0 (ND2) pin A and cell 1 (ND2) pin B
DRC   pass     wiring rules: 0 violations
LVS   FAIL     structural: cell 0 (ND2) pin A: expected net a, found net c
               (functional: output out is 0 at a=1 b=0 c=0, should be 1)
ATPG  not run  the layout failed LVS
caught: the planted swap was found by LVS (structural and functional)
```

(tests: `hero_break_blocks_word_for_word`, `break_swap_falls_back_to_one_gate`)

## How it is tested

| Level | What is tested | How | Test |
|---|---|---|---|
| The chip | every stuck wire in your layout | exhaustive fault simulation, then the exact minimum test set, checked against every smaller set | `minimum_cross_check` |
| The checker | DRC and LVS themselves | every single-wire or via edit must be caught by DRC or proven harmless by a second extractor, and every swap of two pins' wires before routing must be caught by LVS: 0 missed | `sweep_breakdown_has_no_misses`, `relabel_sweep_is_always_caught`, `prop_every_planted_fault_caught` |
| tapeout | its own code | property tests on random designs, every formula up to 2 operators against a truth table worked out without the parser, fuzzing, and mutation testing in CI | `prop_atpg_sound_and_minimal`, `all_exprs_up_to_2_ops`, `fuzz_mutated_valid_exprs` |

A self-check you have only seen pass proves little, so each checker has a Cargo feature that switches it off, and `tapeout verify` must catch each one. No release is built with one (test: `release_builds_no_feature`), and CI runs each.

| Build with | What it switches off | The attack that catches it | Test |
|---|---|---|---|
| `blind-lvs` | LVS's structural half, the pin-by-pin comparison | swapping two pins' wires before routing | `verify_catches_a_blind_lvs` |
| `blind-rows` | LVS's functional half, the truth-table check | signing the chip off against the formula's complement | `verify_catches_a_blind_lvs_rows_half` |
| `blind-drc` | DRC | single edits to the metal that only LVS then catches | `verify_catches_a_blind_drc` |

## Try to break it

Every row below is a test. A user error exits 1 and says how to fix the input; a parse error points at its column with a caret. If anything ever panics, tapeout prints a bug report and exits 2, not a backtrace (tests: `fuzz_run_never_panics`, `fuzz_soak`, `a_panic_prints_the_bug_block_and_exits_2`).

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
| right-to-left override, zero-width space, combining marks, Hebrew or Arabic letters | named by code point; the echo shows them as `?`, so nothing reorders the line or moves the caret | `invisible_chars_escaped_in_error_echo`, `quote_char_follows_its_rule`, `printable_keeps_only_printable_ascii` |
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
| an input or output named `n3` | refused: `n0`, `n1`, ... name the chip's internal wires | `notation_hints` |
| `--break` or `--seed` twice; `verify +5` | refused: one fault per run, one seed per run; a count is plain digits, a seed digits or 0x hex | `break_unknown_kind_usage`, `every_user_error_has_hint` |
| a constant that doesn't fold, `a \| ~a`, `a & ~a` | refused like `a \| 1` and `a & 0`: the command line reads the truth table before building | `logic_constants_and_wires_refused_like_folded_ones`, `refuse_trivial_is_exactly_the_trivial_tables` |
| `a & a`, `a \| a&b` | refused like `a & 1`: the output always equals input a | `refuse_trivial_by_truth_table`, `refuse_trivial_agrees_with_synth_on_folds` |
| **The environment** | | |
| a closed pipe, `\| head -1` | exit 0, quietly | `broken_pipe_no_panic` |
| stdout on a full disk (`> /dev/full`) | exit 1 with the OS's reason | `stdout_full_errors_cleanly` |
| stderr on a full disk | still exits 1, no panic | `stderr_full_still_exits_1` |
| `NO_COLOR=1`, a pipe, `TERM=dumb` | no colour codes | `color_enabled_truth_table`, `piped_output_has_no_color` |
| **The one DRC can't see** | | |
| `--break swap` | DRC passes, both halves of LVS catch it (output above) | `break_verdict_lines` |
| a fault with nowhere to go: `~a --break swap`, `~a --break short`, `~(a&a) --break open` | refused, exit 1: nothing to swap, short or cut; with a hint | `break_no_site_exit_1`, `no_site_is_a_clean_error` |

## Known limits

- No gate sharing: `~a&b | ~a&c` builds the inverter of `a` twice, and the full adder builds `a^b` twice (test: `no_gate_sharing`).
- The truth-table refusal is the command line's; the library still builds `a | ~a`, with a note, so ATPG's redundant faults get tested (tests: `rejects_constant`, `constant_output_note`, `wire_by_logic_note`).
- Single stuck-at faults only, not bridges or delays; the test set is minimal for this netlist, not for every circuit with the same formula (test: `fanout_branches_listed`).
- Every wire gets private tracks, so dies are large: up to 141 tiles wide, or 65 tall with 15 outputs, more than an 80 × 40 terminal. The designs on this page fit (test: `showcase_fits_80x40`).
- Two wire ends of different nets can sit side by side (`●●`) without connecting: the checkers read connections, not adjacency (test: `half_links_and_wrong_way_bits_never_connect`).
- A closed stdout (`>&-`) behaves like `> /dev/null`, because Rust reopens closed standard streams before `main` runs (test: `closed_stdout_behaves_like_dev_null`).

Cells are black boxes: a `ND2` is assumed to be a NAND, and nothing below the gate level is checked.

## Evidence

Every count below comes from a fixed seed, so its command prints the same number on any machine.

- **Tests:** 364 with `cargo test`, run by CI on Linux, macOS and Windows and on Rust 1.87 for every push.
- **Coverage:** 98.9% of lines, 98.8% of regions, from [CI's coverage job at `bc82c24`](https://github.com/keirsalterego/tapeout/actions/runs/50794812206), which fails below 97%: `cargo llvm-cov --summary-only`.
- **Mutation testing:** on every push that changes the code, CI runs cargo-mutants in 16 shards and fails if any mutant survives. [The run at `bc82c24`](https://github.com/keirsalterego/tapeout/actions/runs/50794812171): 1,390 mutants, 75 that don't compile, and of the 1,315 that do, 1,314 caught, 0 missed and 1 timed out. The timeout is `src/oracle.rs:97`, where `!=` → `==` makes `find` loop forever, so the suite never finishes. Each shard's mutants and their outcomes are attached to the run.
- **The corruption sweep:** 5,615 single edits on 8 layouts, every one caught by DRC or proven harmless by a second extractor written separately, 0 missed (`cargo test sweep_breakdown -- --nocapture`); CI's larger run makes 377,877 edits on 200 layouts, 0 missed.
- **LVS's own sweep:** 15,404 pin swaps on 184 designs, 0 missed (`cargo test relabel_sweep_is_always_caught -- --nocapture`).
- **verify:** 10,000 random designs, then 36,011 edits to 20 of their layouts, in about 4 s: `tapeout verify`.
- **Every small formula:** all 2,565 with at most 2 operators and all 14,133 with at most 3 pass or are clean user errors (`cargo test --release --test oracles -- --include-ignored --nocapture`).
- **Fuzzing:** 10 million inputs, 0 panics: `TAPEOUT_CASES=5000000 cargo test --release --test properties fuzz_soak -- --ignored --nocapture`.
- **Same output on every OS:** byte-identical on Linux, macOS and Windows (test: `snapshots_match`).

## How it works

One module per stage, each a function from the last stage's output to its own:

- **parse**: a hand-written recursive-descent parser that refuses 257 bytes unread and stops at 33 levels of nesting (tests: `rejects_too_deep`, `deep_unary_chain`).
- **synth**: folds constants, then maps the formula onto NAND, NOR, XOR and inverter cells with a dynamic program over both polarities, because CMOS gates invert (test: `dp_gate_counts`).
- **place**: a column per logic depth, each column ordered by where its outputs go (tests: `hero_placement_by_hand`, `every_column_follows_its_sinks`).
- **route**: a channel router where every wire gets private tracks, so routing can't fail (tests: `tracks_are_private`, `prop_always_routes_and_passes`).
- **extract**: rediscovers every connection from the drawn metal alone (test: `grid_has_no_net_ids`).
- **drc** checks six wiring rules (test: `sweep_breakdown_has_no_misses`); **lvs** rebuilds the netlist from the metal and compares it with the formula, structurally and on every row (tests: `extracted_netlist_equals_the_netlist_laid_out`, `lvs_two_outputs`).
- **atpg**: simulates every stuck-at fault on all 16 rows at once, then finds the smallest set of rows that catches them all (tests: `prop_fault_sim_matches_literal_injection`, `minimum_cross_check`).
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

4,067 lines of code in `src/` outside tests, without blank or comment lines: `for f in src/*.rs src/parse/*.rs; do case "$f" in */tests.rs) ;; *) sed '/^#\[cfg(test)\]/,$d' "$f";; esac; done | grep -cvE '^\s*(//|$)'`.

## Design decisions

- **No dependencies:** nothing to download; I wrote the parser, the design generator and its random numbers myself.
- **No net names in the grid:** a router bug can't hide in the router's bookkeeping, because the checkers rebuild every connection from the metal.
- **Proof by exhaustion:** 4 inputs make 16 rows, so LVS checks every row and the minimum factory test tries all 2^16 subsets of rows instead of a heuristic; 5 inputs would make 2^32. 15 gates keep every fault list in one 128-bit word and the factory test's verdict within 80 columns.
- **A second method behind each checker:** union-find against flood-fill extraction, a scalar fault simulator against the bit-parallel one, a brute-force subset search against the cover table, and textbook results (tests: `nand2_textbook`, `atpg_textbook_and_or`).

Production tools do these steps at full scale: [OpenROAD](https://theopenroadproject.org), [LibreLane](https://github.com/librelane/librelane) (behind [Tiny Tapeout](https://tinytapeout.com)), [Qflow](https://opencircuitdesign.com/qflow/), and ATPG tools such as [Atalanta](https://github.com/hsluoyz/Atalanta). tapeout is a miniature of the whole path, small enough that every proof is exhaustive, and replaces none of them.

## Platform notes

| Shell | Quote the formula with | Example |
|---|---|---|
| bash, zsh | single quotes (`!` breaks inside double quotes in bash) | `./tapeout '(a&b)\|~c'` |
| PowerShell | single quotes | `.\tapeout.exe '(a&b)\|~c'` |
| cmd | double quotes (`^` is cmd's escape character) | `.\tapeout.exe "(a&b)\|~c"` |

If quotes reach tapeout itself (cmd keeps single quotes), the error says so (test: `notation_hints`). Colour turns off for a pipe, `NO_COLOR`, `TERM=dumb` and `--no-color`. A binary downloaded with a browser on macOS may need `xattr -d com.apple.quarantine tapeout`; on Linux on ARM, build from source.

## Licence

MIT.
