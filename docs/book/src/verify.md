# Self-checks without Rust: verify

The claim tapeout makes is about its own checkers: that DRC and LVS really catch broken layouts, and that the factory test really is minimal. The test suite backs that claim, but running it needs Rust, and most of the people judging tapeout won't have Rust installed. A test log in the README asks them to trust me. So the strongest checks from the suite are also built into the binary:

```text
tapeout verify
```

It draws 10,000 random designs, puts every one through five checks, puts 20 of the layouts through a sixth, the corruption sweep and LVS's own relabel sweep, and prints one verdict. This chapter is about what those six checks are, how the designs are drawn, and why a run can be reproduced from two numbers.

The code is in `src/verify.rs`, with the design generator in `src/generate.rs`, as of commit `9c5f9d5`. Every output block below was pasted from a build of commit `48fd302`, which raised the gate limit to 15, except the `blind-lvs` one, which needs the switch added after it; that block is from the build its own test runs.

## What a run prints

```text
$ tapeout verify
verify  10000 random designs from seed 0x5EED
  synthesis matches the formula      10000/10000
  routed, DRC clean                  10000/10000
  LVS structural and functional      10000/10000
  ATPG sound and minimal             10000/10000
  fault injection agrees with ATPG   10000/10000
  layout edits caught or harmless    36011/36011 on 20 layouts
  skipped as bad input               1118
    (685 constant, 370 just a wire, 63 too large)
verify: PASS  10000 designs · 36011 edits · seed 0x5EED · 2.5 s
```

That time is from `cargo build --release`, on the laptop the README's Evidence was measured on. The static musl binary on the release page takes about 4.2 s there. Everything else on the page is the same from either build, because nothing in the run depends on the clock except the number that reports it.

The skipped count's reasons sit on a line of their own, so at the largest count a run takes, 100,000, every line still fits 80 columns (`the_report_fits_80_columns_at_the_largest_count`).

The verdict is the last line, as it is for a chip: a reader who sees only the end of the output still sees PASS or FAIL. A count can be given, and a seed:

```text
$ tapeout verify 12 --seed 1
verify  12 random designs from seed 0x1
  synthesis matches the formula      12/12
  routed, DRC clean                  12/12
  LVS structural and functional      12/12
  ATPG sound and minimal             12/12
  fault injection agrees with ATPG   12/12
  layout edits caught or harmless    19623/19623 on 12 layouts
  skipped as bad input               2
    (2 constant, 0 just a wire, 0 too large)
verify: PASS  12 designs · 19623 edits · seed 0x1 · 0.5 s
```

## The six checks

Each accepted design goes through these in order, and the first failure stops the run:

1. **Synthesis matches the formula.** The gates compute the formula on every row of the formula's own inputs, every output.
2. **Routed, DRC clean.** The layout has no wiring-rule violation.
3. **LVS structural and functional.** The netlist rebuilt from the metal is the synthesised one, pin for pin, and computes the formula. Then the same chip signed off against the formula's complement, which it matches pin for pin and row for row gets wrong, must be refused (see the `blind-rows` switch below).
4. **ATPG sound and minimal.** The chosen rows catch every catchable stuck wire, and no set of one row fewer does.
5. **Fault injection agrees with ATPG.** Forcing each stuck wire in the scalar simulator, row by row, gives exactly the detection sets the bit-parallel simulator computed.
6. **Layout edits caught or harmless.** On 20 of the layouts, every corruption-sweep edit is caught by DRC or LVS, or proven harmless by the union-find referee, and every relabel-sweep swap of two pins' labels is caught.

The relabel half of check 6 came from a review. An edit to the metal that gets past DRC can't change what LVS sees (the sweep chapter shows why), so the corruption sweep alone never reaches LVS, and a `verify` with a broken LVS would still have said PASS. The H25 code review, an agent reading the code the way a judge would, found that gap; commit `1c3c391` added the relabel sweep, whose swaps only LVS can catch. With the structural half of LVS replaced by one that always passes, `verify` now fails on its first swept design. I first checked that by hand at `1c3c391`, by editing the code, because I didn't want a switch for turning a checker off in the binary judges download. The H31 fresh-clone review pointed out the cost: the one idea a judge wouldn't expect, a program that checks its own checkers, was the one thing nobody could see happen. So now there is a switch, but at compile time, where no release can reach it:

