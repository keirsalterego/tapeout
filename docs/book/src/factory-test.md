# The factory test: stuck wires and the smallest test set

DRC and LVS prove that the drawing is right. They say nothing about any one chip that comes out of the factory. This chapter builds the last stage that decides anything: the factory test. It lists every way a single wire can be stuck, finds every input row that would expose each one, and then picks the fewest rows that expose them all, proving no smaller set does.

The crash course did all of this by hand for `(a&b)|~c` and got 10 faults and 4 tests. Here's the program agreeing. These are the lines under the drawing and its key, from a build of commit `9c5f9d5`; the first and the last are this chapter's:

```text
tests (a b c): 000 101 011 111
DRC   pass  wiring rules: 0 violations
LVS   pass  the drawn chip computes your formula (pins + 8/8 rows)
ATPG  pass  factory test: 4 tests catch all 10 catchable stuck wires; no 3 can
```

The code is in `src/atpg.rs`, as of commit `9c5f9d5`. ATPG stands for automatic test pattern generation; in tapeout it means exhaustive fault simulation plus an exact minimum test set, and the rest of this chapter is what that phrase means.

## The fault list

A chip that comes out of the factory with a defect is broken however good its design was, so every die is tested: a machine drives its input pins and compares its output pins with what a good chip gives. Test engineers reason about defects with the single stuck-at model the crash course introduced: one net behaves as if tied to 0 or to 1. The model goes back to R. D. Eldred's work in 1959, and it's still the baseline that test coverage is quoted against.

The crash course left one detail for later: **fan-out**. A net with several readers is a small tree of metal, a **stem** leaving its driver and a **branch** into each reader. A defect on the stem changes what every reader sees; a defect on one branch changes only that reader. Those are different faults, often caught by different rows. On a net with one reader, the stem and its only branch are the same wire, and listing both would count one fault twice. So the fault list is:

```rust,noplayground
{{#include ../../../src/atpg.rs:fault_list}}
```

A stem fault on every net, inputs then gate outputs, and then a branch fault on every gate input whose net has two or more readers, each site stuck at 0 and then at 1. Faults are named the way a person reads the drawing:

```rust,noplayground
{{#include ../../../src/atpg.rs:fault_name}}
```

A stem by its net (`a/0`, `n3/1`, `out/0`), a branch by its cell and pin (`c1.A/0` is pin A of cell 1 stuck at 0). In `a&b | a&c`, input `a` feeds two gates, so it gets a branch fault on each, and `fanout_branches_listed` checks exactly that.

The list is built on the netlist LVS rebuilt from the metal, not the one synthesis meant, so the test is for the chip as drawn. LVS has already proved the two are equal, so nothing changes except where the trust comes from.

The limits bound the list. At most 4 inputs and 15 gates make at most 19 nets, so 38 stem faults, and at most 30 gate inputs, so 60 branch faults: 98 at most, which is why one row's caught faults fit in a 128-bit word.

## All 16 rows at once

To find the rows that catch a fault, the program simulates the circuit with the fault in it and compares the outputs with the good circuit's. One row at a time would work, but there are at most 16 rows, and a `u16` has 16 bits. So one word can hold a net's value on every row at once: bit `r` is the value on row `r`. Input `i` is 1 on the rows whose bit `i` is set, so `a` is `0xAAAA`, `b` is `0xCCCC`, `c` is `0xF0F0` and `d` is `0xFF00`. A NAND of two such words is `!(x & y)`: an AND and a NOT compute the gate on all 16 rows at once.

```rust,noplayground
{{#include ../../../src/atpg.rs:simulate_rows}}
```

The code builds each input's word as a sum, one power of two per row where the input is 1. The rows are distinct bits, so adding them sets each one, and for input 0 the sum comes to `0xAAAA`.

The fault goes in by forcing a value. A stem fault replaces a net's word with all zeros or all ones the moment the net is computed, so every reader sees it. A branch fault replaces the word only where its own gate reads that pin; the net's other readers still see the real value. Then the program XORs the faulty outputs with the good ones, ORs the outputs together (the tester compares every pin, so a difference on any output counts), and keeps only the bits of rows that exist. The result is the fault's **detect set**: bit `r` is set when row `r` catches it. This is parallel-pattern simulation, a textbook technique; run one fault at a time, as here, it's called PPSFP, parallel-pattern single-fault propagation.

A second simulator, `simulate_with_fault`, does the same job the slow way, one row and one `bool` per net. It exists to disagree with the fast one if either is wrong. `prop_fault_sim_matches_literal_injection` requires them to find the same detect set for every fault of every netlist in a large set: the examples, the adders, hand-derived netlists and 300 random ones.

## Faults no test can catch

Some faults change nothing an output can show. Here's `a | ~a&b`, which is `a | b` written the long way. Synthesis builds it as written: `c0` and `c1` both invert `a`, since nothing shares gates, `c2` is the NAND for `~a&b`, and `c3` the NAND for the `|` (from a build of commit `3442619`, where the command line began refusing `a | ~a`, this chapter's example until then; the drawing and the key line left out):

```text
$ tapeout --no-color 'a | ~a&b'
tests (a b): 00 10 01
redundant: 2 of 16 stuck wires can never change an output: n3/1 c1.A/0
DRC   pass  wiring rules: 0 violations
LVS   pass  the drawn chip computes your formula (pins + 4/4 rows)
ATPG  pass  factory test: 3 tests catch all 14 catchable stuck wires; no 2 can
```

