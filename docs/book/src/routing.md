# Routing: drawing the wires

Placement left every cell in a fixed spot and every gap exactly as wide as needed. Now the metal goes in. This chapter builds the router: for every net, it draws wires that join all the pins with that net's label, and touch no other net's pins.

Routers in production tools search: they try paths, hit congestion, rip wires up and try again, and sometimes give up with "unroutable". Mine doesn't search. It's a construction that gives every wire its own private tracks, and it can be argued, in five short steps, that it never fails. The price is area, and I'll be plain about that too.

The code is in `src/route.rs` and the layout functions in `src/lib.rs`, as of commit `9c5f9d5`. As with placement, I wrote the router before synthesis existed, so most of its tests run on netlists built by hand from my synthesis rules; synthesis now builds exactly the same ones, and `routes_examples` runs on the six example formulas as synthesis builds them.

## Two layers of metal

On a chip, wires are strips of metal laid down in layers above the transistors, with insulator between the layers. Two wires on different layers can cross without touching. To join two layers on purpose you need a **via**, a small plug of metal through the insulator.

tapeout has two layers, and like most production processes it gives each one a preferred direction:

- **M1**, the lower layer, runs horizontally, east and west. Every pin is on M1.
- **M2**, the upper layer, runs vertically, north and south.

A wire that needs to turn a corner changes layer through a via, and two wires on different layers can always cross at right angles without connecting. The router leans on exactly that.

## What a tile records

The die is a grid of tiles, and here is everything a tile holds:

```rust,noplayground
{{#include ../../../src/route.rs:tile}}
```

A tile doesn't say "net 3 runs here". It records **side bits**: for each layer, which of the tile's sides the metal reaches.

```rust,noplayground
{{#include ../../../src/route.rs:side_bits}}
```

A horizontal M1 wire passing through a tile sets that tile's `E` and `W` bits; a wire that ends in the tile sets only one of them. Two neighbouring tiles are connected on a layer only when **both** point at each other: the west tile's `E` bit and the east tile's `W` bit. I call that the mutual rule, and the extractor in the next chapter reads connections with it.

## Why the grid stores no net ids

This is the most important design decision in tapeout.

If each tile remembered which net it belonged to, the checkers could simply read those labels back. Then a router bug that drew a wire to the wrong place would come back labelled with the right net, and the checks would be agreeing with the router instead of checking it. So the grid holds only geometry. The extractor has to rediscover every connection from the metal alone, the way a layout checker reads the shapes on a mask, and if the router drew something wrong, the shapes say so.

A test makes the decision hard to undo by accident. `grid_has_no_net_ids` takes a `Tile` apart with a pattern that names `m1`, `m2` and `via` and nothing else, with no `..` to stand for "the rest". So adding any field to `Tile`, a net id above all, stops that test from compiling. It takes `Grid` and `Layout` apart the same way, so a net table can't sneak in one level up either.

## Private tracks

Placement left a free band, a **gap**, between each pair of cell columns, and a margin of free rows above the cells. In chip terms the gaps are **channels**, and the rows and columns a wire can run along are **tracks**. Classic channel routers pack many nets onto shared tracks. I give every net its own:

- **one top row.** The j-th top-routed net, in net-id order, owns row j of the top margin. Every net is top-routed except an output's own net, which runs straight east to the die edge.
- **source tracks.** A net driven from the column west of a gap gets a vertical M2 track in that gap, to climb from its driving pin up to its top row.
- **sink tracks.** A net with pins in the column east of a gap gets another M2 track in that gap, to come down from its top row to those pins.

A net that's driven on one side of a gap and read on the other gets two tracks in that gap, one up and one down, because its top row is the only east–west wire it owns outside its pin rows.

## The pin contract

Every wire reaches a pin along the pin's own row, on M1, from one side only, the pin's **outward side**: pins that drive a net (die inputs and cell outputs) open to the east, and pins a net drives (cell inputs and die outputs) open to the west. The tile next to a pin on its outward side is its **access tile**. The router starts by sorting the pins into those two groups:

```rust,noplayground
{{#include ../../../src/route.rs:pin_contract}}
```

Every pin's net comes from the placement's labels, `Pin.net`. The netlist is read for one fact only: how many of the die pins are inputs. That matters for `--break swap`, at the end of this chapter.

