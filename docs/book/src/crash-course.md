# A crash course in chip design

This chapter is the background for the rest of the book. It assumes you know what a bit is and nothing about hardware. We'll go from truth tables down to transistors, back up through gates, cells and layouts, through the two checks every layout goes through, and out to the factory, where every chip that's made gets tested for defects. One formula comes with us the whole way: `(a&b)|~c`.

Everything in this chapter is done by hand. The rest of the book teaches the program to do it.

The ideas here are standard, and none of them are mine. Where I state a fact you might want to look up, I point to a textbook that covers the area: Weste and Harris, *CMOS VLSI Design*, for transistors, gates and layout, and Abramovici, Breuer and Friedman, *Digital Systems Testing and Testable Design*, for faults and tests.

## Signals and truth tables

A digital circuit works on signals that have two values, 0 and 1. A boolean function takes some input signals and produces an output signal. Because each input has only two possible values, we can write a whole function down as a table with one row for every combination of inputs. That's a truth table.

tapeout's formulas use four operators:

| Operator | Name | The output is 1 when |
|---|---|---|
| `a & b` | AND | both inputs are 1 |
| `a \| b` | OR | at least one input is 1 |
| `a ^ b` | XOR | exactly one input is 1 |
| `~a` or `!a` | NOT | the input is 0 |

Here are the three two-input operators side by side:

```text
a b │ a&b  a|b  a^b
────┼──────────────
0 0 │  0    0    0
0 1 │  0    1    1
1 0 │  0    1    1
1 1 │  1    1    0
```

When a formula mixes operators, `~` binds tightest, then `&`, then `^`, then `|`. That's the same order C and Rust use for their bitwise operators, so `a | b & c` means `a | (b & c)`. Brackets override it, as usual.

Now the running example. Writing the inputs in the order a, b, c and counting up in binary, the truth table of `(a&b)|~c` is:

```text
a b c │ a&b  ~c │ (a&b)|~c
──────┼─────────┼─────────
0 0 0 │  0    1 │    1
0 0 1 │  0    0 │    0
0 1 0 │  0    1 │    1
0 1 1 │  0    0 │    0
1 0 0 │  0    1 │    1
1 0 1 │  0    0 │    0
1 1 0 │  1    1 │    1
1 1 1 │  1    0 │    1
```

You can read the function straight off the table. When c is 0, the output is 1 whatever a and b are. When c is 1, the output is just a&b.

Three inputs give 2^3 = 8 rows, and every extra input doubles the table. Keep that doubling in mind; it comes back at the end of the chapter. From here on I write an input pattern as three digits in the order a b c, so `101` means a = 1, b = 0, c = 1.

## Gates and netlists

A gate is a small circuit that computes one boolean function. A net is one connected wire: it carries a single signal from the place that produces it to every place that uses it. A circuit described as a list of gates, plus which net each gate's pins connect to, is called a netlist.

Every circuit tapeout builds is a netlist of gates with no loops in it. Its output depends only on the inputs at that moment, with no memory of earlier ones. That kind of circuit is called combinational logic.

The most direct netlist for the running example uses one gate per operator:

```text
          ┌─────┐
  a ──────┤     │
          │ AND ├───┐    ┌────┐
  b ──────┤     │   └────┤    │
          └─────┘        │ OR ├──── out
          ┌─────┐   ┌────┤    │
  c ──────┤ NOT ├───┘    └────┘
          └─────┘
```

That's three gates and six nets: the three inputs, the AND's output, the NOT's output, and `out`, the output of the whole circuit. When one net feeds more than one gate input, we say it fans out. Nothing in this circuit fans out, but in the two-way switch `y = s&a | ~s&b`, the net `s` goes to two places.

## Transistors as switches

Almost all digital chips made today use CMOS, short for complementary metal–oxide–semiconductor. Its building block is the MOSFET (metal–oxide–semiconductor field-effect transistor). For logic, you can treat a MOSFET as a switch controlled by a voltage. The terminal that controls it is called its gate, an unlucky name clash with logic gates, so from here on I say "transistor gate" when I mean that terminal.

