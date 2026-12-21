# Drawing the chip in a terminal

Every stage so far has produced data: a tree, a netlist, a grid of side bits, a fault list. None of it is anything a person can look at. This chapter builds the last stage of the pipeline, the renderer, which draws the routed die in the terminal, one character per tile, and writes the report lines under it.

It decides nothing. By the time anything is drawn, DRC, LVS and the factory test have already run, and the lines under the drawing only report what they found. But it's the first thing anyone sees, and it carries one promise that shaped the whole module: the picture *is* the checked geometry, not an illustration of it.

The code is in `src/render.rs`, with the picture tests in `src/render/picture.rs`, as of commit `9c5f9d5`.

## What a chip designer looks at

A chip's layout is a stack of drawings, one per layer, that the factory turns into masks: where the metal of each wiring layer goes, where the vias between layers go, where each cell sits. Designers look at it in a layout viewer. KLayout and Magic are two widely used free ones, and both paint each layer in its own colour, so that a wire on the lower layer can be told from one on the upper layer where the two cross.

The renderer is tapeout's layout viewer. Here is everything it prints for the running example, from a build of commit `9c5f9d5`:

```text
$ tapeout --no-color '(a&b)|~c'
  ╔═══════════════════════╗
  ║  ●──●                 ║
  ║  │●─┼●                ║
  ║  ││●┼┼────────●       ║
  ║  │││││      ●●│       ║
  ║  │││││      │││       ║
a ║──●││●┼─▒▒▒▒ │●┼─▒▒▒▒  ║
  ║   ││ │▒ND2──● │▒ND2───║ out
b ║───●│ ●─▒▒▒▒   ●─▒▒▒▒  ║
  ║    │                  ║
c ║────●                  ║
  ║                       ║
  ╚═══════════════════════╝
key  ─ lower wire  │ upper wire  ● via  ND2 NAND  NR2 NOR  XR2 XOR  INV NOT
tests (a b c): 000 101 011 111
DRC   pass  wiring rules: 0 violations
LVS   pass  the drawn chip computes your formula (pins + 8/8 rows)
ATPG  pass  factory test: 4 tests catch all 10 catchable stuck wires; no 3 can
```

Inside the outline it's the same 23 × 11 tiles as the grid dump in the routing chapter, character for character. That's the point: the dump there was printed straight from the router's grid, and this is the program's own drawing of it.

## One tile, one glyph

The router's grid stores three things per tile: side bits on M1 (the lower layer, east–west), side bits on M2 (the upper layer, north–south), and a via flag. The drawing asks only *whether* each one is there:

```rust,noplayground
{{#include ../../../src/render.rs:glyph}}
```

| M1 | M2 | via | glyph | colour |
|---|---|---|---|---|
| no | no | no | space | none |
| yes | no | no | `─` | cyan |
| no | yes | no | `│` | yellow |
| yes | yes | no | `┼` | yellow |
| any | any | yes | `●` | bold |

There are no corner glyphs, and that isn't an omission. Each layer runs one way only, so a wire never bends on a layer: every turn is a via, where the wire changes layer. A corner in this router *is* a `●`. That also settles what `┼` means. In most box-drawing pictures `┼` is a junction; here it can only be two wires on different layers crossing without touching, because a junction between layers would have a via, and a junction on one layer can't happen. Follow `c` in the drawing above: it climbs on M2 and turns east on row 2 at a `●`, crosses `a`'s and `b`'s tracks at two `┼`s, and drops at another `●`.

I considered end caps, a glyph to show where a wire stops. The trouble is that an end cap needs a character outside the small set I allowed myself, and it would make the glyph depend on *which* sides a tile's metal reaches, not just whether it's there. One glyph per occupancy is what lets a test read the picture back into the grid, as we'll see.

A crossing is yellow, the colour of M2, because M2 is the upper layer. Seen from above, as the drawing is, the upper wire covers the lower one where they cross, so the vertical line stays one colour and the cyan line visibly passes under it.

