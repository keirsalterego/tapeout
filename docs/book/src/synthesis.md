# Synthesis: from formula to gates

The parser hands over a tree. Synthesis turns that tree into a **netlist**: a list of gates, each reading some nets and driving one. It's the step the crash course did by hand when it rewrote `(a&b)|~c` as two NANDs. This chapter makes the program find that rewrite by itself, for any formula, and shows how the tests check that it never changes what the formula computes.

A note on order: I wrote synthesis after placement and routing, which ran in parallel on hand-built netlists. This book follows the data through the pipeline, not the calendar, so synthesis comes here.

The code is in `src/synth.rs`, as of commit `9c5f9d5`.

## Four cells, three of them inverting

tapeout's cell library has four gates: the three cheapest in CMOS, and XOR:

| Cell | Label | Computes |
|---|---|---|
| inverter | `INV` | NOT a |
| two-input NAND | `ND2` | NOT (a AND b) |
| two-input NOR | `NR2` | NOT (a OR b) |
| two-input XOR | `XR2` | a XOR b |

The crash course explained why: a single CMOS stage can only compute a function that falls, or stays put, when an input rises. NOT, NAND and NOR are such functions; AND and OR aren't, and each takes a second stage. So the library has no AND or OR cell, and synthesis has to think in inverted logic. XOR is the exception: whether raising one input raises its output depends on the other input, so an XOR cell makes both polarities of its inputs inside itself, which is why it's the largest of the four.

Here's the entry point. It runs two steps on each output, folding and then gate picking, and checks the size limit at the end:

```rust,noplayground
{{#include ../../../src/synth.rs:synth}}
```

## Step 1: fold the constants away

A formula may contain `0` and `1`, but the chip has no wire that carries a constant: the library has no tie cell (a cell that holds a wire at 0 or 1), and an input pin carries a signal, not a fixed value. So before any gate is chosen, constants are folded away with identities every programmer knows, and double negations go in the same pass:

```rust,noplayground
{{#include ../../../src/synth.rs:fold}}
```

Children fold before their parents, so one pass is enough, and every NOT goes through `not`, so no folded tree ever has two NOTs in a row. What comes out is either a single constant, or a tree whose every leaf is an input.

Folding before anything else has three consequences.

**An input can disappear.** `a & 0 | b & c` doesn't depend on `a`, so its netlist has only `b` and `c` as inputs: `ND2(b, c)`, then an `INV`. The chip can then have fewer pins than the formula has names, so every check that compares the two walks the rows of the formula's own inputs and maps each row onto the chip's pins (`project_row`). The parsing chapter's `eval` reads a missing name as 0, but no check leans on that: walking the chip's inputs instead would read an input synthesis wrongly dropped as 0 on every row, and a broken chip would pass.

**An output can turn out to be a constant or a bare input.** A chip for either would have no gate on it, so synthesis refuses both. For a bare input the error tells three cases apart: a formula that really simplified to the wire, the text `a` and nothing else, which usually means the shell ate the operators, and a name with anything around it, such as `(a)`, which can't be the shell's doing. Here are real runs from commit `9c5f9d5`, each exiting 1:

```text
$ tapeout '~~a'
error: output is just input a: nothing to fabricate
hint: it simplifies to input a; use a formula with a gate, e.g. 'a & b'
$ tapeout 'a'
error: output is just input a: nothing to fabricate
hint: if you typed & | ( ) unquoted, the shell ate them: tapeout '(a&b)|~c'
$ tapeout '(a)'
error: output is just input a: nothing to fabricate
hint: an output needs at least one gate; use a formula with a gate, e.g. 'a & b'
$ tapeout '1'
error: constant output (always 1): nothing to fabricate
hint: give it at least one input, e.g. 'a & b'
```

When the user named the output, the error names it too. With several outputs that says which one is at fault, and with one it repeats the name the user chose. Only a lone output called `out`, the default name, goes unsaid (`errors_name_a_named_output`, `named_outputs_name_the_culprit`):

