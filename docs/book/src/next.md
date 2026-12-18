# What I'd do next

Every limit in this book is one I chose, for a reason, to keep each pass a proof inside a 72-hour window. This chapter is what I'd lift first if I kept going, in order, and what each one would cost. None of it exists in the code. Each item starts from a limit an earlier chapter names, so the reasons for leaving it out are already written down; here I only say how I'd go about it.

## 1. Share gates

The first item is the one I promised in the chapter on what a pass doesn't mean. `~a&b | ~a&c` builds the inverter of `a` twice, and the full adder builds `a^b` twice, once for each output. A real synthesis tool would build each once and let it fan out.

The synthesis chapter gives three reasons for not sharing, and the first is the hard one: the dynamic program is exact because the formula is a tree, and covering a graph with shared nodes optimally is NP-hard in general. So I wouldn't try to make the mapper optimal over the shared graph. I'd do what classic mappers do. First find the shared subexpressions: identical subtrees, within one output and across outputs, found by hashing each subtree's canonical form. Then cut the graph at each shared node, so every piece is a tree again, map each tree with the dynamic program I already have, and let the shared node's output fan out to every place that needs it.

That gives up "the fewest gates for this tree", which the program can claim today, for "the fewest gates for each tree after cutting", which is weaker but usually smaller. Everything downstream already handles fan-out: inputs fan out today, so placement, routing, the fault list's branch faults and LVS all deal with nets that have several readers. The tests that would change are the ones that pin gate counts, and those are exactly the ones that should.

## 2. Notice constant outputs from the truth table

tapeout already knows when an output is always 0 or always 1: the `notes` function reads the truth table and prints "the output is always 0". But only literal constants are refused, so `a & ~a` is still built, as a two-gate chip for a function that needs none.

The fix is small: after synthesis, if every row of an output gives the same value, refuse it with the same `Constant` error that `a & 0` gets, and a hint saying it simplifies to a constant. The same check would catch an output that's always equal to one input, `a & (a | b)`, and give it the bare-wire error. The cost is a behaviour change the regression file would have to record: `a | ~a` is in it today as "built, not rejected", and that line would move to the rejected side.

## 3. Smaller dies

The router gives every wire private tracks, so it can't fail, and the cost is width: up to 78 tiles for a deep design. The routing chapter rejected a maze router and the left-edge channel router because each brings a way to fail. I'd keep the private-track router as the fallback that always works, and add a pass after it that only ever makes the layout smaller: try to merge two tracks whose nets never overlap vertically into one, and keep the merge only if the result still passes DRC and LVS. Every merged layout would still be checked by the same independent checkers, so a compaction bug would be caught the same way a router bug is. Routing still couldn't fail, because the uncompacted layout is always there to fall back on.

## 4. More fault models

The factory test catches single stuck-at faults. Two other fault models are standard and fit tapeout's style:

- **Bridging faults**: two nets shorted together. `--break short` already plants one in the metal, and DRC catches it. A factory test for bridges would ask the other question: which input rows make a chip with that short give a wrong output? For each pair of nets that run next to each other, that's another detect set, and the minimum cover machinery takes it unchanged.
- **Transition faults**: a wire that switches too slowly. Catching one needs two rows in a row, one to set the wire and one to flip it, so a test becomes a pair of rows and the subset search runs over pairs. With 16 rows that's 256 ordered pairs, too many to search every subset of, so the "minimal" claim would need a different method.

The second is where the exhaustive approach runs out, which is why I'd do bridges first.

## 5. A fifth input, with a different proof

The 4-input limit is there because at 16 rows every subset of rows can be tried, and at 32 rows it can't: 2^32 subsets. To go past it without giving up "minimal" as a proof, I'd replace the subset search with an exact method that doesn't enumerate subsets. Minimum test set selection is a set cover problem, and exact solvers for it exist; the README cites one exact method for minimum test sets, Flores, Neto and Marques-Silva's from 2001. The brute-force check in `verify` would still work as a cross-check up to 4 inputs, and above that the solver's answer would need a certificate the program could verify on its own. That's more than a weekend.

## 6. Pairs of edits in the sweep

The sweep tries every single edit near the metal. It doesn't try pairs, because every pair is hundreds of thousands of edits per layout. A random sample of pairs, seeded like everything else, would be cheap: a few thousand per layout in CI's tier 2. It would test the one thing single edits can't: two changes that each look harmless and together reconnect a net.

## 7. A real layout file

tapeout stops at a grid. The step after it would be writing the layout in a format other tools read, and the natural target is the open-source flow the README names, the one behind Tiny Tapeout. That needs real cells: each `ND2` replaced by a real NAND cell's layout from an open cell library, the grid's tiles mapped onto real track pitches, and vias onto real via shapes. At that point the real design rules apply, and tapeout's six grid rules would have to be checked against a real DRC deck, not trusted. That's the largest item here by far, and it would change what tapeout is: from a miniature of the flow that teaches and checks every step, to a front end for the real one.

## Smaller things

- **A Linux-on-ARM binary.** The release builds for Linux x86-64, both Macs and Windows, and Linux on ARM has to build from source.
- **A wider picture.** A deep design can be wider than 80 columns. The renderer could print a narrower view, two tiles per character, when the terminal is too narrow, and keep the full view for a wide one.

## The end

That's the book. It started with a formula and a promise, that every check that says pass would itself be attacked, and ended with the list of what a pass doesn't mean and what I'd do about it. Every claim in it points at a test, a function or a commit, so a reader who doubts one can check it. That was the point.
