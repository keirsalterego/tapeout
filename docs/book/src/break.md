# Planting a fault on purpose: --break

"DRC and LVS found nothing" reads the same whether the checkers work or never look. The test suite shows they work by breaking thousands of layouts, but a judge holding only the binary can't see the test suite. `--break` puts one of those experiments in the user's hands: build the chip, damage it in a known way, draw the damage, and show which check found it.

```text
tapeout '(a&b)|~c' --break short
```

There are four kinds of damage, and between them they reach all three checks: DRC catches two, LVS one and the factory test one. That last part is the point. A demonstration where DRC catches everything would show that DRC works; this one shows why each check exists.

The code is in `src/plant.rs`, with the fault sites in `src/corrupt.rs` and `src/sweep.rs`, as of commit `5ac1963`. Every output block below is from a build of that commit.

## The four kinds

| Kind | What is planted | Who catches it |
|---|---|---|
| `short` | a strip of metal bridging two input wires | DRC: SHORT |
| `open` | one wire cut in two | DRC: OPEN |
| `swap` | two input wires crossed between gates *before* routing | LVS: structural and functional |
| `stuck` | one wire inside the chip held at 0 or 1 | the factory test |

`short` and `open` are wiring mistakes in the drawing: a strip of metal that ties two nets together, a wire that stops short of its pin. On silicon a speck of dust can make the same shapes, but DRC never sees silicon. It reads the layout before anything is made, so here they stand for the mistakes a router or a hand edit can make, which is why `--help` calls the short a design bug. `swap` is a design mistake too, two wires crossed on their way to their gates, and it's the one fault that needs both checkers to exist. `stuck` is the only one that happens to a single chip off the line, the kind of defect the factory test was built for, and the drawing for it is undamaged: the design is right, one die is wrong.

## Where the fault goes

Each kind has one site, and it's fixed: the same formula always shows the same fault in the same place. A random site would make every run different, and a judge comparing the output with the README, or two judges comparing notes, would see different chips for the same command. The sites for short and open are chosen in `src/corrupt.rs`, so the negative tests in the checker chapters and `--break` plant exactly the same thing. The extraction chapter showed them:

- **short**: M2 down column 0, the die's west edge, from the first die input's row to the second's, with a via on both pin tiles. Two inputs tied together is the plainest short there is.
- **open**: the first M1 link, in scan order, between two tiles that are neither pins nor vias, or the first such M2 link if no M1 link qualifies. A cut beside a via would leave the via with metal on one layer only, and DRC would rightly report VIA before OPEN; a cut beside a pin could strip the pin bare. Away from both, the only thing wrong is the break.

The third is different in kind, and it lives with the relabel sweep in `src/sweep.rs`:

```rust,noplayground
{{#include ../../../src/sweep.rs:swap_site}}
```

It doesn't touch the metal at all. Each candidate is an edit to the *placement*, which `layout_with` runs between placement and routing: two sink pins (gate inputs or die outputs) trade net labels, and the router reads the swapped labels and wires each pin to the other's net, legally, with every rule kept. The candidates are exactly the swaps the relabel sweep tries, in the previous chapter, which shows every one of them is caught; `--break swap` picks the most telling and shows it to the user.

Most telling means this. Best is two of the formula's own inputs crossed in a way that changes the answer, so both halves of LVS fail and the message names a pin *and* an input row. Next is a swap the function shrugs off, a NAND's own two inputs, which only the structural check sees and the message explains. Last is a swap with an internal net, even one that changes the function: it can feed a gate its own output, and then the functional check can say only that the drawn gates form a loop, with no row to name. Ties go to the first in the sweep's order, so the choice is fixed for a formula.

It wasn't always this. Until commit `dea5ec8`, `--break swap` swapped the two inputs of the first gate that had two different ones. On the running example that's `a` and `b` on a NAND, and a NAND doesn't care which input is which, so the chip still computed the formula and the demo's last word was `functional check passes`. The H25 review, a fresh clone read the way a judge reads it, took that as a strict checker flagging a non-bug. A crossed pair that changes the answer can't be read that way. The old swap is still in `src/corrupt.rs` as `swap_edit`, now test-only, because the LVS chapter's negative tests want exactly the swap the function can't see.

## Planting it

Here's the whole of `--break` for the first three kinds:

```rust,noplayground
{{#include ../../../src/plant.rs:plant}}
```

The order of the first few lines matters, and two of them came from a review, recorded in commit `4103066`. It found that `short`, `open` and `swap` damaged the layout without checking it first. A layout I had already got wrong would then fail its checks with the fault planted too, and the report would credit the planted fault with a catch it didn't cause. Commit `4103066` made the clean chip go through `signoff` before anything is damaged, as `stuck` already did. The same commit split "no site" in two. A site search that finds nothing is a fact about the formula, so it's exit 1 with a hint. But a lookup that fails *after* a site was found means my site search and my layout disagree about where things are, and that used to report "no site" too, blaming the formula for my bug. Now it's `BreakSiteLost`, exit 2.

Then the damaged layout goes through `signoff`, exactly as a real run's does, and `checked` writes the lines: the `planted:` line, DRC, LVS and ATPG in order with every check after the failing one marked `not run`, and a last line saying who caught it. If `signoff` ever returned an error other than DRC's or LVS's, `checked` passes it up to the CLI. There's no such error today, but the catch-all arm used to print "DRC pass, LVS pass" over whatever it was, and the same commit closed that too.

## short and open: DRC

```text
$ tapeout --no-color '(a&b)|~c' --break short
  ╔═══════════════════════╗
  ║  ●──●                 ║
  ║  │●─┼●                ║
  ║  ││●┼┼────────●       ║
  ║  │││││      ●●│       ║
  ║  │││││      │││       ║
a ║●─●││●┼─▒▒▒▒ │●┼─▒▒▒▒  ║
  ║X  ││ │▒ND2──● │▒ND2───║ out
b ║●──●│ ●─▒▒▒▒   ●─▒▒▒▒  ║
  ║    │                  ║
c ║────●                  ║
  ║                       ║
  ╚═══════════════════════╝
key  ─ lower wire  │ upper wire  ● via  ND2 NAND  NR2 NOR  XR2 XOR  INV NOT
     X the planted fault (x=0 y=0 is the top-left tile; x grows right, y down)
planted: a short between nets a and b at x=0 y=6
DRC   FAIL     SHORT at x=0 y=6: one piece of metal touches nets a and b
LVS   not run  the layout failed DRC
ATPG  not run  the layout failed DRC
caught: the planted short was found by DRC
```

Compare the first column with the clean drawing in the previous chapters. The pin tiles of `a` and `b`, at rows 5 and 7, now show `●` where they showed `─`: the vias that join each pin to the new M2 strip. The strip itself runs through row 6, and the `X` sits on it, the middle of the bridge. The tile under the `X` holds metal like any other; the marker replaces its glyph so the eye goes straight there.

```text
$ tapeout --no-color '(a&b)|~c' --break open
  ╔═══════════════════════╗
  ║  ●X─●                 ║
  ║  │●─┼●                ║
  ║  ││●┼┼────────●       ║
  ║  │││││      ●●│       ║
  ║  │││││      │││       ║
a ║──●││●┼─▒▒▒▒ │●┼─▒▒▒▒  ║
  ║   ││ │▒ND2──● │▒ND2───║ out
b ║───●│ ●─▒▒▒▒   ●─▒▒▒▒  ║
  ║    │                  ║
c ║────●                  ║
  ║                       ║
  ╚═══════════════════════╝
key  ─ lower wire  │ upper wire  ● via  ND2 NAND  NR2 NOR  XR2 XOR  INV NOT
     X the planted fault (x=0 y=0 is the top-left tile; x grows right, y down)
planted: a cut in net a at x=3 y=0
DRC   FAIL     OPEN at x=3 y=0: net a is broken into separate pieces
LVS   not run  the layout failed DRC
ATPG  not run  the layout failed DRC
caught: the planted open was found by DRC
```

The first link in scan order between two plain wire tiles is on row 0, `a`'s own top row, between x = 3 and x = 4. The cut splits `a`'s top-row wire, so its source track no longer reaches its sink track. The `planted:` line names the net, and it finds it the way the checkers would, from the clean layout's metal and the pins it touches (`net_at`), not from the router's intentions.

LVS and ATPG are `not run` in both. That's `signoff`'s order, DRC first, and the LVS chapter explained why: LVS would report the short as `structural: input b: expected net b, found net a`, with a row the chip gets wrong after it, which says the nets touch but not where, while DRC says which nets touch and on which tile.