```text
$ tapeout 'y = ~~a'
error: output y is just input a: nothing to fabricate
hint: it simplifies to input a; use a formula with a gate, e.g. 'a & b'
$ tapeout 's = a^b; co = a&0'
error: output co is always 0: nothing to fabricate
hint: it simplifies to always 0; use one whose output can change, e.g. 'a & b'
```

Removing `~~` during folding is what makes the `~~a` case work. Without it, `~~a` would reach the gate picker, cost nothing, and come out as a netlist whose output pin is its input pin.

**Folding only knows about constants.** `a | ~a` is always 1, but no folding rule sees that, so synthesis makes it two real gates, an `INV` and a `ND2` (`rejects_constant` pins the two gates). I said up front I wouldn't build tautology detection into synthesis, and it isn't there: the library's `run` builds and checks that chip and adds a note that the output is always 1. The command line reads the truth table before synthesis runs and refuses `a | ~a` the way it refuses `1`; the limits chapter has the details.

## Step 2: two polarities

Every node of the tree can be built in two **polarities**: positive, a wire carrying the node's own value, or negative, a wire carrying its complement. With inverting cells, negative is the cheap one for AND and OR: one NAND over a and b gives `~(a&b)`. De Morgan's laws build the positive form from the complements: `a & b = ~(~a | ~b) = NOR(~a, ~b)`.

So for each node I want two numbers: how many gates it takes to get its value onto a wire (pos), and how many to get its complement (neg). A node's two numbers depend only on its children's two numbers, so one pass from the leaves up computes them all. That's a dynamic program:

```text
node      pos                                   neg
input a   0 (the wire itself)                   1 (INV)
~x        x.neg                                 x.pos
x & y     1 + x.neg + y.neg  (NOR of the        1 + x.pos + y.pos  (NAND)
                              complements)
x | y     1 + x.neg + y.neg  (NAND of the       1 + x.pos + y.pos  (NOR)
                              complements)
x ^ y     1 + min(x.pos + y.pos,                1 + min(x.pos + y.neg,
                  x.neg + y.neg)                        x.neg + y.pos)
```

A NOT costs nothing by itself: it only swaps which polarity its operand has to deliver. XOR has two ways to make each polarity, because inverting both inputs of an XOR leaves its output alone, and inverting one flips it. Here's the table as code:

```rust,noplayground
{{#include ../../../src/synth.rs:dp_costs}}
```

### The INV fallback

The last lines of `plan` give every operator node a fallback: build the other polarity directly, then add one inverter.

```rust,noplayground
{{#include ../../../src/synth.rs:inv_fallback}}
```

Both fallbacks read the *direct* costs, and they can't both fire, because `neg + 1 < pos` and `pos + 1 < neg` contradict each other. So whenever one polarity falls back to an INV, the other is a direct gate, which is what keeps emission from bouncing between two inverters forever.

## The running example, by hand

For `(a&b)|~c`, from the leaves up:

```text
node       pos  neg   how
a, b, c     0    1    pos: the input wire;   neg: INV of it
a&b         2    1    neg: NAND(a, b);       pos: INV over that (2) beats NOR(~a, ~b) (3)
~c          1    0    c's two costs, swapped
(a&b)|~c    2    3    pos: NAND of the complements, 1 + 1 + 0;
                      neg: INV over pos (3) beats NOR(a&b, ~c) (1 + 2 + 1 = 4)
```

Then the choices are read back from the top. The output pin wants the formula's own value, so the root is built in positive polarity: a NAND over the complements of `a&b` and `~c`. The complement of `a&b` is its negative form, NAND(a, b). The complement of `~c` is just `c`, no gate. The result is `NAND(NAND(a, b), c)`, two gates. Mapping one cell to each operator (AND as NAND plus INV, OR as NOR plus INV, NOT as INV) would take five. The test `and_or_inv_example` pins this netlist exactly, net by net.

Within its rules (each operator becomes one gate that computes it in either polarity, with inverters added where they pay), the program finds the fewest gates for the tree it's given. It never rewrites the tree itself, so `a&(a|b)`, which equals `a`, still costs 3 gates.