```rust,noplayground
{{#include ../../../src/lib.rs:blind}}
```

`lvs` drops a half's failure only when the feature for that half is on, and `drc` drops every violation under `blind-drc`. Build with one and run `verify`:

```console
$ cargo run --features blind-lvs --target-dir target/blind -- verify 20
verify  20 random designs from seed 0x5EED
failed: case 0 'c&b': layout edits caught or harmless
verify: FAIL
error: verify failed; the 'failed:' line above says where
  this is a bug in tapeout, not in anything you typed
  repro: tapeout verify 20 --seed 0x5EED   (tapeout 0.1.4 blind-lvs linux-x86_64)
  blind-lvs: this build's LVS skips its structural half on purpose
```

On `c&b`, a NAND and an inverter, the relabel sweep swaps 6 pairs of pins: DRC catches 3, the functional half catches 2, and the sixth, the NAND's two inputs crossed, leaves the answer right, so only the half I blinded could see it.

A switch like this must not be mistaken for the real thing, so the blind binary says what it is. Its `--version` and its repro line show `blind-lvs` where a real build shows a commit hash or `dev`, and the bug block's last line, which in a real build sends you to the issue tracker, says the bug was planted. The separate target directory keeps it from overwriting a real build in `target/debug` or `target/release`. What it doesn't change is the checker's own report: an `LVS pass` line in a blind build still says `pins + rows`, because a broken checker that claims more than it checked is exactly what `verify` is for.

`verify_catches_a_blind_lvs` runs that build and expects all of it, and CI runs it with the feature on: `cargo test --features blind-lvs --target-dir target/blind-lvs --test cli blind`. It also checks `--break swap`. On the running example, the swap it plants, `a` and `c` crossed, changes the answer, so the functional half catches it alone and the report says `LVS (functional)`. On `a^b` the only swap crosses the XOR's own two inputs, which no row can see; the blind build lets it through, and `--break` says so: `caught: NO, the planted swap passed every check`, exit 2. The H48 code review found that `--break`'s choice of swap read only the default build's message shape, so in a blind build it ranked swaps wrongly and skipped ones that passed; it now reads both shapes and treats a pass as a site. The rest of the suite isn't written for a blind build, and 30 of its tests fail in this one, each a check the planted bug breaks.

There are three switches now, one per checker, and each is caught by a different attack:

| Build with | What it switches off | `verify 20` fails at | What catches it |
|---|---|---|---|
| `blind-lvs` | LVS's structural half | case 0, check 6 | the relabel sweep: on `c&b`, the NAND's two inputs crossed |
| `blind-rows` | LVS's functional half | case 0, check 3 | the chip signed off against the formula's complement |
| `blind-drc` | DRC: it reports nothing | case 0, check 6 | the corruption sweep: on `c&b`, edits DRC must catch reach LVS instead |

The second row is the newest, and it closed a real gap. The H50 re-check asked what `verify` does with no functional check, and the answer was PASS. Every pin swap in the relabel sweep also breaks the structural half, which still ran; every metal edit DRC misses is one LVS can't see; and check 1 runs `functional` on synthesis's netlist, not on the one rebuilt from the metal. So nothing reached the functional half alone. Check 3 now attacks it directly: it signs off the same chip again, this time against the formula's complement, every output inverted. The drawing still matches the netlist pin for pin, so the structural half passes, and only the rows can say the chip computes something else. If `signoff` accepts it, check 3 fails. My first version built the complement instead, synthesised and laid out, and signed that off against the real formula; the H50c code review measured that it skipped 794 of the default 10,000 designs, because synthesis refuses a complement that is a bare wire (`y = ~b` inverted) or needs a ninth gate. Signing off the chip that's already built needs nothing new, so it runs on every design. It costs the second sign-off, about 0.15 s of `verify`'s time, which went from 0.85 s to 1.0 s for the default 10,000 designs. `verify_catches_a_blind_lvs_rows_half` builds the blind binary and expects the failure; with `blind-drc`, `verify_catches_a_blind_drc` expects case 0's. Both need their feature, so CI runs each, and 30 and 40 of the other tests fail in those builds. The third row had a limit until the H62 hostile review found it. A blind DRC was caught only when a swept edit got past LVS as well and changed which pins connect, and on some seeds no swept layout had one: with `blind-drc`, seeds 87 and 89 passed `verify 20`, and seeds 2, 54 and 172 passed the full 10,000-design run. The fix needed no new attack, only the rule from the sweep chapter: once DRC passes, a metal edit can't fail LVS. So an edit that only LVS caught is one DRC missed, and check 6 now fails on it. With `blind-drc`, `verify 20` and the full run now fail on every one of seeds 0 to 255, and the default build's edit counts are the same as before, since there DRC catches all of those edits itself. Two switches at once don't compile: a `compile_error!` stops the build and says why, since a binary named after one switch with two checkers off would lie about itself, and CI tries every pair.

