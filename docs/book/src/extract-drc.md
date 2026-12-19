# Extraction and DRC: reading the metal back

The router has drawn metal and stored nothing else: no net names, no record of what it meant to connect. This chapter builds the two stages that read that metal back. **Extraction** works out which pieces of metal touch, from the side bits alone. **DRC**, design-rule checking, then judges what extraction found against six wiring rules. And because a checker that has only seen clean layouts has proved nothing, this chapter also builds the saboteur: one function that damages a layout on purpose, so the tests can show each rule firing.

The code is in `src/extract.rs`, `src/drc.rs`, `src/drc/negative.rs` and `src/corrupt.rs`, as of commit `947fa49`.

## What extraction is for

On a chip team, nobody believes the drawing tool about what it connected. The masks that go to the factory are only shapes, so before anything is checked, a tool called an **extractor** reads those shapes and works out which of them touch. Every set of shapes that touch each other, directly or through other shapes, is one piece of conducting metal: one electrical node, or in this code, one **component**. Which pins land on which component is the circuit the layout really builds, whatever the router meant to build.

tapeout's shapes are tiles, and the grid stores no net ids. That's the point of this stage: the router can't tell the checker what it meant, so the checker has to find out what it drew.

## The one definition of "touching"

Two neighbouring tiles touch on a layer only when both point at each other: the west tile's metal reaches its east side, and the east tile's metal reaches its west side. Think of each tile's metal as a strip that stops at the tile's edge unless its side bit says it reaches across. If only one strip reaches the shared edge, there's still a gap, and no current crosses a gap.

Each layer also has a direction: M1 runs east and west, M2 north and south. Here is the whole rule, in the one function that defines it for tapeout:

```rust,noplayground
{{#include ../../../src/extract.rs:link}}
```

`M1_SIDES` and `M2_SIDES` are the router's two masks, `E | W` and `N | S`: the sides each layer's metal may reach. So `runs & dir != 0` asks whether the layer runs that way at all, and `mutual` asks whether both tiles point at each other. A link needs both.

I could have said "either side bit is enough". Then a single stray bit would be a connection: one corrupted bit could silently join two nets, and the checker would report the result as wired, not as damaged. With the mutual rule, a lone bit joins nothing, and DRC reports it as a stub instead. In the same way, a bit that points the wrong way for its layer, such as `N` on M1, describes a shape the layer doesn't make, so `link` never follows it, even when the neighbour points back. The extractor and DRC both call this function, so no bit can be ignored by one and accepted by the other.

## Flood fill, with vias as one more edge

Every (tile, layer) pair that has metal is a **node**, numbered `(y * w + x) * 2 + layer`, with M1 as 0 and M2 as 1. Each node touches at most three others:

```rust,noplayground
{{#include ../../../src/extract.rs:touching}}
```

Its two neighbours along its layer's direction, when `link` says they touch, and the other layer of its own tile, when a via joins two layers that both carry metal. A node's two layers differ only in the lowest bit of its number, so `n ^ 1` crosses the via. A via with metal on only one layer joins nothing: there's nothing on the other end to land on.

Extraction is then one flood fill over the whole grid:

```rust,noplayground
{{#include ../../../src/extract.rs:extract}}
```

We scan the nodes in number order, which is the order (y, x, layer). At each node that has metal and no component yet, we start a new component and fill from it: pop a node off a stack, push every node it touches that isn't labelled yet, until the stack is empty. Then the scan carries on.

Three decisions are worth pointing out.

- **One fill, not one per layer.** Filling each layer separately and then merging through the vias would give the same components. Treating a via as one more edge of the same fill gets there in one pass, with no merge step.
- **Components are numbered in scan order.** Every node before the starting node is either empty or already in an earlier component, so numbering components as the scan meets them numbers them by their earliest tile. The same metal always gets the same numbers. For the running example, the five components come out as a, b, c, n3 and the output's net, in that order.
- **An explicit stack, never recursion.** A recursive fill goes one call deeper for every tile of a component, and on a big enough die that overflows the stack, which, as the parsing chapter showed, aborts the process. A `Vec` grows on the heap instead.