## Emitting the gates

The costs say how; emission does it:

```rust,noplayground
{{#include ../../../src/synth.rs:emit}}
```

`emit` walks each root's tree from the top down, builds each node the way the plan chose for the polarity its parent asked for, and pushes a gate only after the gates of its operands: post-order, left operand before right. So the gate list is in topological order (every gate comes after the gates it reads), and each new gate's output net is simply the next free number. In the running example, inputs a, b and c are nets 0 to 2, the NAND over a and b drives n3, and the root drives n4.

The cost and the step that set it travel together in one value, so the choice emission follows is the same choice that set the cost; there's no second place where the decision could be made differently.

## Ties

When two choices cost the same, a fixed rule picks the winner, so a formula always gives the same gates, and the same drawing, on every machine. Every tie rule comes down to argument order in one small function:

```rust,noplayground
{{#include ../../../src/synth.rs:cheaper}}
```

A direct gate is always the earlier argument against the INV fallback, so it wins a tie. For XOR, the positive form keeps both operands as written, and the negative form inverts the right operand. The clearest case is `~(a^b)`, which costs 2 three ways: `XR2(a, INV(b))`, `XR2(INV(a), b)`, or `INV(XR2(a, b))`. The direct gate beats the fallback, and of the two direct forms the right operand is the one inverted. So synthesis emits `INV(b) → n2`, then `XR2(a, n2) → n3` (`xor_tie_inverts_right_operand`).

Ties are only ties, though. In `~(~a^b)`, inverting the left operand is free, because it's already `~a`, so the whole formula is one `XR2(a, b)`; always inverting the right operand would have cost 3 (`xor_inverts_whichever_operand_is_cheaper`).

## No sharing, and what it costs

In `~a&b | ~a&c` the subformula `~a` appears twice, and synthesis builds `INV(a)` twice:

```text
INV(a) → n3,  ND2(n3, b) → n4,  INV(a) → n5,  ND2(n5, c) → n6,  ND2(n4, n6) → n7
```

One shared inverter would save a gate. I don't share, on purpose, and the README lists it as a known limit. The full adder pays the same way: its sum and its carry both need `a^b`, and synthesis builds that XOR twice, once for each output. The test `no_gate_sharing` counts both: two inverters in the first formula, and three XOR cells in the full adder, the two of the sum and the carry's own copy of `a^b`.