Checks 2, 3 and 6 are the ones the earlier chapters built: `signoff` for DRC and LVS, and the two sweeps from two chapters back. Checks 1, 4 and 5 are new here, and they're all built the same way: the program's answer is checked by a second method that shares as little as possible with the first.

**Check 1** doesn't trust synthesis's own claim. It evaluates the parsed formula with `eval`, the parser's tree walker, and runs the netlist with `simulate`, synthesis's gate simulator, and compares the two on every row. It reads the rows over the formula's inputs, not the netlist's: in `a & 0 | b & c` the `a` folds away and the chip has no `a` pin, so `project_row` maps each row of the formula onto the chip's smaller set of pins. That's exactly the walk LVS's functional half makes, so check 1 calls it, `lvs::functional`, on synthesis's netlist instead of the one rebuilt from the metal: the same question, asked one stage earlier, with one copy of the code to get right. Since the H31 review, though, LVS sorts the gates into dependency order before it simulates them, because a drawing can list its cells in any order. Synthesis has to list every gate after the gates that drive it, since the simulator, ATPG and placement all rely on that, and the sort would hide a synthesis that broke the rule. So check 1 also asks whether sorting changes synthesis's list. The H35 code review found that gap: with synthesis's gates reversed, `verify` had passed. `each_check_can_fail` swaps the running example's two NANDs and expects check 1 to fail.

**Check 4** checks ATPG with a search that's deliberately plain:

```rust,noplayground
{{#include ../../../src/verify.rs:sound_and_minimal}}
```

The code counts the checks from 0, so its comments call this one check 3, and the next two 4 and 5. ATPG finds its minimum test set with a table that has one entry per set of rows, filled in one pass, as the factory-test chapter showed. Here I check that answer by brute force over the subsets of one size, the plainest method that's still exact. With at most 4 inputs a chip has at most 16 rows, so at most 2^16 subsets of rows, and checking them all is instant. It checks three things: every fault ATPG calls catchable is caught by the chosen rows, every fault it calls redundant is caught by no row at all, and no set of exactly one row fewer catches them all.

"Exactly one fewer" is enough, and the reason is a one-line argument. Adding rows to a set that catches every fault still catches every fault. So if some set of 2 rows caught everything on a chip where ATPG chose 4, adding any one row would give a set of 3 that also catches everything. If no set of 3 works, no smaller set can.

**Check 5** compares the two fault simulators. ATPG decides which rows catch which faults with the bit-parallel simulator, `simulate_rows`, which runs every row of the truth table at once, as the bits of one word, with at most one wire forced. That's fast and easy to get subtly wrong: one shift in the wrong direction and every detection set is off by one row. Check 5 recomputes every detection set the slow way, one fault and one row at a time, with `simulate_with_fault`, and the two must agree bit for bit. `--break stuck` uses the same slow simulator to show its FAIL rows, so check 5 is also what makes those rows trustworthy. Before any of that, check 5 makes sure ATPG listed the right faults: it builds the list itself, every net's stem and every pin of a net with two or more readers, each stuck at 0 and at 1, by searching for each pin's other readers instead of counting them in one pass as ATPG does, and compares the two lists by their contents. Comparing only their lengths would pass a list with one fault twice in place of another, and check 4 would then judge the tests against the wrong faults.