I kept union-find, the other textbook way to label components, out of this file on purpose. The corruption sweep in Part III checks the extractor against an oracle, and union-find is that oracle; it lives in `src/oracle.rs` (it moved there from `src/corrupt.rs` in `06d1c6f`). Two different algorithms agreeing on thousands of damaged layouts is evidence; the same algorithm written twice is not.

## Six rules

DRC takes the layout, the netlist (for display names only) and the extraction, and returns every violation, sorted by row, then column, then rule:

```rust,noplayground
{{#include ../../../src/drc.rs:drc}}
```

A commercial rule deck has thousands of rules, because shapes on a mask are arbitrary polygons. On tapeout's grid every wire is exactly one tile wide, and two wires can't overlap without being in the same tile, so most of those rules are settled by construction. What the grid can still get wrong comes down to six:

| Rule | Fires when | What it protects against |
|---|---|---|
| SHORT | one piece of metal touches pins of two or more different nets | two signals tied together: two gate outputs fight, and every input on the wire sees whichever wins |
| OPEN | one net is in two or more pieces, or a pin has no metal | a floating gate input: on a CMOS chip it drifts to whatever voltage it picks up |
| OBSTRUCTION | metal or a via on a cell's body, away from its pins | a wire touching the cell's own internal wiring |
| BOUNDS | a side bit points off the die | a wire running past the edge, where the wafer is sawn and nothing is made |
| DANGLING | a piece of metal that reaches no pin, or a side bit that isn't half of a real link | the trace of a wire that was half drawn or half erased |
| VIA | a via without metal on both layers | a plug that lands on nothing, so the join it was meant to make is missing |

As the crash course said, a production flow usually finds shorts and opens in the connectivity checks that go with LVS. tapeout checks them here, against the router's own pin labels, so that LVS keeps exactly one job.

### The labels come from the placement

Every pin's net comes from the placement, the labels the router was given, never from the netlist. So DRC answers "did the router draw what it was asked to draw?", and LVS, in the next chapter, answers "was that what the formula needs?". That split is what makes `--break swap` work: relabel two pins before routing, the router wires the new labels faithfully, DRC passes, and only LVS can object.

DRC also runs before LVS on purpose. LVS on a shorted layout would report a pin on the wrong net, `input b: expected net b, found net a`, which is true and useless; DRC can say which nets touch, and where.

### SHORT, and metal with no pin

These two are judged per component:

```rust,noplayground
{{#include ../../../src/drc.rs:rule_short}}
```

A component whose pins carry two or more nets is a SHORT, named by its two lowest net ids (`short_names_the_two_lowest_nets` puts three nets on one piece of metal and checks that). A component with no pin at all is a stub, DANGLING, reported at its earliest tile in scan order.

Where to report a short took me two tries. The first version reported it at the component's earliest tile in scan order too: predictable, and useless. A short merges two whole wires, so the merged piece's first tile can be anywhere along either of them. On the running example, `--break short` drew its `X` on the bridge at the left edge, and DRC said `SHORT at x=2 y=0`, the top of net `a`'s wire. The picture pointed at one place and the report at another, and a review agent working from a fresh clone read them as two locations.

So DRC now finds where the nets meet, the way a real DRC tool's short locator does:

```rust,noplayground
{{#include ../../../src/drc.rs:meeting}}
```

Every pin on the shorted piece starts a front carrying its net, and the fronts grow one link per round. Two fronts of the same net merge quietly; the first time a front steps onto a node held by another net, that link is the short. For a bridge between two wires, the fronts come down both wires at the same speed and meet in the middle of the bridge, which is where `--break short` puts its `X`. `prop_every_planted_fault_caught` checks that on every generated design: the DRC line names the tile the `X` is on.

### OPEN

OPEN is judged per net:

```rust,noplayground
{{#include ../../../src/drc.rs:rule_open}}
```

Every pin of a net must sit on the same component as the net's **source**, the pin that drives it. Which pin that is isn't obvious for every net, so the doc comment pins it down: a cell's output `Y` if one carries the label, else a die input, else, for a label only cell inputs carry, its earliest pin. If the source itself has no metal, the OPEN is reported at the source. Otherwise DRC takes the earliest pin, in pin order, that isn't on the source's component, and looks for the gap between that pin's piece and the source's:

```rust,noplayground
{{#include ../../../src/drc.rs:gap}}
```

A cut wire leaves two pieces of the same net on neighbouring tiles with no link between them, and a missing via leaves the same net on both layers of one tile in two pieces. Either way the gap is where the damage is, so that's where the OPEN goes. For a cut, `gap` returns the earlier of the two tiles in scan order, the north or west one, which is the tile `--break open` marks. It looks for the missing via before it looks sideways, and the comment in the code says why: the router can put two vias of one net side by side, and with the sideways check first, pulling the east one out was reported a tile west of the hole. When the pieces aren't next to each other (a whole stretch of wire is missing), there's no single place to point at, and the OPEN falls back to the broken pin. It's one violation per broken net, and `bare_pin_is_open` checks both a bare source and a bare sink; `cut_wire_is_open` and `remove_via_is_open` check the gap.

### OBSTRUCTION

```rust,noplayground
{{#include ../../../src/drc.rs:rule_obstruction}}
```

Any metal on either layer, or a via, on a tile of a cell's 5 × 3 rectangle that isn't one of that cell's own pins. One violation per tile.

### BOUNDS, half links and VIA

The rules one tile can break on its own:

```rust,noplayground
{{#include ../../../src/drc.rs:rule_edges}}
```

Every set side bit must be half of a real link, in the sense of `link`. A bit that points off the die is BOUNDS and nothing else. A bit whose neighbour doesn't point back is DANGLING. This is where the wrong-way bits from the extractor go: a wrong-way bit is never half of a real link, so it always lands here, as DANGLING, or as BOUNDS if it points off the die. So is a bit above the four sides, which names no direction at all. The result is an exact half-edge rule: every bit on the grid is either part of a link the extractor follows, or a violation. `stray_bits_are_reported` checks each case, including two wrong-way bits that point at each other, which must not short the nets on either side.

A via on a tile with no metal at all is VIA and nothing else (`via_on_empty_tile_is_via`): a via alone isn't a piece of metal, so it isn't a stub too.

## A checker needs a saboteur

DRC returning "0 violations" on everything the router draws looks the same whether DRC is right or never looks at anything. The only way to know it works is to damage a layout in a known way and watch it complain. Chip teams do the same with their rule decks: a library of deliberately broken layouts, one per rule, that every version of the checker has to flag.

`src/corrupt.rs` is that saboteur. There's exactly one function that changes a finished layout from outside the router:

```rust,noplayground
{{#include ../../../src/corrupt.rs:apply}}
```

Four kinds of edit, and one design idea behind them. The natural unit of metal isn't a bit but a **link**, the pair of bits that joins a tile to its neighbour. `Edit::Link` adds or removes both halves together, which is what adding or removing a short piece of wire does on a mask, so it can join or split metal but never leave half a link behind. Half links are still worth testing, so `Edit::SideBit` flips single bits, and `Edit::OffDie` adds a bit that points past the edge. `Edit::Via` drills or removes a via.

An edit that names a tile off the die does nothing. The callers generate edits by scanning around metal and near the edges, and making each of them clamp its coordinates beforehand would spread the same bounds check everywhere. Defining that case away in one place means `apply` can't fail and never panics. The grid's mutable access is crate-private, so a test can't poke tiles by hand and build a fault no real edit could make.

### The `--break` sites

Two of the faults `--break` will plant live here, next to the injector, so the negative tests and `--break` plant exactly the same thing.