(The two-way switch, `y = s&a | ~s&b`, has an inverter too, `INV(s)`, but that isn't a sharing cost: `~s` appears only once, and the inverter is simply how `~s` gets made. Building `~(~s&b)` as `NAND(INV(s), b)` costs 2, against 3 for the fallback.)

Three reasons not to share:

- **The dynamic program is exact because the formula is a tree.** A node's cost is its own gate plus its children's costs, and no two subtrees compete for a gate. Once one gate may feed two places, the best choice at one node depends on choices elsewhere, and covering a graph with shared nodes optimally is NP-hard in general. Classic technology mappers (the programs that choose library cells for a circuit), from Kurt Keutzer's DAGON (1987) on, cut the graph into trees and map each tree with a dynamic program like this one.
- **The cost is the true size.** The cost computed for a root is exactly the number of gates emitted for it, so the gate limit is checked against the real gate count. `generated_formulas_keep_their_function` compares the two on every random formula synthesis accepts.
- **Every gate output drives exactly one place.** Only inputs fan out, that is, feed more than one pin. That keeps the circuits simple to test, which matters for the factory-test chapter.

Outputs don't share either: each one is synthesised on its own, over the same input nets.

## The size limit

After emission, a design that needs more than 15 gates in total is refused. The limit counts the gates synthesis actually emits, after folding and after the cheapest form has been picked, so a formula that looks big but simplifies is fine. `gate_limit_is_fifteen` checks the edge: `~(a&b|c&d|a&c|b&d|a&d|b&c|a^d)` is exactly 15 gates and accepted, and without its outer NOT it is 16 and refused. The limit was 8 until the review panel after submission; "at least two of a, b, c, d", `a&b|c&d|a&c|b&d|a&d|b&c`, was refused at 13 gates then and builds now. From commit `48fd302`, exit code 1:

```text
$ tapeout 'a&b|c&d|a&c|b&d|a&d|b&c|a^d'
error: too large: 16 gates (max 15)
hint: drop a term (repeats count too); majority 'a&b | a&c | b&c' is 6 gates
```

## Simulating a netlist

The last piece computes every output of a netlist on one row of its truth table. The listing ends with its companion `project_row`, the mapping from step 1:

```rust,noplayground
{{#include ../../../src/synth.rs:simulate}}
```

It's one pass over the gates, front to back, with one `bool` per net. The gates are in topological order, so every gate's inputs already hold their values when its turn comes. Input `i` takes bit `i` of the row number, the same numbering `eval` uses, so the two can be compared row for row. Bit `k` of the result is output `k`.

`project_row` is what lets a check walk the formula's rows when the chip has fewer inputs. It takes a row over the formula's names and returns the row the netlist should see: for each input the netlist kept, it looks up that name's bit in the formula's row and, if it's on, adds the input's own power of two. Its doc test shows the case from step 1: for `a & 0 | b & c`, the formula's row a=1 b=0 c=1 becomes the chip's row b=0 c=1.

LVS runs `simulate` on netlists rebuilt from a drawn layout, which can be broken in ways a synthesised netlist never is. So nothing in it can panic: a net out of range reads as 0, a missing pin reads as 0, and a broken netlist just gives some fixed answer, which the comparison that called it reports as a mismatch. Each gate's logic is `GateKind::eval`, and `gate_kinds_compute_their_truth_tables` checks all four cells against their textbook truth tables on every input. The synthesis checks, LVS and the scalar fault simulator all bottom out there. The bit-parallel fault simulator in the factory-test chapter writes the same four functions as operations on whole words, and `prop_fault_sim_matches_literal_injection` holds it to the scalar one's answers.

## How the tests check synthesis

Synthesis is the stage where a mistake changes what the chip computes, so its tests compare it against two things it didn't produce.

**The formula itself.** `generated_formulas_keep_their_function` draws 500 random formulas, with the same seeds and sizes the property tests use. For every one synthesis accepts, the netlist must keep its ordering invariants and `simulate` must equal `eval` on every row. For every one it refuses, the formula must really be the constant or the wire the error names, checked by evaluating it on every row. The commit that added it, `0cfd8b2`, reported 438 accepted, 33 constant, 16 wires and 13 too large. The generator's seeds changed later (`0d9b0d6`), and at commit `9c5f9d5` the same 500 draws give 436 accepted, 34 constant, 19 wires and 11 too large. The test also fails unless more than half are accepted, so it can't pass by refusing everything.

**A second reading of the spec.** Placement and routing were written before synthesis existed, so their tests needed netlists from somewhere: nine of them, derived by hand from my synthesis rules, gate by gate (the six example formulas, a half adder and the two full adders). Once synthesis merged, `synth_matches_hand_fixtures` required it to build every one of those nine exactly: every gate, every pin order, every net number. They agree on all nine. If a tie rule ever changes, this is where two readings of the spec will disagree.

Two more tables pin specific answers. `dp_gate_counts` lists the gate counts the program must reach: 2 for the running example, 4 for the two-way switch, 6 for majority, 5 for `a&~b|c^d`, 13 for "at least two of four", and `TooLarge` with 16 gates for the formula above. `preserves_function_examples` compares `simulate` with `eval` on an XOR, a NOR, a four-input mix of NAND, XOR and INV, and the six examples.

The commit that added synthesis records one more check on the tests themselves: a bug planted in each rule made a test fail, and two rules, the XOR side choice and the exact gate limit (8 then), needed one more test each before that was true.

At commit `9c5f9d5`, the synthesis module has 22 tests, and all of them pass.

## What's next

Synthesis hands over a netlist with every gate and net numbered. The next chapter, placement, gives each of those gates a spot on the die.