CMOS uses two kinds:

- an **NMOS** transistor conducts (the switch is closed) when its transistor gate is 1;
- a **PMOS** transistor conducts when its transistor gate is 0.

A CMOS logic gate is built from two networks of these switches. The **pull-up network**, made of PMOS transistors, sits between the output and the supply, which is logic 1. The **pull-down network**, made of NMOS transistors, sits between the output and ground, which is logic 0. The two networks are built as mirror images of each other, so that for every input pattern exactly one of them conducts. The output is always driven to 1 or to 0, never both and never neither. A useful side effect is that, once the inputs have settled, there is no path from supply to ground, so apart from leakage, a CMOS gate draws power mainly when it switches.

Why PMOS at the top and NMOS at the bottom? An NMOS transistor passes a strong 0 but only a weak 1, and a PMOS transistor passes a strong 1 but only a weak 0. So each kind goes where its strength is needed.

These are static CMOS gates, the ordinary kind, and the only kind in this book. Weste and Harris cover these circuits in detail.

### The inverter: 2 transistors

```text
          supply (1)
              │
           [P  a]        PMOS: on when a = 0
              │
              ├──────── y
              │
           [N  a]        NMOS: on when a = 1
              │
          ground (0)
```

When a = 0 the PMOS conducts and the NMOS doesn't, so y is pulled to 1. When a = 1 it's the other way round, and y is pulled to 0. So y = ~a, with two transistors.

### NAND: 4 transistors

```text
              supply (1)
          ┌───────┴───────┐
       [P  a]          [P  b]      PMOS in parallel:
          └───────┬───────┘        either one pulls y up
                  │
                  ├──────── y
                  │
               [N  a]              NMOS in series:
                  │                both must be on to pull y down
               [N  b]
                  │
              ground (0)
```

The two NMOS transistors are in series, so the output is pulled down to 0 only when a = 1 and b = 1. In every other case at least one input is 0, so at least one of the parallel PMOS transistors is on and pulls the output up to 1. That makes y = ~(a & b): NOT-AND, or NAND.

### NOR: 4 transistors

NOR is the mirror image: PMOS in series, NMOS in parallel.

```text
              supply (1)
                  │
               [P  a]              PMOS in series:
                  │                both must be on to pull y up
               [P  b]
                  │
                  ├──────── y
                  │
          ┌───────┴───────┐
       [N  a]          [N  b]      NMOS in parallel:
          └───────┬───────┘        either one pulls y down
              ground (0)
```

The output is pulled up to 1 only when a = 0 and b = 0. Otherwise one of the NMOS transistors pulls it down. So y = ~(a | b): NOT-OR, or NOR.

## Why an AND costs more than a NAND

Look again at the pull-down network. NMOS transistors switch on when an input rises to 1, and when they do, they connect the output to 0. Raising an input can only ever turn an NMOS transistor on and a PMOS transistor off. So in a single static CMOS stage, raising an input can pull the output down or leave it where it was, but it can never push the output up. Every single-stage static CMOS gate is inverting.

AND does the opposite: raising a can take the output from 0 to 1. So no single stage computes AND. The cheapest way to build one is a NAND followed by an inverter: 4 + 2 = 6 transistors, and two stages for the signal to pass through instead of one. OR is the same story: a NOR and an inverter, 6 transistors.

That's why NAND and NOR are the cheap two-input gates, at 4 transistors each. You can't do a two-input gate of this kind with fewer, because every input has to drive at least one NMOS transistor (to take part in pulling down) and at least one PMOS transistor (to take part in pulling up).

XOR is more expensive. Raising a can push XOR's output either way, depending on b, so a single stage can't compute it from a and b alone. It needs the inverted inputs as well, and more transistors than a NAND or a NOR.

## Rewriting the running example in NANDs

If NANDs are cheap, it pays to write a formula in terms of them. The tool for that is De Morgan's laws:

```text
~(x & y)  =  ~x | ~y
~(x | y)  =  ~x & ~y
```

