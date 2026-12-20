# LVS: does the layout compute the formula?

DRC has confirmed that the router drew what it was asked to draw. That isn't the same as drawing the right thing. A NAND whose two inputs were wired to the wrong signals, with every wire clean and every via covered, passes DRC without a murmur. This chapter builds the second check a chip team runs before anything goes to the factory: **LVS**, layout versus schematic. It rebuilds a netlist from the drawn metal alone, then compares it with the netlist synthesis built and with the formula the user typed.

The code is in `src/lvs.rs`, with its negative tests in `src/lvs/negative.rs`, as of commit `5ac1963`.

## The schematic and the layout

On a chip team, the **schematic** is the netlist the designers agreed on: these gates, wired this way. The **layout** is the drawing the factory will build. LVS re-reads the drawing, rebuilds a netlist from the shapes, and compares the two. If they match, the masks build the circuit that was meant; if they don't, the report says which pin landed on the wrong wire.

tapeout's schematic is the netlist synthesis built, and behind it the formula itself. So LVS compares the drawing with both.

## Rebuilding the netlist from the metal

The easy check would be to ask the router what it connected, and that check could never fail. So LVS reads exactly two things from the layout: the **cells**, each of which says which gate it is and where its pins sit (a production extractor does the same when it recognises cell instances by their shapes), and the **extraction**, which says which component every pin landed on. From those, it builds a fresh netlist: one gate per cell, reading and driving the components its pins sit on.

What LVS never reads are the net labels on the placement's pins. That's the line between the two checkers. DRC judges the metal against those labels: "did the router draw what it was asked to draw?". LVS ignores them: "is what got drawn the formula?".

Extraction numbers components top to bottom and left to right, which has nothing to do with the numbers synthesis gave its nets. So LVS renumbers them in synthesis's order: the die inputs' components, in die-pin order, then each cell's output component in cell order, then anything left over, which only a broken layout has. Here's the heart of that renumbering:

```rust,noplayground
{{#include ../../../src/lvs.rs:renumber}}
```

On a correct layout the result isn't just equivalent to the synthesised netlist; it's **equal** to it, field for field: the same net ids, so the same display names. `extracted_netlist_equals_the_netlist_laid_out` checks that equality on every fixture netlist (the examples, the half adder and both full adders) and on 300 random ones. That equality is what lets the factory test, in the next chapter, run on the netlist read back from the metal without anything else noticing the switch.

## Two checks

Here's the entry point:

```rust,noplayground
{{#include ../../../src/lvs.rs:lvs}}
```

It runs two checks, because each one misses something the other catches.

`BLIND` is false in every build you can download; the [verify chapter](verify.md) explains the one build where it's true, made to show `verify` catching a broken LVS.

### Structural

The structural check walks the pins and checks that the drawing connects them the way the netlist does:

```rust,noplayground
{{#include ../../../src/lvs.rs:structural}}
```

It keeps a list of which netlist net claimed which component. A pin whose net hasn't claimed anything yet claims its component; a pin whose net already has a component must sit on that one; and no component may be claimed by two nets.

The order of the walk is a decision worth explaining. The walk starts with the die pins, inputs and then outputs, and only then reaches the cell pins, in cell order. That pins the nets the user named to their own metal before any cell is looked at, so a mistake on a cell is always reported at the cell pin that's wrong, in the user's names. (Two die pins on one piece of metal are caught at the second die pin, as `shorted_outputs_name_the_output_pin` shows below.) Take the fault we'll plant further down, where cell 0's pins A and B sit on each other's wires. Had the walk started with the cells, cell 0's pin A would have claimed `b`'s metal for `a` without complaint, and the report would have landed later, on die input `a`, a pin that sits exactly where it should.