## Colour by layer, never by net

The obvious way to make a wiring picture readable is one colour per net: `a` red, `b` green, and so on. It's far easier to follow by eye, and I rejected it.

The grid stores no net ids. The routing chapter explained why: the checkers must rediscover every connection from the metal alone. So a colour per net would have to come from the router's *intentions*, the net it meant each wire to carry. Now picture a short the router drew by mistake. On the die it is one piece of metal touching two nets. Coloured by intention, it would show up as two neatly coloured wires that happen to touch, and the picture would hide exactly the fault DRC reports. Colour by layer shows what is physically there, which is what DRC and LVS read.

Two more rules follow from "only what is there". Labels sit outside the die, because a name written over tiles would cover their metal. And cell art goes only on cell-body tiles that hold no metal:

```rust,noplayground
{{#include ../../../src/render.rs:tile}}
```

A pin tile is never art, so its `─` shows the wire entering the cell. And if a broken layout runs metal through a cell body, which is DRC's OBSTRUCTION rule, the metal glyph replaces the art, so the picture never hides what a checker reports. The test `faults_show_on_the_die` adds an M1 link inside the hero's first cell and checks that two `─` appear where the shade was.

## Cells

A cell is drawn as a shaded block with its standard-cell name across the middle row:

```rust,noplayground
{{#include ../../../src/render.rs:art}}
```

The alternative was a frame, a little box around each cell. A box needs `─` along its top, and `─` already means "M1 is here", so a framed cell looks as if a wire runs over it. A shade is never metal, it reads as a solid block beside thin wires, and the name sits in it like a part number on a package. I use `▒` rather than the lighter `░` because colour mode dims the cells, and a dimmed light shade all but disappears.

The names are the usual short standard-cell names: `ND2` is a 2-input NAND, `NR2` a NOR, `XR2` an XOR and `INV` an inverter. The key line under the drawing spells them out, so a reader who has never seen a cell library doesn't have to guess.

## The die and its edge

The whole die is drawn by one function:

```rust,noplayground
{{#include ../../../src/render.rs:die}}
```

The input names stand to the left, right-aligned so each ends one space from its pin, and the output names follow their pins on the right. Each label is the display name of the net its pin is labelled with in the placement, so it names what the router was asked to connect there. Every row ends at the outline or at an output name, so no line carries trailing spaces into a README or a snapshot file.

The outline came late. In the first version the wires floated in the terminal with nothing to say where the die ended, and a review agent read the drawing as a wiring diagram rather than a chip. Commit `34c769d` added the double-line outline. It uses `╔═╗║╚╝` because single lines already mean metal, it's dimmed in colour so it frames the wires without competing with them, and it isn't part of the grid: no tile lies under it. With it, the input and output pins sit on the die's edge the way pads do on a real die.

The cost is O(w · h · cells), since each tile looks through the cells once. The widest die the property tests build is 78 tiles and the tallest 37, with at most 8 cells, so that's a few thousand checks and well under a millisecond. I didn't build an index of which tile belongs to which cell, because there's nothing to save.

## Colour that can't leak

Terminals take colour as ANSI escape codes. `ESC[36m` switches the text to cyan, and it stays cyan until `ESC[0m` resets it. That state lives in the terminal, not in the text. If a colour were opened on one line and closed on a later one, a Ctrl-C in between, or `| head` cutting the output short, would hand the user back a cyan prompt.

So every span is opened and closed within one line:

```rust,noplayground
{{#include ../../../src/render.rs:span}}
```

and `die` gives a whole run of same-coloured tiles one span between them, using `chunk_by` on the colour. A 40-tile wire costs one escape pair instead of forty. The test `color_spans_reset` renders the examples and the showcase designs with colour on, then the die of every fixture and 300 random netlists with an `X` marker, and walks every line, tracking whether the last escape sequence left a colour open. No line may end inside a span. It also checks that each of six styles really appears (cyan, yellow, bold, dim, the red `X` and a green `pass`), so a renderer that drew everything plain couldn't pass by default.