Call the AND part x, so the formula is `x | ~c`. Take the upper law, put ~x in place of x and c in place of y, and read it from right to left: `~~x | ~c = ~(~x & c)`. Two NOTs cancel, so the left side is `x | ~c`, our formula. And `~x` is `~(a & b)`, which is a NAND of a and b. Putting those together:

```text
(a&b) | ~c   =   ~( ~(a&b) & c )   =   NAND( NAND(a, b), c )
```

Two NAND gates and nothing else:

```text
          ┌──────┐
  a ──────┤      │
          │ NAND ├──── n3 ───┐   ┌──────┐
  b ──────┤      │           └───┤      │
          └──────┘               │ NAND ├──── out
  c ─────────────────────────────┤      │
                                 └──────┘
```

I've called the wire between the two gates `n3`, because that's the name tapeout will give it: the inputs a, b and c are nets 0, 1 and 2, so the next net is number 3. The output is called `out`, tapeout's name for an output you haven't named.

Never trust an algebra step you haven't checked, so here's the truth table of the two-NAND circuit next to the formula:

```text
a b c │ n3 = NAND(a,b) │ out = NAND(n3,c) │ (a&b)|~c
──────┼────────────────┼──────────────────┼─────────
0 0 0 │       1        │        1         │    1
0 0 1 │       1        │        0         │    0
0 1 0 │       1        │        1         │    1
0 1 1 │       1        │        0         │    0
1 0 0 │       1        │        1         │    1
1 0 1 │       1        │        0         │    0
1 1 0 │       0        │        1         │    1
1 1 1 │       0        │        1         │    1
```

Every row matches.

Now count the cost in CMOS. The one-gate-per-operator netlist is an AND (a NAND and an inverter, 6 transistors), a NOT (2) and an OR (a NOR and an inverter, 6). Built in CMOS, that's five gates (NAND, inverter, inverter, NOR, inverter) and 14 transistors. The NAND form is two gates and 8 transistors, for exactly the same function.

That's the job of **synthesis**: turning a formula into a netlist that computes the same function from fewer, cheaper gates. The part of it that picks gates from a fixed set is called technology mapping. tapeout's set has four gates: the inverter, a two-input NAND, a two-input NOR and a two-input XOR, and it measures cost by counting gates. The synthesis chapter shows how it finds `NAND(NAND(a, b), c)` without being told.

## Standard cells

Drawing every gate from transistors, for every design, would be slow and easy to get wrong. So chip designers use a **standard cell library**: a set of gates, each drawn once as a small piece of layout, checked once, and measured once for its delay and power. All the cells in a library have the same height, so they can be lined up in rows that share power and ground rails along their top and bottom edges. A production library holds many cells: many functions, and the same function in several sizes, because bigger transistors drive long wires faster.

A chip's logic is then mostly cells and the wires between them. To the steps that come next, a cell is a black box: they only need its outline and the positions of its pins.

In tapeout a cell is a small rectangle of grid tiles with its pins on its edges, and the gate inside is a black box too. Its library has one cell for each of the four gates listed above. That black box is one of tapeout's honest limits: every check trusts that a NAND cell computes NAND. The chapter "What a pass does not mean" comes back to it.

## From formula to layout

A chip is built in layers on a slice of silicon. The transistors are at the bottom. Above them are layers of metal wiring, separated by insulator. A **via** is a small vertical plug that connects two neighbouring metal layers. Production processes stack many metal layers, and each layer has a preferred direction, usually alternating between horizontal and vertical from one layer to the next, so that wires on neighbouring layers can cross each other freely.

Getting from a formula to a layout takes three steps:

1. **Synthesis**: the formula becomes a netlist of library cells. We just did that by hand.
2. **Placement**: each cell gets a position on the die, the rectangle of silicon the design occupies. A good placement puts connected cells near each other, so the wires between them are short and don't all crowd into one area.
3. **Routing**: the metal gets drawn. For each net, routing finds a path through the metal layers that joins every pin on that net, without touching any other net's metal.

