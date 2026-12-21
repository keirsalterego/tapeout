# The corruption sweep

Every layout the router draws passes DRC and LVS. That proves very little on its own: a checker that looked at nothing would say the same. The negative tests in the extraction and LVS chapters show that a few hand-picked faults are caught, and a few is better than none. But they are the faults I thought of.

This chapter asks a stronger question, the one a chip team asks of its own rule decks: **is there any small edit to this layout that the checks miss?** To answer it, the sweep makes every edit of a few simple kinds near the metal of a good layout, one at a time, and puts each one through the same signoff a real run uses. Each edit must be caught, or proven harmless by something that isn't the checker under test.

The code is in `src/sweep.rs`, the edits in `src/corrupt.rs`, and the referee in `src/oracle.rs`, as of commit `9c5f9d5`.

## The edits

The extraction chapter introduced the saboteur, `corrupt::apply`, the one function that changes a finished layout from outside the router. It knows four kinds of edit, and the sweep uses three of them:

- **a link**, added or removed: both side bits that join a tile to its east neighbour on M1, or its south neighbour on M2, changed together. That's what adding or cutting a short piece of wire does on a mask.
- **a via**, drilled or removed.
- **a wire end pushed off the die**: on an edge tile, the side bit that points past the edge, on the layer that runs that way.

The fourth kind, a single side bit, is left out on purpose. Flipping one half of a link always leaves a bit that no neighbour answers, which DRC's DANGLING rule (or BOUNDS, at the edge) catches by construction. The test `half_edge_rule_catches_bit_toggles` shows it on the first 20 metal tiles of the running example. Sweeping single bits would only inflate the count with edits whose outcome is already known.

Here is how the sweep picks its edits for one layout:

```rust,noplayground
{{#include ../../../src/sweep.rs:sweep_edits}}
```

Three choices are in there.

- **Near the metal, not everywhere.** Every tile within one tile of metal or a via, diagonals included, gets three toggles: its east M1 link, its south M2 link and its via. An edit in the middle of an empty region can only add a stray piece of metal touching nothing, and the same few kinds of fault would repeat across the whole die. The neighbourhood is where an edit can join, split or touch something.
- **A few far edits too.** To cover the far-away cases the neighbourhood rule skips (an isolated via in an empty corner, a stray wire in the top margin), each layout also gets 64 random toggles anywhere on the die. They're seeded from the layout's index, so the same layout always gets the same ones.
- **Every edit changes something.** "Toggle" means remove what's there or add what isn't, and a link that would leave the die is skipped rather than counted as a no-op. `sweep_edits_all_change_the_layout` applies every edit to every fixture and checks that the layout really differs, and that the list is the same every time. Otherwise a sweep could pad its edit count with edits that change nothing and are trivially "harmless".

Every edit starts from the clean layout, so each one is a single fault. The `verify` module's docs put a sweep at about a thousand edits per layout.

## Four buckets

Each edited layout goes through `signoff`, the same function `run` uses, DRC first and LVS only if DRC passes, and lands in exactly one bucket:

```rust,noplayground
{{#include ../../../src/sweep.rs:sweep}}
```

- **Caught by DRC**, counted under the rule of the first violation: SHORT, OPEN, OBSTRUCTION, BOUNDS, DANGLING or VIA.
- **Caught by LVS only**: the wiring is legal, but the chip no longer matches.
- **Proven harmless**: it passed every check, *and* the referee confirms that which pins are connected to which didn't change.
- **Missed**: it passed every check, but the pins are connected differently. That would be a hole in the checkers, so it must be 0.

The bucket logic is its own function, `SweepTally::count`, for a reason that's easy to miss. Real checkers never produce a "missed" edit, so the code path that counts one never runs in a passing sweep. A bug that counted a miss as harmless would never show. The code reviewer pointed that out, and since commit `c64e29e` `referee_counts_a_moved_connection_as_missed` feeds `count` the case by hand, a passing signoff whose pins moved, and checks it lands in `missed`. Signoff returns no other error today, but if it ever did, the last arm calls that a miss too, so the surprise is loud instead of quietly uncounted.

## The referee

"Harmless" is the bucket that needs care. An edit that passes every check is fine only if it changed nothing electrical: a stub of wire hanging off a net, a wire extended one tile past a corner on its own net, a via between two wires of the same net. If I asked the extractor whether the connections changed, a bug in the extractor would vouch for itself. So the sweep asks a referee that was written separately:

```rust,noplayground
{{#include ../../../src/oracle.rs:partition}}
```

The extractor flood-fills components with an explicit stack. The referee is a union-find: it joins nodes pairwise, one tile at a time, and never labels a component as a whole. The physical rules are written out again, on purpose, rather than borrowed: on M1 a tile joins its east neighbour only when both point at each other, on M2 the same going south, a via joins a tile's two layers only when both carry metal, and a pin touches the metal on its tile's M1. The two share nothing except the four side-bit constants and `canonical_groups`, which numbers groups by first appearance so two partitions compare equal exactly when they connect the same pins. That's bookkeeping, not connectivity, so sharing it doesn't weaken the cross-check.

"Harmless" then means: the referee's partition of the pins on the edited layout equals its partition on the clean one. The comparison is referee against referee, so the extractor under test is never its own judge.

The referee used to live in `corrupt.rs`, next to the edits it judges. The code reviewer pointed out that the saboteur and the referee shouldn't share a file: the whole value of the oracle is that nothing else can lean on it or bend it, and that's easier to see, and to keep true, when it depends on nothing but the grid and the placement. Commit `06d1c6f` moved it into its own module.