`each_check_can_fail` shows the new checks aren't decoration: a netlist that dropped a live input fails check 1, an ATPG answer with one test too many fails check 4, and a detection set with one bit flipped, or a fault listed twice in place of another, fails check 5. A sweep tally with one missed edit, handed over by the test because the real sweep never produces one, fails check 6, and so does a metal tally with one edit only LVS caught (`a_metal_edit_only_lvs_caught_fails_the_sweep`). Each failure comes back under its own check's number, so the `failed:` line names the check that really failed.

## Where the designs come from

The designs come from the same generator the property tests use:

```rust,noplayground
{{#include ../../../src/generate.rs:gen_design}}
```

The generator writes text, not syntax trees, so every design goes through the parser exactly as a typed formula would. Three times in four it's one formula of a given size; one time in four it's two named outputs, `p` and `q`, which share input pins, columns and routing gaps, and make LVS and the factory test compare more than one output bit.

Sizes grow across the run, from 1 operator to 15: draw sizes are `1 + accepted · 15 / count`, so in the first fifteenth of the run every single-output design has one operator and in the last fifteenth fifteen, while the two-output designs, a quarter of the draws, get 1 to 7 operators per output wherever they fall. Synthesis makes about one gate per operator, so the last fifteenth reaches the gate limit. Small first, so if anything is wrong with the simplest cases, the run stops on a design small enough to read.