tapeout's die is a grid of tiles with two metal layers. The lower layer runs only horizontally and the upper layer only vertically, and a via joins them inside one tile. Where a horizontal wire crosses a vertical one without a via, they don't connect: they're on different layers. tapeout will draw the two cases like this:

```text
        │                   │
   ─────┼─────         ─────●─────
        │                   │

   a crossing:          a via:
   two nets, no         one net, the two
   connection           layers joined
```

For the running example, placement puts the NAND that drives `n3` to the left of the NAND that drives `out`, because it feeds it. The inputs come in at the die's left edge and the output leaves at its right edge. Routing then joins a and b to the left NAND, `n3` and c to the right one, and the right NAND's output to the `out` pin. The placement and routing chapters show the routed grid, tile by tile.

## Checking the layout: DRC

Before a layout goes to the factory it's checked twice. One check is **DRC**, design-rule checking.

Every manufacturing process comes with rules about what it can make reliably: the minimum width of a wire, the minimum space between two wires, how far metal has to extend past the edge of a via, and many more. DRC checks every shape in the layout against those rules. The rules are about shapes only. DRC doesn't need to know what the circuit is supposed to do.

tapeout's grid has no widths or spacings to get wrong, because every wire is exactly one tile wide. So its DRC checks the rules a grid can break instead, all read from the metal and the pins:

- **short**: one connected piece of metal touches the pins of two different nets;
- **open**: the pins of one net are spread over pieces of metal that don't touch;
- **obstruction**: metal runs through the body of a cell;
- **bounds**: a wire runs off the edge of the die;
- **dangling**: a stub of wire connects to nothing;
- **via**: a via is missing its metal on one of the two layers.

In a production flow, shorts and opens are usually reported by the next check, LVS, rather than by DRC. tapeout's DRC reports them itself, alongside the other wiring rules. The chapter on extraction and DRC has the details.

## Checking the layout: extraction and LVS

The other check asks a different question: does the layout compute the circuit it's meant to?

It starts with **extraction**: reading the layout back as a circuit. Working from the shapes alone, extraction finds which pieces of metal touch, which vias join which layers, and so which pins share a net. The result is a netlist recovered from the geometry.

**LVS**, layout versus schematic, compares that recovered netlist with the intended one, the schematic. If the router connected a wire to the wrong pin, the recovered netlist has a different shape, and LVS fails.

tapeout's LVS makes two comparisons:

- **structural**: every pin of every cell is on the net it should be on;
- **functional**: the recovered netlist is simulated on every input pattern and compared with the formula. A production chip has far too many input patterns for that. tapeout has 16 at most.

They catch different mistakes, which is why I want both. Swap the two input wires of a NAND, so pin A carries b and pin B carries a. The structure is now wrong, but NAND doesn't care about the order of its inputs, so the function is the same on every row: the structural check catches the swap and the functional check can't. The functional check, in turn, compares the layout with the formula itself, not with the netlist synthesis produced. If synthesis ever got the function wrong, a layout that faithfully copies its netlist would pass the structural check and fail this one.

One design decision matters a lot here. tapeout's grid stores only metal and vias, never the name of the net a wire belongs to. Extraction can't copy the router's answer, because there's no answer stored to copy. It has to work out every connection from the geometry, the way a production extractor reads shapes.

## Making chips, and how they fail

When a design is finished, it goes through **tape-out**: the layout is handed over and turned into a set of masks, which the factory uses to build the chip layer by layer on a silicon wafer, many copies at once.

Not every copy comes out right. A speck of dust can bridge two wires or break one. Some chips come out defective, and a defective chip must not be shipped. So every chip is tested: a tester applies input patterns to its pins and compares what comes out with the expected values. Any mismatch, and the chip is thrown away.

Physical defects come in endless varieties, so test engineers reason with a model instead. The most widely used one is the **single stuck-at fault** model:

- a fault is one net that is stuck at 0 or stuck at 1, whatever the gate driving it is trying to do;
- there is one fault at a time; that's the "single".

It's a model, not a description of the physics. It has lasted because it's simple, because the number of faults grows only in proportion to the size of the circuit, and because a test set that catches every single stuck-at fault also catches many defects that aren't stuck-at faults.

