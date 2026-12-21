# Placement: a spot for every gate

Synthesis hands over a netlist: a list of gates and the nets that join them. Before a single wire can be drawn, every gate needs a fixed spot on the die. This chapter builds the stage that chooses those spots, `place`, and sizes the die around them.

On a commercial chip, placement is an optimisation over millions of cells, trading wire length against crowding and timing. I have at most 15 cells, so I can use rules simple enough to check by hand. They have one overriding goal: the router that comes next must never fail. Placement makes sure every routing gap is exactly as wide as the router needs, and no wider.

All the code here is in `src/place.rs`, as of commit `9c5f9d5`. One thing to know before we start: I wrote placement before synthesis existed. So this chapter's tests run on netlists built by hand, following my synthesis rules, the way the crash course built the running example. Synthesis has since merged, and its test `synth_matches_hand_fixtures` checks that it builds every one of those netlists exactly. For `(a&b)|~c` that's two NANDs: `ND2(a, b) → n3`, then `ND2(n3, c) → n4`, where n4 drives the output.

## The die, the cells and the pins

I model the die as a grid of tiles, with x growing east and y growing south, so (0, 0) is the north-west corner. Every gate is drawn as a **cell**, a rectangle 5 tiles wide and 3 tall. Its input pins sit on its west edge and its output pin on its east edge, with the body in between, where no wire may run:

```text
two-input cell        inverter
A . . . .             . . . . .
. . . . Y             A . . . Y
B . . . .             . . . . .
```

The die's own inputs are pins on its west border, one every 2 rows, in name order. Its outputs are pins on its east border. So signals flow west to east, the way a schematic reads.

Every pin carries a **net label**: the net that's supposed to arrive there. That label is the whole contract with the router, and it matters again at the end of the routing chapter.

Here's the whole of `place`. The rest of this chapter takes it apart.

```rust,noplayground
{{#include ../../../src/place.rs:place}}
```

## Columns by logic depth

A gate's **logic depth** is the number of gates on the longest path from a die input to its output. A gate that reads only die inputs has depth 1; a gate that reads a depth-1 gate has depth 2; and so on. Each gate goes in the column numbered by its depth. Then every gate reads only from columns west of it, and no wire ever has to double back.

There's one exception. The gate that drives an output, its **root**, always goes in the last column, even if its own depth is smaller. Then every die output pin can sit on the east edge level with its root, and the root reaches it with one straight wire. No other gate can end up in the last column: a gate that isn't a root feeds a deeper gate, so it can't be the deepest.

```rust,noplayground
{{#include ../../../src/place.rs:columns}}
```

Gates arrive in topological order (every gate after the gates it reads), so a single pass works out every depth. For the running example, the NAND that drives n3 has depth 1 and the root has depth 2, so the die has two columns of cells. `hero_placement_by_hand` pins every cell's corner for this example, root east of the other NAND included. The test `roots_in_last_column` uses a half adder, where the sum's root is shallower than the carry's, and checks that both roots still land in the last column, in the order the formula names them, each with its die output pin on its own row.

## The top margin