Some draws are refused, and that's correct: `a & 0` folds to a constant and `~~a` to a bare wire, and neither is a chip; fifteen operators with XORs can need more than 15 gates. Those are skipped and counted by reason, 1,118 of the 11,118 draws in the default run: 685 constants, 370 bare wires and 63 too large. But only those, and only when the refusal is true. `refusal_holds` checks each one on the formula's own truth table: a constant must hold on every row, a wire must equal its input on every row. A synthesis bug that folded real logic away would fail check 1, not hide in the count. (Too large can't be checked without building the design, so the draw budget below is what catches a flood of those.) `fair_rejection` is the one definition of a fair refusal, shared with the property tests, and anything else the front end refuses from a generated formula fails check 1. The generator only writes valid syntax over `a` to `d` with names that can't clash, so a parse error from one of its formulas means the parser is wrong.

That rule came out of a review. A review agent I ran to look for silent failures, alongside the three the AI-tools chapter lists, found that `verify` used to skip *every* error as bad input. A parser that started refusing valid formulas would then have shown up only as a slightly larger skipped count, under a PASS. Commit `4103066` narrowed it, and `only_fair_rejections_are_skipped` checks that a parse error, a name clash and a fifth input each fail check 1 rather than being skipped.

Draws are bounded too. If the generator ever produced nothing but refusals, the run stops after 64 draws per requested design and reports the shortfall as a failure of its own kind, with no check and no formula to name, rather than looping forever.

## Which layouts get swept

The corruption sweep is the expensive check: about a thousand edits per layout. Sweeping all 10,000 layouts would take minutes, so 20 are swept. Which 20 matters. The first 20 accepted designs would all be drawn at size 1, mostly one-operator chips, since sizes grow across the run, and a sweep of 20 tiny dies says little about the big ones. So `swept_here` picks accepted designs number `⌊i · count / 20⌋` for `i` from 0 to 19, spread evenly across the run and so across every size. With 20 or fewer designs, every one is swept. `swept_layouts_are_spread_across_sizes` pins the spacing: on a run of 300, designs 0, 15, 30 and so on up to 285.

## One seed, one run

Design number `i` is drawn from a generator seeded with `case_seed(seed, i)`, which is `splitmix64(splitmix64(seed) ^ i)`. splitmix64 is a fixed scrambling function: flipping one bit of its input flips about half the bits of its output, so neighbouring draws get unrelated designs, and the same seed and index give the same design on every machine, forever. The inner scramble is there for neighbouring *seeds*. The hostile tester found that with a bare `seed ^ i`, seed 1 drew exactly seed 0's designs in pairwise-swapped order (`0 ^ 1` is `1 ^ 0`), so a judge running `--seed 1` after `--seed 0` would have rechecked the same 10,000 designs; `neighbouring_bases_share_no_cases` checks that the first thousand of each don't overlap at all. The default seed is `0x5EED`, the same as the property tests'.

So two numbers, the count and the seed, name exactly one run. The count matters as well as the seed, because it sets the size schedule and which layouts get swept. `verify_same_seed_same_output` in `tests/cli.rs` runs the binary twice with the same arguments and checks the output is byte for byte identical once the time at the end is removed, then once with another seed and checks the edit count differs, so a CLI that ignored `--seed` would fail it too.

## When a check fails

The first failure stops the run, and the report names the case, its formula and the check, instead of the six count lines. `failure_report_names_the_case` pins the layout:

```text
verify  3 random designs from seed 0x7
failed: case 17 'a&b|c': LVS structural and functional
verify: FAIL
```

That block is from the test, which plants the failure by hand, because sound checkers never produce one. The run can also stop with no check failing: if the generator's designs keep getting refused as bad input, 64 draws per design asked for run out, and the line reads `failed: only K of N designs were accepted in M draws` instead, with no formula, since there isn't one. With the report on stdout, stderr gets the exit-2 bug block from the command-line chapter: the error line says "verify failed; the 'failed:' line above says where", followed by "this is a bug in tapeout, not in anything you typed", then a repro line. For `verify` the repro isn't a formula, it's the command itself, `tapeout verify 3 --seed 0x7`, since the count and seed rebuild the exact run. `unreachable_failures_still_report` checks the repro line, on a run of one design from seed 1, and the exit code 2.

A PASS exits 0. Bad arguments exit 1 with a hint, like every other user mistake:

```text
$ tapeout verify 200000
error: verify takes a count from 1 to 100000, got '200000'
hint: tapeout verify 500

$ tapeout verify 500 --seed zz
error: --seed takes a number from 0 to 2^64 - 1, got 'zz'
hint: tapeout verify 500 --seed 0x5EED
```

The cap is 100,000 so that a typo like `verify 3000000000` is refused instead of running for days. A seed can be decimal or `0x` hex, because the report prints it in hex and people also type plain numbers, but only digits count: Rust's own integer parser would take `+5`, and a seed copied from a report never has a sign, so `parse_seed` refuses one rather than quietly read it as something.

## Why 10,000

I measured release builds on my laptop: the 20-layout sweep costs about 0.9 s whatever the count, and each design adds about 0.16 ms (both doubled when the gate limit went from 8 to 15). So 10,000 designs take 2.5 s from a source build, and 4.2 s with the static release binary; the older laptop I started on takes about twice as long. A judge should see the verdict while still watching, on a slower laptop too, and 10,000 is the largest round number that stays within a few seconds. Larger runs are one argument away: `tapeout verify 100000` takes about 17 s from a source build on my laptop, and up to 40 s on a slower one. A terminal that shows nothing for that long looks hung, so on a terminal the run keeps one line on stderr, `verify  23000 of 100000 designs`, redrawn every 1,000 designs and blanked out before the report prints. In a pipe or a file there's no line at all, so what the tests pin stays exactly what they pin (`verify_progress_draws_then_blanks` checks the drawing and blanking, and `verify_draws_no_progress_into_a_pipe` checks, through the real binary, that a pipe gets none).

## How it's tested

At commit `9c5f9d5`, `src/verify.rs` has 10 tests, among them `a_failing_design_and_a_starved_run_end_the_loop`, which runs the real loop on a generator I hand it, so a failing design and a starved run both stop it the way the report says. `src/main.rs`'s `verify_arguments` checks the argument rules, and `tests/cli.rs` runs the real binary in `verify_small_n`, `verify_draws_no_progress_into_a_pipe`, `verify_bad_args_exit_1` and `verify_same_seed_same_output`, and CI passed on that commit on Linux, macOS and Windows. For a full release, the release workflow's smoke test downloads the published binary on each platform and runs `verify 20` with it.

## What's next

`verify` is the property suite's strongest checks, compressed into one command, and it says PASS. So does everything else in this part. The last chapter of Part III is about what a pass doesn't mean: what tapeout never checks, and what a production chip would need that this one doesn't have.