## Assigning the tracks

Tracks get their columns in a fixed order, and the order does two jobs:

```rust,noplayground
{{#include ../../../src/route.rs:assign_tracks}}
```

In each gap, the column next to the west pins holds no track. Then come the source tracks, ordered by the row of the pin that drives each net, then the sink tracks, ordered by each net's highest pin in the east column. The fixed order makes routing deterministic. Putting every source track west of every sink track makes the pin rows safe: on any row, the wire from a west pin stops at its source track, and the wire to an east pin starts at a sink track further east, so the two never overlap.

For the running example, the test `hero_tracks_follow_the_fixed_order` pins the result. Gap 0 holds the source tracks of a, b and c at x = 2, 3 and 4 (by pin row), then the sink tracks of a and b at x = 5 and 6. Gap 1 holds n3's source track at x = 13, then the sink tracks of n3 and c at x = 14 and 15. Top rows 0 to 3 belong to a, b, c and n3, and row 4 stays empty. The test lists all 16 vias the router drills, one on each track's top row and one on each of its pin rows.

## Drawing one net

With the columns known, drawing a net is mechanical:

```rust,noplayground
{{#include ../../../src/route.rs:route_net}}
```

On each of the net's tracks: M2 from its top row down to its lowest pin row, a via on the top row, and at each pin row a via and an M1 run along that row into the pin. Then one M1 run along the top row from the net's westmost track to its eastmost, which joins them all.

And here is the whole router:

```rust,noplayground
{{#include ../../../src/route.rs:route}}
```

It sorts the pins, gives each top-routed net its row, assigns the tracks, draws each net, and finally runs each root's output straight east to its die pin. A root's output needs no track: its die pin is on the same row, and the last gap carries nothing else.

## The running example, tile by tile

Here is the grid the router draws for `(a&b)|~c`. This is **not** tapeout's terminal drawing; the rendering chapter shows that. It's a dump of the routed grid, which I printed through the crate's public API at commit `fa5693e`, before the renderer had merged, using the symbols from the router's module docs; it matches the grid printed in those docs tile for tile, and the wires in the terminal drawing a build of commit `9c5f9d5` prints for the same formula are the same. `─` is M1, `│` is M2, `┼` is M1 crossing M2 with no connection, `●` is a via, `▒` is a cell body with its label in the middle row, rows run down the left, and the last digit of each column runs across the top.

```text
    01234567890123456789012
  0   ●──●
  1   │●─┼●
  2   ││●┼┼────────●
  3   │││││      ●●│
  4   │││││      │││
  5 ──●││●┼─▒▒▒▒ │●┼─▒▒▒▒
  6    ││ │▒ND2──● │▒ND2───
  7 ───●│ ●─▒▒▒▒   ●─▒▒▒▒
  8     │
  9 ────●
 10
```

Follow input c. From its die pin at (0, 9) it runs east on M1 to its source track at x = 4. A via takes it up to M2, and it climbs north to its own top row, row 2. Another via, and it runs east along row 2, above the left-hand NAND, to its sink track in gap 1 at x = 15. A via, south on M2 to row 7, a last via, and east on M1 into the root's B pin at (16, 7). Along the way it crosses other nets three times, at (5, 2), (6, 2) and (15, 5), each time M1 over M2 with no via, so they never connect.

## Why it cannot fail

There's no "unroutable" error anywhere in tapeout, because there's no case to report. `route` returns a `Layout`, not a `Result`. The argument has five steps:

1. Every M2 track and every top row belongs to one net. So a vertical wire never meets another net's vertical wire, and a top-row wire never meets another net's top-row wire.
2. The only other M1 is on pin rows, between a pin and its track. On any row, a gap has at most one pin on its west side and one on its east side, because a column holds at most one pin per row. Source tracks sit west of sink tracks, so the west pin's wire stops before the east pin's wire starts. The last gap is one tile wide and carries only root outputs, each on its own row.
3. Everything else is M1 crossing M2, and a crossing gets no via, so the two nets stay apart. Vias go only on a net's own track, at its own rows, where it owns both layers.
4. No wire enters a cell: tracks run in the gaps, top rows run above the cells, and a pin-row wire ends at its pin.
5. Placement made every gap exactly one column wider than its number of tracks, so every track has a column, and the last sink track lands on the column beside the east pins. Those are the pins' access tiles, which the pins reserve on M1 only, so the M2 track crosses them like any other crossing: at (6, 5) in the grid above.