The walk order has one consequence of its own. A pin can land on metal whose driver, another cell's output pin, the walk hasn't reached yet, so no net has claimed that metal. The check used to say "found no connection to it" there, which is false: the pin is wired, to the wrong net. Now it looks the metal up among the cells' output pins and names the other net that drives it. Die inputs never need that lookup, because the walk claims them before anything else. The words "no connection to it" remain for metal that nothing walked so far claims and no other net drives, such as one side of a cut wire. The H31 hostile review found the old wording on crossed swaps; `a_loop_is_its_own_functional_failure` below pins the new one.

### Functional

The functional check simulates the rebuilt netlist on every row of the formula's truth table and compares each output with the formula itself:

```rust,noplayground
{{#include ../../../src/lvs.rs:functional}}
```

The rows run over every input the *formula* names, not over the chip's pins, and the doc comment explains why that matters. Folding can legitimately remove an input, so a chip can have fewer pins than the formula has names. If the rows ran over the chip's pins, an input dropped by mistake would read as 0 everywhere, and `~a & (b^c)` built as a lone `XR2(b, c)` would pass. Running over the formula's inputs also compares the rows where the dropped input is 1. `missing_live_input_caught` plants exactly that mistake.

The row printed in the message is narrower than the rows compared. It names the die's inputs, plus any other input that changes the failing output on that row. A folded input like `c` in `a&b | c&0` has no pin and changes nothing, so it stays out, and the row never names an input folding removed; an input dropped by mistake stays in on any row where it changes the output, as it does on the first failing row of `missing_live_input_caught`. The H31 hostile review caught the old row printing `c=0` under a `--break swap`; `a_folded_input_stays_out_of_the_row` pins both halves.

With at most 4 inputs, that's at most 16 rows, so the functional check is a proof that the drawing computes the formula, not a sample.

`simulate` evaluates the gates once each, in list order. Synthesis lists every gate after the gates that drive it, so for its own netlist that's enough, but a drawn netlist is listed in cell order, and a label swapped before routing can wire a cell to a later cell's output. The H31 hostile review found exactly that: `--break swap` on `y=a&a; z=a&a` crosses the inputs of the two inverters, which changes nothing the chip computes, since both NANDs give `~a`. But cell 1 read cell 2's output before cell 2 had been evaluated, and the report claimed `output y is 1 at a=0, should be 0` on a chip that gives 0. So `functional` first sorts the drawn gates into an order `simulate` can use:

```rust,noplayground
{{#include ../../../src/lvs.rs:in_order}}
```

A swap can also wire a gate around to its own input. Then no order works: a gate that reads its own output has no value of its own, and in silicon it can hold either value or oscillate. I report that as a functional failure of its own, `functional: the drawn gates form a loop`, rather than simulate the loop and print whatever value fell out. The claim is only that the loop exists, not that the outputs are wrong. The H35 hostile review found that every loop a swap makes drives nothing, because each internal net has one reader and the swap takes it, and on some of them the outputs still compute the formula. `a_dead_loop_is_reported_though_the_outputs_are_right` pins one: `a|(a^b)` with the XOR's input `b` traded for its own output, where the outputs give `a|b`, the formula on every row. The structural half fails the chip either way. `swap_of_equal_gates_reports_no_false_functional_row` and `a_loop_is_its_own_functional_failure` pin the other two cases, and the panel's own checker, rerun on the fix, found every functional remark true on 1,926 planted swaps.

The same function has a second caller. `verify`, in Part III, runs it as its first check on the netlist synthesis built, before anything is drawn, so "the netlist computes the formula" is one walk in one place, whichever netlist it's asked about.

### Why both

- Swap the two inputs of a NAND, and the function doesn't change, because a NAND doesn't care which input is which. The functional check passes. But the drawing isn't the netlist that was asked for, and the same swap on a gate that does care would change the answer. Only the structural check sees it.
- The structural check compares the drawing with the netlist, and the netlist itself could be wrong for the formula. Only the functional check compares with the formula.

When the structural check fails but the functional one passes, the message says so, because that changes what the failure means: the chip still computes the formula, it just isn't wired the way the netlist says. When the whole difference is one swapped pair of inputs on a symmetric gate, the message names the gate:

```rust,noplayground
{{#include ../../../src/lvs.rs:symmetric}}
```

When both fail, the message carries both, the structural failure first and the functional one after it in brackets: the pin says where to look, and the row says the chip really computes something else, not just wired differently. Until commit `dea5ec8`, LVS stopped at the structural failure and dropped the row.

"The whole difference" is tested literally: swap the inputs of the earliest gate that differs back and compare the netlists entire. `swapped_pins_caught` checks the suffix for NAND and `swap_names_the_symmetric_gate` for NOR and XOR, and `two_swaps_still_compute_the_formula` checks that two swaps get only the plain "functional check passes".

## Seeing it catch something

`--break swap`, from Part III, crosses two wires before routing: on the running example, inputs `a` and `c` trade labels between the two NANDs. The router faithfully draws perfectly legal wires to the wrong pins. Here's the real output, from a build of commit `5ac1963` (the drawing and its key lines are left out):

```text
$ tapeout --no-color '(a&b)|~c' --break swap
planted: nets a and c swapped at cell 0 (ND2) pin A and cell 1 (ND2) pin B
DRC   pass     wiring rules: 0 violations
LVS   FAIL     structural: cell 0 (ND2) pin A: expected net a, found net c
               (functional: output out is 0 at a=1 b=0 c=0, should be 1)
ATPG  not run  the layout failed LVS
caught: the planted swap was found by LVS (structural and functional)
```

DRC passes, because the metal matches the labels the router was given. LVS catches it twice: at the exact pin, and at a row where the chip, which now computes `(c&b)|~a`, gives the wrong answer. `hero_break_blocks_word_for_word` in `src/plant.rs` pins those lines word for word. The swap the function can't see, a NAND's own two inputs, has its own test here: `swapped_pins_caught` pins `structural: cell 0 (ND2) pin A: expected net a, found net b` with `(functional check passes: NAND is symmetric)` after it.

## Why DRC runs before LVS

`signoff` in `lib.rs` runs DRC, and LVS only after DRC passes:

```rust,noplayground
{{#include ../../../src/lib.rs:signoff}}
```

A short makes two nets one piece of metal. LVS would report it as `expected net b, found net a`, with a wrong output on some row after it in brackets, which is true and useless; DRC says which nets touch, and on which tile. `signoff_runs_drc_before_lvs` checks that a shorted layout gets DRC's answer, never LVS's.

The order has a stronger consequence. Once DRC passes, pins with the same label share a component and pins with different labels never do. So the components are exactly the labels, and the netlist LVS rebuilds is exactly the netlist the labels describe. Through `signoff`, then, no edit to the metal alone can make LVS fail. An LVS failure always means one of two things: the labels themselves were wrong (the swap), or the netlist doesn't compute the formula (a synthesis bug). `drc_clean_edits_never_fail_lvs` checks that claim by trying every single-link and single-via edit on two layouts.

## How it's tested

The negative tests each plant one fault and check the exact line. Besides the ones above: `functional_mismatch_caught` checks the running example's layout against a different formula, `(a|b)|~c`, and expects `functional: output out is 0 at a=1 b=0 c=1, should be 1`; `lvs_alone_catches_an_open` hands LVS a layout with a cut wire directly, skipping DRC, and gets both halves, the pin with no connection and the row it gets wrong; and `shorted_outputs_name_the_output_pin` checks that the walk order reports a short between two outputs at the die pin, in the output's own name. `lvs_two_outputs` checks the half adder with both outputs compared on every row.

At commit `5ac1963` the LVS module has 16 tests, 4 in `lvs.rs` and 12 in `lvs/negative.rs`, and all of them pass, and CI passed on that commit on Linux, macOS and Windows.

## What's next

LVS proves the drawing computes the formula. It says nothing about any one chip that comes out of the factory. The next chapter is the factory test.