Where a net fans out, the model also counts each branch separately. A fault on one branch, the piece of wire going into one particular gate input, affects only that gate. A fault on the whole net is a **stem** fault, and a fault on one branch is a **branch** fault. The running example has no fan-out, so all of its faults are stem faults.

If you test software, this will feel familiar. A stuck-at fault is a mutant of the circuit, and a test input kills it if the output changes. A fault that no input can detect is an equivalent mutant.

### The running example's ten faults

The two-NAND circuit has five nets (a, b, c, n3 and out), and each can be stuck at 0 or at 1, so it has ten faults. I name them `net/value`: `a/0` is net a stuck at 0. An input pattern **detects** a fault when the faulty circuit's output differs from the good circuit's output on that pattern.

Here's one worked by hand. Take `n3/0`. With n3 stuck at 0, the second NAND sees a 0 on one input, so `out = NAND(0, c) = 1` on every pattern. The good circuit gives 0 on `001`, `011` and `101`, so those three patterns detect `n3/0`.

Here's another. Take `a/1`. With a forced to 1, `n3 = NAND(1, b) = ~b`, and `out = NAND(~b, c) = b | ~c` by De Morgan. Compare that with the good function `(a&b)|~c`: they differ only when c = 1, b = 1 and a = 0. So `011` is the only pattern that detects `a/1`.

Doing that for all ten gives this table. The middle column is what the faulty circuit computes instead of `(a&b)|~c`.

| Fault | The faulty circuit computes | Detected by |
|---|---|---|
| `a/0` | `~c` | `111` |
| `a/1` | `b \| ~c` | `011` |
| `b/0` | `~c` | `111` |
| `b/1` | `a \| ~c` | `101` |
| `c/0` | `1` | `001` `011` `101` |
| `c/1` | `a & b` | `000` `010` `100` |
| `n3/0` | `1` | `001` `011` `101` |
| `n3/1` | `~c` | `111` |
| `out/0` | `0` | `000` `010` `100` `110` `111` |
| `out/1` | `1` | `001` `011` `101` |

Every fault is detected by at least one pattern, so all ten are catchable.

That isn't always the case. Build `a & (a | b)` from an AND gate and an OR gate. Its output is just a: if a is 0 the AND gives 0, and if a is 1 then `a | b` is 1 and the AND gives 1. Now let the wire carrying `a | b` be stuck at 1. The output becomes `a & 1`, which is a, exactly what the good circuit gives on every pattern. No input can tell the two apart, so no test can catch this fault. Such a fault is called **redundant**, or undetectable. Both faults on b are redundant too, since b never affects the output at all. tapeout lists redundant faults separately, instead of counting them as caught or dropping them quietly. That's why its verdict line says "catchable".

## Test generation, and why the factory wants the fewest tests

Every pattern a tester applies takes time on an expensive machine, and it's applied to every chip that's made. So the factory wants a test set that catches every catchable fault with as few patterns as possible.

Why not just apply every pattern? Because of the doubling. A block of logic with 64 inputs has 2^64 input patterns. At a billion patterns a second, applying all of them would take more than 580 years. A good test set for the single stuck-at model is tiny by comparison.

Finding such a set is called **ATPG**, automatic test pattern generation. Production tools work on circuits far too large to try every pattern, so they search. Classic algorithms such as Roth's D-algorithm and Goel's PODEM take one fault at a time and build a pattern that drives the faulty net to the opposite of its stuck value and carries the difference through to an output. Fault simulation then finds which other faults that pattern happens to catch, and those are crossed off the list. Choosing the fewest patterns that cover every fault is a set-cover problem, which is NP-hard in general, so production tools aim for small test sets rather than the smallest.

tapeout's designs are small enough to skip the search entirely. With at most 16 input patterns, it simulates every fault on every pattern, which is exhaustive fault simulation, and then finds the exact minimum by trying sets of patterns. That's what ATPG means in tapeout's output: exhaustive fault simulation plus an exact minimum test set.