```rust,noplayground
{{#include ../../../src/corrupt.rs:short_edits}}
```

The short bridges the two earliest die inputs with a strip of M2 down the die's west edge and a via onto each pin: two inputs tied together, the plainest short there is.

```rust,noplayground
{{#include ../../../src/corrupt.rs:open_edit}}
```

The open cuts the earliest wire that has room to be cut: the first M1 link, in scan order, between two tiles that are neither pins nor vias, or the first such M2 link if no M1 link qualifies. Cutting beside a via would leave the via with metal on one layer only, and DRC would rightly report VIA before OPEN; cutting beside a pin could strip it bare. Away from both, the only thing wrong is the break.

## Two drawings of one spec

The negative tests need a layout to damage, and I wanted the checker's tests not to depend on the router. If the checker and the router were wrong in the same way, a layout drawn by the router would hide it. So I drew the running example's layout by hand, tile by tile, from my placement and routing rules. That's in commit `4accdb8`, at 18:50:47 UTC on 18 December. The router didn't exist yet: its commit, `d1b61a0`, came at 18:53:24, on a separate branch.

Once both had merged, I compared them. The hand-drawn layouts of `(a&b)|~c` and `~(a|b)` turned out to be the router's layouts tile for tile: the same placement and the same metal on every tile. Commit `802b236` pins that with a test, `hand_drawn_layouts_match_the_router`. Two separate derivations of one spec that agree are worth more than either one alone.

## The negative tests

Each negative test plants one fault through `apply` and checks DRC's exact answer. Each one runs twice, on the hand-drawn hero and on the router's hero, so the checker's tests stay separate from the router while still covering exactly what `layout` produces. The coordinates are the running example's:

| Test | The fault | DRC must report |
|---|---|---|
| `cut_wire_is_open` | the `--break open` cut: the M1 link at (3, 0), on net a's top row | exactly `OPEN` at (3, 0), `net a is broken into separate pieces`: the gap the cut left |
| `bridge_is_short` | the `--break short` bridge between inputs a and b | exactly `SHORT` at (0, 6), `one piece of metal touches nets a and b`: the middle of the bridge, where the two nets meet |
| `remove_via_is_open` | the via at (2, 0), where a climbs onto its top row, is removed | exactly `OPEN` at (2, 0), the tile where the via was |
| `stray_metal_is_dangling` | a link on empty tiles far from any wire | exactly `DANGLING` at the link's tile |
| `wire_through_cell` | an M1 link across the left-hand NAND's body, at (8, 6) | `OBSTRUCTION` at (8, 6) and (9, 6), and `DANGLING` at (8, 6), since the piece reaches no pin |
| `off_die_bit_is_bounds` | a `W` bit off the die on input a's pin tile | exactly `BOUNDS` at (0, 5), and the pin stays connected |
| `via_without_m2_is_via` | a via on the earliest tile with M1 and no M2 | exactly `VIA` at (3, 0) |

The word "exactly" matters: these tests compare DRC's whole list, so a fault that set off a second, wrong rule would fail them too. I also ran the two `--break` faults on the router's layout of the synthesised hero, through the library, and got the same answers: `OPEN` at (3, 0), on the cut itself, and `SHORT` at (0, 6), in the middle of the bridge. Those are the tiles `--break` marks with its `X`.

The clean side matters as much. `clean_layouts_pass` runs DRC over the hand-drawn layouts, every fixture netlist, and the router's 500 random netlists, and expects no violations at all. `tracks_are_private` checks, on the same layouts, that every M2 track and every top-margin row is a single piece of metal, so no two nets share a track.

At commit `947fa49` the extraction module has 7 tests, the DRC module (with its negative tests) has 18, and the injector's module has 12. All of them pass, and CI passed on that commit on Linux, macOS and Windows.

## What's next

DRC has confirmed that the router drew what it was asked to draw. The next chapter asks whether that was the right thing to draw: LVS rebuilds a netlist from the components the pins landed on and compares it with the formula, pin by pin and row by row.