If `n3`, the output of the second inverter, sticks at 1, the NAND for `~a&b` sees only `b`, and the chip computes `a | b`, which is what `a | ~a&b` was all along: when `a` is 1 the output is 1 whatever that term says. `c1.A/0`, the second inverter's own branch of `a` stuck at 0, makes `n3` 1 the same way. No input can tell either chip from a good one. The extreme case is an output that never changes, `a | ~a`, with 6 of its 10 stuck wires redundant; the command line refuses that one like `1`, but the library still builds it, and the ATPG tests use it. Such a fault is **redundant**, and it's a fact about the circuit, not a gap in the test. tapeout lists redundant faults on their own line rather than hiding them, and the verdict says "catchable" because it counts only the faults some row can catch. Because every row was tried, "no row catches it" is a proof. Tools for large circuits can't try every input, so they sometimes give up on a fault without knowing whether it's hard or impossible; with 16 rows at most, tapeout never has to.

## The smallest set, exactly

With every detect set known, choosing the tests is a puzzle about rows: the fewest rows that together catch every catchable fault. That's **set cover**, NP-hard in general, which is why production tools shrink their test sets with heuristics and don't claim the smallest. Here the instance is tiny. There are at most 16 rows, so at most 2^16 = 65,536 sets of rows, and the program checks every one:

```rust,noplayground
{{#include ../../../src/atpg.rs:minimum_tests}}
```

It turns the detect sets around, so `row_cov[r]` holds the faults row `r` catches, one bit per fault. Then a dynamic program fills in what every set of rows catches, one entry per set, written as a bitmask `m` of rows:

```text
cov[0] = no faults
cov[m] = cov[m without its lowest row] | row_cov[lowest row of m]
```

Clearing the lowest set bit, `m & (m - 1)`, always gives a smaller number, so each entry is one OR with an entry already filled in. The table is at most 65,536 `u128`s, 1 MiB. Then it takes the mask with the fewest rows that catches every catchable fault, and among equals the smallest mask, so the answer is the same on every run. The `unwrap_or(usize::MAX)` at the end of the search is never used: the set of every row always catches everything catchable, so the search can't come back empty. I still had to give it a value, and I chose every bit set, which reads as "every row", a test set that is too big but never wrong. For the running example that rule picks `000` as the fourth test, out of the three the crash course found.

The `tests` line prints the rows in ascending order, each written with the inputs in their listed order, leftmost. Row numbers put `a` in the lowest bit, so `101` (a = 1, b = 0, c = 1) is row 5 and comes before `011`, row 6. `atpg_rows_use_input_a_as_bit_0` pins the bit order: the one row that catches `a & ~b` stuck at 0 is row 1, a = 1 b = 0, so it prints as `10`, never `01`.

## The wording of the verdict

The verdict line didn't always read this way. It used to say `4 inputs catch all 10 catchable stuck wires, 3 can't`. The hostile tester I ran against the program read that as "3 wires can't be caught", because the nearest noun to "3" was "wires", and "inputs" also collided with the formula's inputs. The fix, in commit `1752c8c`, made it `4 tests catch all 10 catchable stuck wires; no 3 can`: "tests" matches the `tests` line just above it, and "no 3 can" can only mean "no 3 tests can". The function that builds the line keeps that history in its doc comment:

```rust,noplayground
{{#include ../../../src/render.rs:atpg_pass}}
```

## Seeing it catch something

A test set is only worth something if it fails a broken chip. `--break stuck`, from Part III, shows that on one. It holds one wire inside the chip at a fixed value and runs the four tests against it, row by row, the way a tester on the factory floor would. Here are the lines under the drawing and its two key lines, from the same build:

```text
$ tapeout --no-color '(a&b)|~c' --break stuck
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

`n3` is the output of the left-hand NAND, `~(a&b)`. Stuck at 0, it makes the root NAND give 1 whatever `c` does. DRC and LVS pass, as they must: the drawing is correct, and the defect is in one chip off the line, not in the design. Two of the four tests see it. The faulty outputs come from `simulate_with_fault`, the scalar simulator, not from the bit-parallel one that chose the tests, so the demonstration doesn't grade its own homework.

## How I know it's right

The factory test is the project's headline claim, so each part has a check written apart from it.

- **Two simulators.** The bit-parallel one against the scalar one, on every fault and every row (`prop_fault_sim_matches_literal_injection`).
- **A plain loop.** For a minimum of k tests, a loop with no table tries every set of k − 1 rows and must find none that catches everything (`minimum_cross_check`). Adding a row never uncovers a fault, so if no k − 1 rows are enough, no smaller set is either.
- **Results from textbooks.** A 2-input NAND needs exactly the tests 01, 10 and 11 (`nand2_textbook`), and an n-input AND or OR needs exactly n + 1 (`atpg_textbook_and_or`). Synthesis builds `a&b&c&d` from several gates, but with no fan-out, and by the checkpoint theorem the tests for a fan-out-free circuit's input faults catch every fault in it, so n + 1 must hold there too. It does:

```text
$ tapeout --no-color 'a&b&c&d'
tests (a b c d): 1110 1101 1011 0111 1111
DRC   pass  wiring rules: 0 violations
LVS   pass  the drawn chip computes your formula (pins + 16/16 rows)
ATPG  pass  factory test: 5 tests catch all 18 catchable stuck wires; no 4 can
```

Each row with a single 0, plus all ones: the textbook answer, from a program that was never told it. (Those are the lines under the key, from commit `9c5f9d5`; the drawing is left out.)

`hero_atpg_vectors` pins the running example's four rows, `atpg_minimum_sizes` pins the 2-bit equality comparator from the README (4 of its 16 rows for 14 faults), and `two_output_any_bit_detects` checks the adders, where a fault in the carry logic must count as caught on the carry pin even when the sum is fine. At commit `9c5f9d5` the module has 17 tests, and all of them pass, and CI passed on that commit on Linux, macOS and Windows.

## What's next

Every stage that decides something is done. The next chapter turns the result into the picture: drawing the chip in a terminal.
