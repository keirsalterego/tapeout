# Introduction

tapeout is a command-line program I'm building for Code Olympics Winter 2026, a 72-hour competition held from 18 to 21 December 2026. You give it a boolean formula such as `(a&b)|~c`. It turns the formula into logic gates, gives each gate a place on a grid, draws the wires between them on two layers of metal, and shows you the result in your terminal. Then it checks its own drawing, reading nothing but the geometry: once against the wiring rules, and once against your formula, on every possible input. Last, it works out the smallest set of test inputs that catches every stuck wire (a wire that a manufacturing defect has left permanently at 0 or at 1) that can change the answer, and it checks the smaller sets to show that none of them is enough.

My short version: formula in, chip out, proof attached.

This book is the story of how I built it, and a guide to the ideas underneath, written while I built, one chapter per stage. When this introduction was first written, at the start of the build, the program could print its version and nothing else. Everything above now works, and the chapters of Part II show each stage doing its part.

## The pipeline

Before a chip is manufactured, its design goes through a series of steps. tapeout runs a miniature of each one, in this order:

```text
formula → parse → synth → place → route → extract → drc → lvs → atpg → render
```

- **parse** reads the formula and turns anything malformed into a clear error.
- **synth** (synthesis) turns the formula into a small circuit of gates.
- **place** (placement) decides where each gate sits on the grid.
- **route** (routing) draws the wires that connect the gates.
- **extract** reads the wiring back out of the drawing: which pieces of metal touch which.
- **drc** (design-rule checks) looks for wiring mistakes: shorts, breaks, metal running through a gate.
- **lvs** (layout versus schematic) checks that the circuit read back from the drawing computes your formula.
- **atpg** (automatic test pattern generation) finds the factory test. In tapeout that means exhaustive fault simulation plus an exact minimum test set: it simulates every single stuck wire on every input pattern, then picks the fewest patterns that catch them all.
- **render** draws the chip in the terminal.

Each stage is one Rust module, and the program uses nothing outside the Rust standard library.

The name comes from the last step of chip design, tape-out, when a finished design is handed over to be made. tapeout stops well short of that: it ends at a checked layout on a grid, not a file a factory could use. It is also small on purpose, at most 4 inputs and 15 gates, so that every check can try every case. The chapter on my rules explains why I chose those limits.

## The running example

One formula runs through the whole book: `(a&b)|~c`, read "a and b, or not c". Its three inputs give 2^3 = 8 possible input patterns, few enough to check by hand. In the crash course we'll write its truth table, rebuild it from two NAND gates, list the ten ways one of its wires can be stuck, and find the four input patterns that catch all ten.

These are the last three lines tapeout prints for this formula, from a build of commit `57f7a65`:

```text
DRC   pass  wiring rules: 0 violations
LVS   pass  the drawn chip computes your formula (pins + 8/8 rows)
ATPG  pass  factory test: 4 tests catch all 10 catchable stuck wires; no 3 can
```

In plain words: no piece of metal breaks a wiring rule; the circuit read back from the metal has the right pins and gives the right answer on all 8 input patterns; and 4 tests, each one whole input pattern, catch all 10 stuck wires that can be caught, while no set of 3 does. The crash course works out the 10 and the 4 by hand, so you can check the line yourself.

The first version printed a different last line: `4 inputs catch all 10 catchable stuck wires, 3 can't` (it's in `src/render.rs` at the tag `v0.0.1-mvp`). The hostile tester read "3 can't" as three wires that can't be caught, so commit `1752c8c` changed it to the line above, which also says "tests" to match the `tests` line the program prints just above these three.

## Who this book is for

Programmers who have never designed a chip. If you can read a truth table, you can follow every chapter. Part I uses no code at all. The code chapters assume you can read basic Rust: enums, `match`, `Result` and iterators. I explain each chip term in plain words where it comes up.

## How to read it

The book has four parts.

- **Part I, Before the clock**, is what I decided before writing any code: why I'm building this, the rules I set myself, and a crash course in the chip-design ideas the rest of the book needs. If chips are new to you, read the crash course before anything else.
- **Part II, The pipeline**, opens with day zero (the empty project, its lints, CI and the release pipeline) and then follows the data, one chapter per stage, in pipeline order.
- **Part III, Checking the checkers**, is about testing the checks themselves. If DRC and LVS say pass, how do I know they would have said fail?
- **Part IV, Shipping**, covers the README, the demo, how I used AI tools, and what I'd do next.

A stage's chapter was written only after its code had merged, and checked line by line against that code before it was committed. Code in the book is included straight from the repository's source files, so the book can't drift from what ships. Terminal output is pasted from running the program, and the chapter says which commit it came from. When a chapter says a review found something, a label like H31 names the round by the hour of the 72-hour build it ran in, counted from kickoff at H0; H50b and H50c were re-checks after the H50 round. The AI-tools chapter says who the reviewers were.

## How this book was written

The style is borrowed from Philipp Oppermann's [Writing an OS in Rust](https://os.phil-opp.com): long chapters that teach the idea from scratch, then show the code, then say what was tried and what was rejected. The book was drafted by an agent from the code and checked against it; the chapter "How I used AI tools" says how. I hold every statement about tapeout in these pages to one rule: you can check it against the code, the tests or the git history.
