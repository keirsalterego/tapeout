# What a pass does not mean

Every chapter in this part has ended with a check that says pass. In the Precision lane that word has to be read exactly, and a check is only as precise as the statement of what it checked. So this chapter is the other half of every pass line: what each one actually claims, and what tapeout never looked at.

Nothing here is a bug. Each is a line I drew on purpose, and most of them are in the README's "Known limits" too. The facts are as of commit `9c5f9d5`, and the output blocks are from a build of it.

## What the three lines claim

Here are the three verdict lines for the running example again, with what each one says, word for word, and nothing more:

```text
DRC   pass  wiring rules: 0 violations
LVS   pass  the drawn chip computes your formula (pins + 8/8 rows)
ATPG  pass  factory test: 4 tests catch all 10 catchable stuck wires; no 3 can
```

- **DRC pass** means the six rules from the extraction chapter hold on the routed grid: no piece of metal touches two nets, no net is in pieces, no wire crosses a cell, nothing runs off the die, no wire end points at nothing, and every via has metal on both layers. They are rules about connectivity on a grid of tiles. Real design rules are about distances in nanometres (minimum width, minimum spacing, minimum overlap of a via), and none of those exist on a grid where a wire is a tile.
- **LVS pass** means the netlist rebuilt from the metal is the one synthesis made, cell for cell and pin for pin, and that it computes the formula on every row. "Every row" is a proof, because there are at most 16. But it's a proof about gates, not transistors.
- **ATPG pass** means the listed rows catch every single stuck-at fault on this netlist that any row can catch, and no smaller set does. That's also a proof, by trying every smaller set. But it's about one fault model on one netlist.

The sections below are what sits just outside each of those sentences.

## Cells are black boxes

A cell in tapeout is a box with a name and pin positions. `ND2` is *assumed* to be a NAND. Nothing inside a cell is drawn: no transistors, no polysilicon, no diffusion, no power rails. So nothing inside one is checked either. A real LVS compares transistors, and would catch a NAND cell drawn with one transistor wired backwards; tapeout's LVS starts at the cell's pins and takes the cell's word for what happens between them. The same goes for everything electrical: there's no timing, no drive strength, no fan-out limit, no power. A wire on the grid has no length that matters and no resistance.

That's the first line of the README's "What a pass does not mean", and the reason for it is the same as for the grid: tapeout teaches the flow at the level where every step can be checked exhaustively, and the transistor level would multiply the size of every proof without changing what the steps are.

## A grid, not a mask

tapeout stops at a checked layout on a grid. A factory needs a mask file, GDSII or OASIS, with real shapes in a real process's units. Turning tiles into polygons would need a cell library with real cell layouts and a process's design rules, and at that point the checks would have to be redone against those rules. The name comes from the last step of chip design, and the README says plainly that tapeout doesn't reach it.

## The picture is not the chip

The checks read the routed grid, never the picture. The picture is a rendering of the grid, and `render_matches_grid` ties the two together: it parses the glyphs back into side bits and checks they're exactly the grid's. But a person reading the picture can still be misled in one way. Two wire ends of different nets can sit next to each other, `●●`, without being connected: the grid says which sides of each tile carry metal, and two tiles side by side are joined only if both point at each other. On silicon, metal that close would be measured against a spacing rule. Here it's legal, because spacing isn't modelled, and the checkers read connections, not adjacency.

## One fault model, one netlist

The factory test is minimal for **single stuck-at faults**: one wire, held at 0 or 1, with everything else working. Chips on silicon also fail with two wires bridged together, with a gate that switches too slowly, and with more than one defect at once. A test set that catches every stuck wire catches many of those too, but not all, and tapeout makes no claim about them.

And it's minimal for **this netlist**, not for the formula. The fault list is a stem fault on every net and a branch fault on every gate input whose net fans out, each stuck at 0 and at 1, and it comes from the gates synthesis chose. Two formulas for the same function can give different netlists, and so different fault lists and different tests. `~a&b | ~a&c` and `~a&(b|c)` are the same function:

```text
$ tapeout '~a&b | ~a&c'
tests (a b c): 000 010 001 111
ATPG  pass  factory test: 4 tests catch all 20 catchable stuck wires; no 3 can

$ tapeout '~a&(b|c)'
tests (a b c): 000 010 110 001
ATPG  pass  factory test: 4 tests catch all 10 catchable stuck wires; no 3 can
```

(Two lines each from the full output, the drawing and the other verdict lines left out.) The first chip has 20 catchable stuck wires and the second 10, and the two minimal test sets differ in one row. Both are minimal, each for its own chip. "No 3 can" is a statement about that chip's faults, not about every chip that computes `~a&(b|c)`.

## Synthesis doesn't share

The reason those two chips differ is the next limit. Synthesis builds each output separately, and within an output it doesn't notice a subexpression that appears twice. `~a&b | ~a&c` builds the inverter of `a` twice:

```text
$ tapeout --no-color '~a&b | ~a&c'
  ╔═══════════════════════════════════╗
  ║  ●──●                             ║
  ║  │●─┼─────────●                   ║
  ║  ││●┼─────────┼─●                 ║
  ║  ││││      ●─●│ │                 ║
  ║  ││││      │ ││ │      ●─●        ║
  ║  ││││      │●┼┼●│      │ │        ║
  ║  ││││      ││││││      │●┼●       ║
  ║  ││││      ││││││      ││││       ║
a ║──●│││▒▒▒▒▒ ││●┼┼┼─▒▒▒▒ ││●┼─▒▒▒▒  ║
  ║   ││●─INV──●│ │││▒ND2──●│ │▒ND2───║ out
b ║───●││▒▒▒▒▒  │ ●┼┼─▒▒▒▒  │ ●─▒▒▒▒  ║
  ║    ││       │  ││       │         ║
c ║────●│▒▒▒▒▒  │  ●┼─▒▒▒▒  │         ║
  ║     ●─INV───●   │▒ND2───●         ║
  ║      ▒▒▒▒▒      ●─▒▒▒▒            ║
  ║                                   ║
  ╚═══════════════════════════════════╝
```

(The key and the check lines below the die left out.) Two `INV` cells in the first column, both reading `a`. The full adder in the README builds `a^b` twice for the same reason, once for each output. The chip is correct, LVS proves that, but it isn't the smallest chip for the function. Sharing would need synthesis to recognise equal subtrees, and then placement, routing and every test that counts gates would see netlists where one gate's output feeds two different outputs. That's ordinary work for a real synthesis tool, and it's first on my list in the last chapter.

Tautology detection is the command line's, not synthesis's. `a & 0` folds to a constant and synthesis refuses it, because folding removes literal `0`s and `1`s (and double NOTs). `a & ~a` is also always 0, but there's no literal to fold, so synthesis would build two gates for a function that needs none. The command line reads the truth table first and refuses it the way it refuses `a & 0` (this block is from a build of commit `3442619`, where that went in):

```text
$ tapeout --no-color 'a & ~a'
error: constant output (always 0): nothing to fabricate
hint: it simplifies to always 0; use one whose output can change, e.g. 'a & b'
```

A wire by logic goes the same way: `a & a` gets the error `a & 1` gets. Until the review panel after submission (agents reading the repo the way a judge would), both were built, with a note, and seven of its eight reviewers tripped over `1` being refused while `a | ~a` drew a chip. `refuse_trivial` makes the error field for field as synthesis does, so a formula that also folds gets the identical message, and `refuse_trivial_is_exactly_the_trivial_tables` checks it against the enumerator's own truth tables: of the 2,565 formulas with at most 2 operators it refuses 1,524, the 1,128 that fold and 396 only the truth table sees. The library's `run` still builds them, with the note, because a chip whose output never changes is where ATPG's redundant faults get tested.

## Big dies

The router gives every wire private tracks, which is why it can't fail, and the cost is area. The running example is 23 tiles wide for two gates. A deep design can be up to 141 tiles wide, which with the frame and pin names is wider than an 80-column terminal: the README's Evidence puts the 467 designs the property tests build, the regression file's and then the generated ones, in 221 die sizes, from 11×6 up to 141 tiles wide and 43 tiles tall. The designs the README and this book show all fit 80 × 40 (`showcase_fits_80x40`), but a judge who types a deep formula will get a picture wider than some terminals, and 15 one-gate outputs stack 65 tiles tall, taller than most.

## The limits, and why they are where they are

At most 4 inputs, 15 gates and 256 bytes. These aren't arbitrary. 4 inputs means at most 16 rows, so LVS checks every row and ATPG tries every one of the 2^16 subsets of rows; at 5 inputs that's 2^32 subsets, too many to try, and "minimal" would need a different exact method to stay a proof (the last chapter says which). 15 gates keeps every fault list inside one 128-bit word (98 faults at most) and the factory test's verdict within 80 columns; the limit was 8 until the review panel after submission named it as the entry's main weakness. 256 bytes fits 15 one-gate outputs with 8-character names written without spaces, and turns away a 30 KB argument before reading a character.

So a pass covers formulas of that size and nothing bigger. The limits are what make each pass a proof rather than an estimate.

## What the self-checks can and can't see

The checks in this part check tapeout against itself, through code written twice: the union-find referee against the flood-fill extractor, the scalar fault simulator against the bit-parallel one, a brute-force subset search against the cover table, the parser against the enumerator's masks. Code written twice by the same person can share a misunderstanding. The two extractors both encode my reading of what connects to what: a link needs both sides, a via needs both layers. If that model were wrong about silicon, both would agree, and every sweep would still pass. Independence protects against a slip in one implementation, not against a wrong idea in both.

Random testing is a sample. The default property run is 500 formulas, CI's tier 2 runs 10,000, and the soak was 10 million fuzz inputs. Only the small formulas were checked exhaustively, against a truth table worked out without the parser: every one with at most 3 operators over `a, b, c`, and every one with at most 2 once `0` and `1` are leaves too. A formula with 8 operators over 4 inputs is checked against the parser's own reading of it. The print-and-parse round trip and the precedence unit tests cover the parser's reading, but for the larger formulas they're the only cover it has.

The sweep tries single edits only, of a few kinds, near the metal, plus 64 random ones per layout. It doesn't try pairs. And `tapeout verify` printing PASS means those designs, from that seed, passed. Another seed is another sample, which is why the seed is printed and why one argument changes it.

## One last thing that isn't checked

A closed stdout behaves like `> /dev/null`. `tapeout -V >&-` prints nothing and exits 0, because Rust's runtime on Unix reopens a closed standard stream on `/dev/null` before `main` runs, so by the time tapeout writes there's no error to report. `closed_stdout_behaves_like_dev_null` pins the behaviour, so it can't change without my noticing.

## What's next

That's the end of the checking. Part IV is about shipping: the README a judge reads first, the demo, how I used AI tools to build this, and what I'd do next.