## swap: the one that needs LVS

```text
$ tapeout --no-color '(a&b)|~c' --break swap
  ╔═══════════════════════╗
  ║  ●────────────●       ║
  ║  │●──●        │       ║
  ║  ││●●│        │       ║
  ║  │││││      ●●│       ║
  ║  │││││      │││       ║
a ║──●││●┼X▒▒▒▒ │●┼─▒▒▒▒  ║
  ║   ││ │▒ND2──● │▒ND2───║ out
b ║───●│ ●─▒▒▒▒   ●X▒▒▒▒  ║
  ║    │                  ║
c ║────●                  ║
  ║                       ║
  ╚═══════════════════════╝
key  ─ lower wire  │ upper wire  ● via  ND2 NAND  NR2 NOR  XR2 XOR  INV NOT
     X the planted fault (x=0 y=0 is the top-left tile; x grows right, y down)
planted: nets a and c swapped at cell 0 (ND2) pin A and cell 1 (ND2) pin B
DRC   pass     wiring rules: 0 violations
LVS   FAIL     structural: cell 0 (ND2) pin A: expected net a, found net c
               (functional: output out is 0 at a=1 b=0 c=0, should be 1)
ATPG  not run  the layout failed LVS
caught: the planted swap was found by LVS (structural and functional)
```

Look at rows 0 and 2. In the clean drawing, `a`'s top row (row 0) ran from x = 2 to x = 5 and `c`'s (row 2) from x = 4 to x = 14. Now `a`'s runs on to x = 15 and drops to pin B of cell 1, the right-hand NAND, and `c`'s stops at x = 5 and drops to pin A of cell 0, the left-hand one: each net takes the other's place. The router drew exactly what it was told, every wire well formed, so DRC passes. An `X` marks each of the two crossed pins.

Only LVS can object, because only LVS never reads the labels. It rebuilds the netlist from the metal and compares it with synthesis's, pin by pin, and the first wrong pin is cell 0's A. Then it simulates the drawing on all 8 rows. The chip now computes `(c&b)|~a`, and on row a=1 b=0 c=0 it gives 0 where the formula gives 1. Both failures are printed: the pin first, because it says where to look, and the row after, because it says the chip is really wrong, not just wired differently. The last line credits both halves.

The functional failure sits on a line of its own, under the message, so the block fits 80 columns. Names can be up to 8 characters, and with long ones a `planted:`, DRC or LVS line would still run past 80, so `render_break` folds any such line between words and continues it under the message column. `break_verdict_lines` runs all four kinds on a design with 8-character names and checks that no line is wider than 80.

## stuck: the factory test

The fourth kind plants nothing in the metal. It picks a wire inside the chip, holds it at a fixed value, and runs the factory test against the faulty chip:

```rust,noplayground
{{#include ../../../src/plant.rs:plant_stuck}}
```

The fault is the first stem fault on a gate's output, in the fault list's fixed order, that some row can detect. Not a primary input, because the point is a defect *inside* the chip, and never a redundant fault, because a fault no row can catch would make the demonstration fail for a reason that isn't a bug. Each row of the minimal test set is applied to the good chip and to the faulty one, and a row where an output differs is a FAIL:

```text
$ tapeout --no-color '(a&b)|~c' --break stuck
  ╔═══════════════════════╗
  ║  ●──●                 ║
  ║  │●─┼●                ║
  ║  ││●┼┼────────●       ║
  ║  │││││      ●●│       ║
  ║  │││││      │││       ║
a ║──●││●┼─▒▒▒▒ │●┼─▒▒▒▒  ║
  ║   ││ │▒ND2X─● │▒ND2───║ out
b ║───●│ ●─▒▒▒▒   ●─▒▒▒▒  ║
  ║    │                  ║
c ║────●                  ║
  ║                       ║
  ╚═══════════════════════╝
key  ─ lower wire  │ upper wire  ● via  ND2 NAND  NR2 NOR  XR2 XOR  INV NOT
     X the planted fault (x=0 y=0 is the top-left tile; x grows right, y down)
planted: net n3 (x=11 y=6) stuck at 0
tests (a b c): 000 101 011 111
test 1 of 4 (000): out should be 1, chip gives 1  ok
test 2 of 4 (101): out should be 0, chip gives 1  FAIL
test 3 of 4 (011): out should be 0, chip gives 1  FAIL
test 4 of 4 (111): out should be 1, chip gives 1  ok
DRC   pass     wiring rules: 0 violations
LVS   pass     the drawn chip computes your formula (pins + 8/8 rows)
ATPG  FAIL     test 2 of 4 (101): out should be 0, chip gives 1
caught: the planted stuck wire n3/0 was found by the factory test
```