The renderer never decides *whether* to colour. `render` takes a `bool`, and the CLI works it out from the terminal, `NO_COLOR`, `TERM` and `--no-color`; the command-line chapter shows that function. Anything piped into a file is plain text.

## The report under the die

Here is the function that puts the whole exit-0 output together:

```rust,noplayground
{{#include ../../../src/render.rs:render}}
```

Top to bottom: the die, the key line, the notes, the tests line, the redundant line if there is one, and the three verdict lines, always last. A `Report` only exists once DRC and LVS have passed (`run` returns an error otherwise), so the two pass lines are earned by the type, not assumed. The factory-test lines read the *extracted* netlist, the one LVS rebuilt from the metal, so the test set is for the chip as drawn.

Each line's wording lives in one small function with a test that compares it character for character. A few decisions in them are worth spelling out.

- **The verdict is a word, never a `✓`.** A word survives every font, a pipe into a file and a screen reader, and `grep pass` finds it. `verdict` pads the check name to 6 columns, so the three messages start in the same column.
- **The test patterns read left to right in input order.** The tests line prints `011` for row 6, a = 0, b = 1, c = 1. That's the reverse of how 6 is written in binary, `110`, on purpose: each pattern lines up under `tests (a b c):`, so a reader can read each column as one input. `tests_line` also sorts the rows it's given, so the line is the same however the set was found. `tests_line_orders_rows_and_bits` pins both: it hands the rows over out of order and expects `000 101 011 111`.
- **Long lines wrap at 80 columns.** The tests line and the redundant line can grow: all 16 patterns of a 4-input design take 96 columns. `wrap` breaks before any word that would end past column 80 and indents the rest by two spaces. Greedy filling is enough, because the words are short and all the same kind. `long_lines_wrap_at_80_columns` checks both lines, including the redundant line you saw in the factory-test chapter for `a | ~a`.
- **The verdict lines never wrap.** The longest possible ATPG line, 16 tests and 56 stuck wires, is exactly 80 columns with its `ATPG  pass  ` prefix (`atpg_verdict_word_for_word`), and the full adder's is 78. The property `verdict_lines_fit_80_cols` checks every accepted random design too.
- **`--break` lines fold.** Its lines name nets, and with 8-character names a short's DRC line, a swap's LVS line and its `planted:` line run to 86, 88 and 88 columns on the design the test below uses. `render_break` sends every one through the same `wrap`, indented 15 so the rest sits under the message column, where the swap's functional failure, in brackets, already goes. A line that fits comes back unchanged, so with short names nothing moves. `break_verdict_lines` runs all four kinds on such a design and checks where the swap's LVS line folds.

The test `key_line_under_die` checks the order from the other end: the line right after the die's last row is the exact key line, 75 columns, and nothing above it contains a `:`. Every note, tests line and verdict has a colon, so none of them can have crept above the key.

## Drawing a planted fault

`--break`, in Part III, draws the damaged chip instead of the clean one, with an `X` on the tile where the fault was planted:

```rust,noplayground
{{#include ../../../src/render.rs:render_break}}
```

It's the same `die` with a list of `marks`: one tile for a short, an open or a stuck wire, and two for a swap, one on each pin it crossed. In colour the `X` sits on a red background, and each one replaces exactly one tile, which `faults_show_on_the_die` checks by drawing the hero with and without the mark and counting the characters that differ on that row: one. Under a `--break` drawing come the usual key and one more line, `X the planted fault (x=0 y=0 is the top-left tile; x grows right, y down)`. The mark gets a line of its own because the 75-column key has no room for it, and in plain text an `X` beside a cell would read as part of its label (`ND2X`). The line also says how to count to the `X`, because the lines under it name a short, an open or a stuck wire only by its tile's coordinates, and nothing else on screen says where they start. A swap's two marks are pins, which its lines name by cell and pin, so under a swap the line stops at `X the planted fault`: the H48 and H50 reviews both called the counting note noise there, in the GIF's most important frame. The lines after that come from `--break` itself.