The router will give every net, except an output's own net, a private row in a margin above the cells. Those are the **top-routed** nets. So the margin is one row per top-routed net, plus one empty row before the cells start. That's the line computing `top` in `place`. The running example has four top-routed nets, a, b, c and n3 (the output's net, n4, runs straight east instead), so `top` is 5.

## Gaps sized by demand

Between two columns of cells lies a **gap**, the free band the wires run in. The router puts private vertical **tracks** in the gaps, one column of metal per track, so a gap has to be wide enough for all of them. Placement counts exactly how many there will be:

```rust,noplayground
{{#include ../../../src/place.rs:gap_demand}}
```

A gap's **demand** is one track for every top-routed net driven from the column on its west, plus one for every distinct top-routed net with a pin in the column on its east. A net that's driven on one side and read on the other counts twice: it climbs to its top row on one track and comes down on another. Each gap is its demand plus one tile wide; the extra column sits next to the west pins, where wires leave them.

For the running example:

| Gap | Leaving the west column | Arriving in the east column | Demand | Width |
|---|---|---|---|---|
| 0 | a, b, c (the die inputs) | a, b (the NAND that drives n3) | 5 | 6 |
| 1 | n3 | n3, c (the root) | 3 | 4 |
| 2 | (only the root's output, which needs no track) | (no column) | 0 | 1 |

I rejected the obvious alternative, one fixed gap width for every design. Any fixed width is either too narrow for some netlist, and then the router could fail, or wider than most designs need. Sizing from demand gives the smallest gaps that still guarantee the router succeeds.

## The size of the die

With the gaps known, the die's size is a walk from west to east:

```rust,noplayground
{{#include ../../../src/place.rs:die_size}}
```

Column 0 holds the die inputs; then each gap, then a column of cells, until the last gap, and after it the column of die outputs. As formulas, with L columns of cells, a tallest column of m cells and k die inputs:

```text
width  = 2 + 5·L + Σ (demand_g + 1)
height = top + max(4·m, 2·k)
```

The 2 is the input column and the output column; each cell column is 5 wide; each gap is its demand plus one. In the height, a cell takes 4 rows (3 of cell and 1 empty one below it), the die inputs take 2 rows each, and the last spare row is the empty row at the bottom of the die.

For the running example: width = 2 + 5·2 + (6 + 4 + 1) = 23, and height = 5 + max(4·1, 2·3) = 11. The die is 23 × 11. The test `hero_placement_by_hand` pins every number on the way there: `top` is 5, the gaps start at columns 1, 12 and 21, the cells' corners are at (7, 5) and (16, 5), the die inputs are at (0, 5), (0, 7) and (0, 9), and the output pin is at (22, 6).

The test `die_sizes_match_model` checks five designs against the sizes I worked out by hand, before the code existed, from the placement and routing rules: the running example at 23 × 11, the two-way switch at 33 × 15, majority at 43 × 21, and two versions of a full adder at 36 × 20 and 46 × 26. Agreeing with a prediction made separately from the code, on five designs, pins both the demand count and the height rule.

## Rows, and why four sweeps became one

Which cell goes on top of a column changes neither whether routing works nor how big the die is: the router's argument never looks at rows. It does change how far the vertical wires run, and how tidy the drawing is. So I order the middle columns (every column of cells except the last, whose order the outputs fix) with the classic heuristic for drawing layered graphs, from Sugiyama, Tagawa and Toda (1981): sort each column by its **barycenter**, the mean row of the pins the gate connects to, so that connected pins end up close in height. The classic method uses the neighbouring columns and alternates sweeps: forward, keyed by the pins that drive each gate, and backward, keyed by the pins each gate drives. Mine keys each gate by the rows of the input pins its output drives, wherever they are.

I planned four sweeps before kickoff, forward, backward, forward, backward, and my original version of `place` (commit `f8a0bff`, at 18:45 UTC) ran four. But its doc comment already noted something odd: with the last column fixed and ties broken by gate index, the final backward sweep decides the order on its own, whatever the three before it did. I ran all four anyway, because I'd planned four.

Under ten minutes later, in the commit `refactor(place): one backward barycenter sweep instead of four`, I cut it to one. The reason holds up on its own. A backward sweep runs east to west and re-stacks each column as soon as it's sorted. It keys column c only by the rows of pins east of c, which this same sweep has already fixed, all the way back to the roots' column, which never moves. And ties go to the gate index, not to the previous order. So the final backward sweep reaches the same order from any starting order, and the three sweeps before it were dead work. Removing them gave the same output with less code, and it removed code a mutation tester could never catch: deleting those sweeps changes nothing, so no test could ever fail on it.

Here's what's left:

```rust,noplayground
{{#include ../../../src/place.rs:barycenter}}
```

The mean turned out to be a single row. Synthesis shares no gates, so every gate outside the last column drives exactly one pin. My first version still kept the general mean, compared as exact fractions by cross-multiplying (a/b < c/d exactly when a·d < c·b) so that no floating point could make two platforms disagree. Then a mutation run turned each multiplication into a division and no test noticed, because every count was 1. So the key is now that one pin's row, counted from the top of the first cell (an offset shared by every key can't change an order), and `every_column_follows_its_sinks` checks the one-sink claim on every example and 300 random netlists.

The running example has one cell per column, so it has nothing to sort. The test `barycenter_orders_by_sink_rows` uses the six-gate full adder instead. Its column 1 holds three gates that all read a and b. What separates them is where their outputs go: to the sum's root on row 8, to a NAND's B pin on row 10, and to the carry's root on row 12. So the sweep stacks them as gates 0, 3, 2 (on rows 8, 12 and 16), where gate order alone would have given 0, 2, 3.

## What placement promises

The router and the checkers rely on a few promises, and each one has a test:

- Every cell implements its gate, with its pins in the order A, B, Y at the positions drawn above, each labelled with the gate's own nets (`pins_on_cell_edges`, `cell_pins_and_extent`).
- No two cells overlap, and each keeps at least one free tile on every side inside the die (`no_overlap_and_in_bounds`).
- Each gap is exactly its demand plus one tile wide (`gaps_are_compact`, one of the checks the router's `random_netlists_route_cleanly` runs on 500 random netlists, compares this with the tracks the router really draws).
- The same netlist always gives the same placement: no hashing, no floating point, and every tie goes to the lower gate index. Placing twice and comparing would prove nothing a deterministic bug couldn't also pass, so the tests pin exact placements worked out by hand instead (`hero_placement_by_hand`): any run-to-run difference would break them.

Most of the tests run over nine hand-built netlists: the six example formulas, a half adder and the two full adders. `every_column_follows_its_sinks` adds 300 random netlists and checks that every middle column is stacked in the order of its gates' sinks. At commit `9c5f9d5` the module has 8 tests, and all of them pass. Two that my first version had are gone: `place_deterministic`, for the reason given above (commit `efe057c`), and `columns_follow_depth`, retired in a test audit (commit `cd03417`).

## What's next

Every gap is now exactly wide enough. The next chapter is the router, which uses every column placement left for it, and why it can never fail.