An argument is only as good as the code that implements it, so the tests check it from the geometry. Each check reads only the grid and the placement's pin labels, never the router's internals: a walk from each net's driving pin, over mutual side bits and through vias, must reach exactly the pins labelled with that net (`routes_examples`); M1 carries only east–west bits and M2 only north–south (`layers_respect_direction`); every via has metal on both layers (`vias_only_where_both_layers`); cell bodies hold no metal (`no_metal_in_cell_bodies`); every pin is entered from its outward side (`pins_entered_from_outward_side`); and a shadow owner map fails if any tile layer is reached by two nets. `random_netlists_route_cleanly` runs every one of those checks on 500 random netlists: 1 to 4 inputs, up to 15 gates, any gate kinds, 1 or 2 outputs. Synthesis can also build 3 to 8 outputs, which that generator never draws; those reach the router through the regression file, whose 3-output and 8-output designs the property tests route and check first.

The commit that added the router, `d1b61a0`, also records a check on the tests themselves: eight router and placement bugs, planted on purpose, each made at least one of these tests fail.

## The honest cost

Private tracks cost area. The running example's two cells take 15 tiles each, 30 tiles in all, on a die of 23 × 11 = 253 tiles. A router that searched for paths and shared tracks would draw a smaller die.

I rejected the two obvious alternatives anyway, because each one saves area by taking on a way to fail. A maze router (Lee, 1961: for each net, a wave spreads out from one pin, tile by tile, until it reaches the other) draws shorter wires and smaller dies, but a net routed early can wall off a later one; then it needs rip-up and reroute, and "unroutable" becomes an error a user can hit. The left-edge channel router (Hashimoto and Stevens, 1971) packs nets onto shared tracks, but the constraints between pins on opposite sides of a channel can form cycles that need extra jogs, and its correctness depends on getting all of that right. At 15 gates, I'd rather pay in area than own a failure path. The README lists larger dies as a known limit.

## Layout, and the hook for `--break swap`

`src/lib.rs` puts the two physical stages together:

```rust,noplayground
{{#include ../../../src/lib.rs:layout}}
```

`layout` is placement then routing. `layout_with` lets a caller edit the placement in between. `--break swap` uses it to plant a wiring fault on purpose and show that LVS catches it, and LVS's own sweep, in the corruption-sweep chapter, uses it for every pair of labels it swaps. Both exchange the net labels of two pins a net arrives at (cell inputs or die outputs) *before* routing. The router wires every pin exactly as labelled, and `--break swap` plants a swap whose geometry stays legal, so DRC passes and only LVS can object. (In the sweep, DRC catches some swaps before LVS sees them, which still counts as caught.) That's the whole reason the router takes every pin's net from the placement and never from the netlist.

The test `router_follows_pin_labels` checks it on the running example: with the labels on the left-hand NAND's A and B pins swapped, the grid changes, and every pin is still connected to exactly the net on its label.

## How it's tested

The router module has 12 tests at commit `9c5f9d5`, and all of them pass. Besides the checks named above, `random_netlists_route_cleanly` runs one more, `gaps_are_compact`, which checks that placement and routing agree: the column next to a gap's west pins holds no track, and every other column of the gap holds exactly one.

A few small tests pin the grid itself. `side_bits_are_distinct_and_paired` checks that E, W, N and S are four separate bits, and that the masks built from them, `M1_SIDES`, `M2_SIDES` and `SIDES`, hold exactly the bits their names say. `at_is_none_one_past_each_edge` covers the edges of the die, down to a row so far south that `y * w` would overflow. The tiles sit in one flat vector, row after row, so a column one past the east edge would land on the first tile of the next row if nothing stopped it. `Grid::at` checks the column for that reason; a row past the south edge runs off the end of the vector, which already answers `None`.

## What's next

The router has drawn metal and stored nothing else. The next chapter reads that metal back: extraction works out what's connected from the side bits alone, and DRC checks the result against the wiring rules.