The `X` is on cell 0's output pin, the driver of `n3`, and the line under the key says what it is. The `tests` line under `planted:` gives the input order the rows' bits are in, as in a normal run. DRC and LVS pass, as they must: the layout is the clean one. The good outputs come from synthesis's `simulate` and the faulty ones from `simulate_with_fault`, the scalar simulator, not from the bit-parallel one that chose the tests. The ATPG line repeats the first failing row, which is the row a tester on the factory floor would stop at.

## Exit codes

A caught fault exits 0: the program did what was asked, and every line above says so. A formula with no site for a kind exits 1 with a hint that names a formula that has one:

```text
$ tapeout '~a' --break short
error: --break short: needs two inputs to short together
hint: use a formula with two inputs, e.g. 'a & b'
```

A fault that passes every check would be a hole in a checker, which is a bug in tapeout. The last line of stdout would say `caught: NO, the planted short passed every check`, and stderr would get the exit-2 bug block from the command-line chapter, with a repro line that keeps the `--break` flag, since without it the command would run the clean path and pass. Sound checkers never take that path, so tests take it by hand: `planted_and_caught_lines_word_for_word` pins the `caught: NO` line, and `unreachable_failures_still_report` sets `caught` to false on a real planted short and checks the exit code and the bug block.

## How I know every fault is caught

The examples in this chapter are one formula. `every_kind_is_caught_on_the_examples` in `src/plant.rs` runs all four kinds on the six examples and the full adder. And `prop_every_planted_fault_caught` in `tests/properties.rs` runs all four kinds on every accepted design in the property corpus, two-output ones included: the regression file's formulas plus 500 generated ones by default, 10,000 in CI's tier 2. Each run must be caught or cleanly refused for having no site, and nothing else. A refusal is only taken at its word where the test can see for itself that there's no site: a swap always has one where a gate has two different input nets (it may find one elsewhere too), and a short needs two input pins, both read from the netlist. For open and stuck, whose sites depend on the metal and on which faults are catchable, the test pins how many designs in the default corpus refuse each kind: 3 opens and no stuck wires, alongside 37 shorts and 19 swaps. It also checks that at least twice as many faults were planted as there were designs, so a change that made most kinds find no site couldn't pass while planting nothing. Commit `180ee5a` turned that into a property; before it, the review agent acting as a code judge had run 6,000 `--break` runs to check the same thing.

`hero_break_blocks_word_for_word` pins the running example's lines for all four kinds, character for character, coordinates included, and `full_adder_swap_names_pins_across_cells` pins the full adder's swap, whose second pin sits past two whole cells. A mutation run found that the hero alone couldn't tell a right count across cells from a wrong one that happened to land on the same pin. From the outside, `break_marks_the_spot` checks that a short's or an open's `X` lands on the named tile and appears exactly once, and that a swap draws one on each crossed pin; `break_swap_falls_back_to_one_gate` checks the symmetric fallback on `a&b`; and `break_stuck_caught_on_examples` checks that every example's stuck wire fails at least one test row and draws exactly one `X`. Where that `X` lands is checked by `stuck_tile_is_on_the_stuck_net` in `src/plant.rs`: on 300 random draws, at least 150 of which must build a chip with a stuck site, the net the extractor finds under the `X` is the net the `planted:` line names.

## How it's tested

At commit `5ac1963` there are 10 tests in `src/plant.rs`, 7 `--break` tests in `tests/cli.rs` (`break_verdict_lines`, `break_marks_the_spot`, `break_swap_falls_back_to_one_gate`, `break_no_site_exit_1`, `break_unknown_kind_usage`, `break_kinds_in_help` and `break_stuck_caught_on_examples`), and the property above, and CI passed on that commit on Linux, macOS and Windows.

## What's next

`--break` shows one fault, chosen by me. The next chapter hands the user the whole self-check: `tapeout verify` runs thousands of random designs through every check, without Rust.