A referee needs checking too. `oracle_partition_matches_extract` compares the two methods on every fixture and 200 random layouts: once clean, then 19 more times, each with one random edit. Until commit `cd35920`, those edits added or removed whole links and vias only. Whole links never leave one side of a link set without the other, so the mutual-link rule never decided anything, and weakening it to "either side is enough" passed every test. Now a quarter of the edits flip one side bit, and both of those weakened versions, east and south, fail the test. `oracle_partition_is_the_nets_and_sees_a_cut` checks the other direction: on a clean layout the referee's groups are exactly the nets, and a cut wire changes them.

## What the sweep finds

`sweep_breakdown_has_no_misses` sweeps 8 small layouts: the six examples, `~(a&b)` and the half adder. Besides 0 missed, it requires three things that keep the sweep honest:

- **Every DRC rule fires somewhere.** If one of the six rules never caught anything, the sweep wouldn't be exercising the checker it claims to test.
- **Some edits are harmless.** If none were, the referee comparison would never run.
- **The LVS-only bucket is exactly 0**, for a reason I'll come to.

The README quotes the tally it prints, re-measured after commit `0e7fecb` with `cargo test sweep_breakdown -- --nocapture`: 5,615 edits, of which 61 were caught as SHORT, 766 as OPEN, 770 as OBSTRUCTION, 198 as BOUNDS, 1,861 as DANGLING and 1,653 as VIA, 306 were proven harmless, and 0 were missed. CI's tier 2 runs the same sweep on 200 layouts of every size from the property corpus, the regression file's designs and then the generated ones, in `sweep_many_layouts`, and the README gives that tally, 0 missed, with the commit it was measured at. `sweep_covers_two_output_design` adds the full adder, two outputs sharing three inputs, at over a thousand edits.

DANGLING is the biggest bucket. DRC uses that rule for two things: a side bit that no neighbour answers, and a whole piece of metal that reaches no pin. A link drilled between two empty tiles beside a wire is the second kind, and the neighbourhood rule makes plenty of those. SHORT is the smallest, because a short needs one edit to touch two nets at once.

You don't need Rust to run a sweep. `tapeout verify`, two chapters on, sweeps 20 of its random layouts, spread across the sizes, with this sweep and with LVS's own, below. The count is both together:

```text
  layout edits caught or harmless    36011/36011 on 20 layouts
```

## Why the LVS bucket is always zero

In the metal sweep, the LVS-only bucket is always 0, and that isn't luck. The LVS chapter gives the reason: once DRC passes, every piece of metal touches pins of one label only, and every label's pins are in one piece. So the netlist LVS rebuilds is just the placement's labels read back. No edit to the metal that gets past DRC can change what LVS sees. `drc_clean_edits_never_fail_lvs` checks that claim edit by edit on two layouts, and the sweep asserts the 0.

That's good news about DRC and bad news about the sweep: it can't tell a working LVS from one that always says pass. What does reach LVS is metal drawn faithfully to the *wrong* labels. The router believed the placement, and the placement lied. So LVS gets a sweep of its own, which lies to the router:

```rust,noplayground
{{#include ../../../src/sweep.rs:relabel_sweep}}
```

For every pair of sink pins (each cell's inputs and the die's output pins) that carry different nets, it swaps their labels, routes the placement as if it were true, and signs the result off against the real design and netlist. `swaps` lists the pairs, each sink with the sinks listed before it, so every pair comes up once. The drivers keep their labels: crossed inputs are the mistake that happens in practice, and the one `--break swap` plants. `--break swap` takes its swap from the same list (`swap_site`, in the `--break` chapter), so the one fault a user sees planted is one this sweep shows is always caught. Every swap must be caught. DRC catching one is fine, because a label moved somewhere the router has no track for can leave metal DRC objects to. A swap that passes every check is a miss: there's no harmless bucket here, which is why the loop hands `count` a closure that always answers `false`.

`relabel_sweep_is_always_caught` runs it on the six examples, the full adder and 200 generated designs, and requires 0 missed, more than 150 designs actually run, and more than half the catches made by LVS, so the sweep really does exercise it. It also pins the tally the README quotes: 15,404 swaps on 184 designs, 8,845 caught by LVS and 6,559 by DRC (1,007 SHORT, 717 OPEN, 4,835 OBSTRUCTION), 0 missed. When I added it in commit `06d1c6f` it was 6,090 swaps, and 6,149 before the gate limit went from 8 to 15, both with none missed. Most of the LVS catches land on the structural check, which refuses a chip wired to the wrong labels even when its truth table still matches. Swap a NAND's two inputs and the function is the same; LVS still names the pin and adds that the functional check passes. Where the swap does change the function, LVS names the pin and then the wrong row.

## What the sweep doesn't cover

The sweep tries single edits of a few kinds near the metal, plus 64 far ones. It doesn't try two edits at once, so it says nothing about a fault made of two changes that each look harmless alone. The pairs would grow with the square of the edit count, hundreds of thousands per layout. Single faults are also the model the factory test uses. It also only edits the metal and the labels, never the cells: a cell is a black box whose kind and pin positions are trusted, as the chapter on what a pass doesn't mean explains.

## How it's tested

At commit `9c5f9d5`, `src/sweep.rs` has 7 tests, `src/oracle.rs` has 3, and the ignored `sweep_many_layouts` in `tests/properties.rs` runs in CI's tier 2; CI passed on that commit, tier 2 included. Besides the tests named above, `add_sums_every_field` checks that tallies add up field by field, and `sink_pins_are_cell_inputs_then_die_outputs` pins which pins the relabel sweep may swap: on the running example, the four NAND inputs and the die's output pin.

## What's next

The sweep attacks the checkers with thousands of edits nobody watches. The next chapter puts one of those attacks in the user's hands: `--break` plants a fault on purpose and shows which check catches it.