### The running example's minimum test set, by hand

Go back to the table and look for faults that only one pattern detects.

- `111` is the only pattern that detects `a/0`, `b/0` and `n3/1`. Every complete test set has to contain `111`.
- `011` is the only pattern that detects `a/1`. Every complete test set has to contain `011`.
- `101` is the only pattern that detects `b/1`. Every complete test set has to contain `101`.

So three patterns are forced. Between them they detect `a/0`, `b/0`, `n3/1` and `out/0` (all through `111`), `a/1` (through `011`), `b/1` (through `101`), and `c/0`, `n3/0` and `out/1` (through `011` or `101`). That's nine of the ten. The one left is `c/1`, which only `000`, `010` and `100` detect, and none of the forced three is among them. So a fourth pattern is needed, and any one of those three will do.

The minimum is four patterns, for example `000`, `011`, `101` and `111`. No set of three can work: every complete set contains the three forced patterns, so the only three-pattern candidate is those three, and they miss `c/1`. That's the introduction's last line: `4 tests catch all 10 catchable stuck wires; no 3 can`.

There are three equally small sets, one for each choice of the fourth pattern. tapeout always picks the same one, by a fixed rule that the factory-test chapter explains. For a circuit with 8 input patterns, testing half of them is a modest saving. For the 64-input block above, the gap between all patterns and a small test set is the gap between centuries and a moment.

### Two results from the textbooks

For single gates, these hand calculations have closed-form answers. That matters to me: they're answers tapeout's tests can be compared against that I didn't compute myself.

A two-input NAND, with inputs a and b and output y, has six faults: `a/0`, `a/1`, `b/0`, `b/1`, `y/0` and `y/1`. Write patterns as two digits in the order a b. Each of `a/0`, `b/0` and `y/1` leaves the output stuck at 1, so all three are detected only by `11`, the one pattern where a good NAND outputs 0. (Faults that leave the circuit computing exactly the same wrong function, like these three, are called equivalent.) `a/1` turns the output into ~b, so only `01` detects it; by symmetry only `10` detects `b/1`. And `y/0` is detected by any pattern where a good NAND outputs 1, which `01` and `10` both are. So a two-input NAND needs exactly three tests, `11`, `01` and `10`, and the fourth pattern, `00`, adds nothing.

The same argument works for an AND gate with n inputs. The all-ones pattern is the only one that detects any input stuck at 0, and the output stuck at 0. For each input, the pattern with that input at 0 and every other input at 1 is the only one that detects that input stuck at 1. That's n + 1 patterns, all forced, and together they also catch the output stuck at 1. So an n-input AND needs exactly n + 1 tests. The mirror-image argument, with the roles of 0 and 1 swapped, gives the same count for an n-input OR.

These are standard results. For a fuller treatment of faults and test generation, Abramovici, Breuer and Friedman's *Digital Systems Testing and Testable Design* is a classic textbook. The factory-test chapter checks tapeout against both results.

## The whole path, once more

Here's every step side by side: what it means in a production flow, and what tapeout does instead.

| Step | In a production flow | In tapeout |
|---|---|---|
| Synthesis | hardware description code (Verilog or VHDL) becomes a netlist of library cells | a formula becomes a netlist of inverter, NAND, NOR and XOR cells |
| Placement | every cell gets a position, often millions of them | each cell gets a spot on a grid, in a column for its logic level |
| Routing | wires on many metal layers | wires on two layers, one horizontal and one vertical, joined by vias |
| Extraction | shapes become a netlist | grid tiles become a netlist; the grid stores no net names |
| DRC | the factory's geometric rules | the connection rules a grid can break |
| LVS | the recovered netlist against the schematic | structural, plus functional on every input pattern |
| Test generation (ATPG) | search plus compaction, for a small test set | exhaustive fault simulation plus an exact minimum test set |

## What's next

That's all the chip design the rest of the book needs. The next chapter starts the build: an empty project, the lints from the rules chapter, CI on three operating systems, and a release pipeline, all in place before the parser's opening line of code.