## How I know the picture is the grid

The README says the picture is drawn from the same grid the checkers read, tile for tile. That's a strong claim about a picture, and one test holds it, `render_matches_grid`:

- It renders the die for the fixtures and 300 random netlists shaped like synthesis's output: 1 to 4 inputs, 1 to 8 gates of every kind, and one or two outputs.
- It reads every character over the die back into (M1, M2, via) with a decoding table of its own, written in the test, not with the renderer's `glyph`. A via decodes as both layers too, since the router only drills a via where its net has metal on both.
- It compares the result with the grid, tile by tile. A cell-body tile with no metal must hold art, which decodes to nothing; every other tile must decode to exactly its own occupancy.
- It checks the outline sits outside every tile, and that each label column holds exactly its pin's net name.

If the renderer ever drew a wire where there's no metal, or skipped one where there is, or let cell art cover a stray link, that test fails. It's also why one glyph per occupancy mattered: a picture that encoded more than occupancy (end caps, corners, net colours) couldn't be decoded back so simply.

`render_uses_allowed_glyphs` checks that every non-ASCII character in the full output is in the set the module allows (box-drawing lines, `●`, the shades and the double lines), so the picture looks the same in any font with the box-drawing block.

## Will it fit the screen?

A drawing that wraps is useless, so the sizes are tested too. `hero_fits_one_screen` checks that the running example's whole output fits a classic 80 × 24 terminal: 11 rows of die, the 2 outline rows, and 5 lines under it, 18 lines in all. `showcase_fits_80x40` checks the six examples and every design the README builds, eleven of them, the full adder included, against 80 × 40.

Not every design fits 80 columns. The private-track router pays for its guarantee in area, and a deep random design can be 78 tiles wide, which is past 80 columns once the labels and the outline are added. I don't shrink or fold the drawing to hide that: it's one of the README's known limits, and the property test that routes every generated design prints the widest die it saw.

## Snapshots, and what they're for

`tests/render_regression.rs` keeps the exact bytes the binary prints, with `--no-color`, for the six showcase designs in `tests/snapshots/`. `snapshots_match` compares a fresh run with them byte for byte and checks that the full adder the README pastes is its snapshot.

A snapshot is not evidence that anything is correct. A wrong drawing would be snapshotted as happily as a right one; the correctness claims rest on `render_matches_grid` and the oracles. Snapshots catch two other things. A change to placement, routing or rendering that moves even one character shows up, so it can't slip into the README's pasted output unnoticed. And CI runs the file on Linux, macOS and Windows, so passing it there means a formula prints byte-identical output on all three: no hash-ordered iteration, no platform line endings, no locale. Accepting a deliberate change takes `UPDATE_SNAPSHOTS=1` and a look at the diff before committing. One of the six is the running example: the block at the top of this chapter is `tests/snapshots/hero.txt`, line for line. The `hero_picture` test in `picture.rs` pins the hero's die alone a second time, inside the library, and the README shows the full adder, which `snapshots_match` covers.

## How it's tested

At commit `9c5f9d5` the render module has 17 tests, 9 in `render.rs` (8 beside the line formatters, and `each_tile_draws_one_glyph_in_its_layers_colour`, which pins each glyph with its colour) and 8 picture tests in `render/picture.rs`, plus the snapshot test, and all of them pass, and CI passed on that commit on Linux, macOS and Windows. Besides the ones above, `verdict_lines_word_for_word` and `break_lines_word_for_word` pin every fixed line word for word (the `planted:` and `caught:` lines are pinned next to their formatters, in `src/plant.rs`), including the LVS line's row count over the *drawn* inputs: `a & 0 | b & c` reports `4/4`, not `8/8`, because synthesis folded `a` away.

## What's next

The pipeline is complete: formula in, chip drawn, proof printed. What's left in Part II is the part a judge touches first, the command line, and every way it can be handed something it didn't expect.
