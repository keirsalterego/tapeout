# The README and the demo

A judge meets tapeout through the README, probably for a couple of minutes, before deciding whether to read further. Everything in this book is behind that page. So the README has two jobs: get a judge from nothing to a running chip as fast as possible, and make only claims that are true. The first is a writing problem. The second, it turns out, is a testing problem.

This chapter is about how the README is built, the tests that keep it honest, and the GIF at the top of it. The README and its tests are as of commit `9c5f9d5`.

## The judge's path

The README is ordered by what a judge does, not by how the code is organised. Commit `613e496`, which wrote it, lists the order: the pitch, a GIF, a two-minute box of commands, then what it prints, why the limits, how it works, every attack a hostile tester would try with the test that covers it, the measured evidence, prior art, platform notes, design decisions, known limits, and how I used AI tools. Since then the top has gained a paragraph that maps the page to the Precision brief, a table of the three checks and a table of how each level is tested, and a short "Build from source" section sits before the platform notes. Commit `ed8f7ec` also changed the order, after a fresh-clone review: the attacks and the known limits now come straight after what it prints and how it is tested, and then the evidence, how it works, the design decisions and why the limits. Prior art, the platform notes and the AI section still close the page.

The top is the part most judges will read, so it carries the most weight:

- **One paragraph on why this is the Precision lane**, first: a chip can't be patched after it's made, so chip design checks every layout twice, against its wiring rules and against its schematic, and tapeout does both and then checks the checkers.
- **What a proof means here**: every proof is by exhaustion, at most 16 input rows and every smaller test set tried, and that's why a design has at most 4 inputs (and up to 15 gates). I put the limits next to the claim because the limits are what make it true.
- **The quick start**: a `git clone`, one `curl` line that downloads the binary for the judge's machine into the clone, then the running example, `--break swap`, the full adder, `verify`, `cargo test`, and six commands that try to break it, each with a comment saying what it should do.

The six attack commands are there because the Precision lane's judges will try to break the program anyway, and I'd rather they start from the inputs I already know are handled: an empty formula, five inputs, a typographic quote pasted from a document, `-a`, an unclosed bracket, and a constant. Each one exits 1 with an error and a hint, and the three that point at a place in the formula, the empty one, the quote and the bracket, give its column with a caret under it.

The full "Try to break it" table further down lists 37 attacks in six groups (empty, malformed, huge, ambiguous, the environment, and the one that needs both checks), each with what happens and the test that proves it. It's the table I'd want to see as a judge: not "we handle errors well", but every hostile input I could think of and the test name that pins its behaviour.

## Every claim ends in a test name

The README makes a lot of specific claims: zero dependencies, that the picture is drawn from the same grid the checkers read, that `tapeout a&b` unquoted gets a hint about the shell, that on random designs every kind of planted fault with a place to plant is caught. Each one is followed by the name of the test that proves it, in parentheses or in the last column of a table.

A test name in prose is only worth something if the test exists. Tests get renamed while a project moves fast, and a README that still cites a test's old name is making a claim nobody checks. So the README's line above the quick start says what keeps it honest, and tests in `tests/repo.rs` do it. Two of them do most of the work.

**`readme_claims_name_real_tests`** collects every name the README cites: each backticked name after `test:` or `tests:`, and each backticked name in the last column of a table row. A name counts if it looks like a Rust function name, lowercase with an underscore. Then it reads the `.rs` files in `src/`, its submodules (`src/corrupt`, `src/drc`, `src/lvs`, `src/parse`, `src/render`) and `tests/`, and fails if any cited name isn't a `fn` with `#[test]` in the few lines above it, so a helper that shares a test's old name doesn't count. It also fails if it finds fewer than 30 names, so a change to the README's format that made the collector find nothing can't pass by checking nothing.

**`readme_examples_run`** runs the README's commands. It walks the README's shell code blocks (`sh`, `bash`, `console`, `powershell`, `bat`), takes every line that starts with `tapeout `, `./tapeout ` or `.\tapeout.exe `, splits it into words the way `sh` would for the quoting the README uses, and runs the real binary with those words. A trailing comment like `# exit 1: expected operand at column 1` sets the expected exit code; no such comment means 0. Lines in `text` blocks are output, not commands, so they're skipped. `verify` lines are skipped too, because one run takes a second or two and `verify` has its own tests (`verify_small_n` runs it on 3 designs). It fails if it found fewer than 8 commands.

The splitter, `shell_words`, is small on purpose: single and double quotes group, an unquoted `#` starts a comment, and that's all the README needs. A real shell parser would handle `$` and backslashes, and the `tapeout` lines in the README's shell blocks use neither, so supporting them would be code for a case that doesn't occur.

A third test, `claim_bullets_name_tests`, closes a gap the first one leaves. `readme_claims_name_real_tests` checks that a cited test exists, but not that a claim cites one. This test fails if a row of the "Try to break it" table has no test name in its last cell, or if a bullet under "How it works" or "Known limits" has no `test:` or `tests:` in it.

The README's line above the quick start was itself corrected by a review. The fresh-clone review agent, reading the README the way a judge would, found that it used to say "every command on this page is run by the suite", which wasn't true: the suite skipped `verify`, `curl` and `cargo`. Commit `a3796d6` changed the line to say exactly what the test does. That's the kind of claim the Precision lane is about: not wrong in spirit, but wrong in a way a careful reader can check.

## Evidence, with the commit it was measured at

The "Evidence" section gives every number with the command that reproduces it: the test count and run time, coverage (98.9% of lines and 98.7% of regions; CI fails below 97%), the mutation score (all 1,327 mutants that compile caught, in the run at `48fd302`), the corruption sweep's tally, LVS's own sweep, `verify`'s time, the exhaustive runs, the 221 die sizes the property designs route into, the fuzz soak, and that the showcase output is byte-identical on Linux, macOS and Windows.

The numbers carry the commit they were measured at, `d281a31` for all of them and `48fd302`, with the same code, for the mutation score, because the code kept moving between measurements. A number with its commit stays true when the code moves on; a number without one quietly becomes false. And every number comes with its command, so a judge with Rust can rerun it instead of trusting it.

## Platform notes

The README's quoting advice is a table, because it differs by shell, and getting it wrong produces errors that look like tapeout's fault. In bash and zsh, single quotes, since `!` breaks inside double quotes in bash. In PowerShell, single quotes. In cmd, double quotes, since `^` is cmd's escape character. bash, zsh and PowerShell split an unquoted `;`, which matters for two-output formulas. And if quotes reach tapeout itself, because cmd passes single quotes through, the error says so.

Under the quick start, Windows gets its own `curl.exe` line, and a note that double-clicking a console program only flashes a window. A macOS browser download may need its quarantine flag removed. There's no Linux-on-ARM binary, and the `curl` line fails cleanly there because of `-f`, rather than saving an HTML error page as `tapeout`. These are the things that go wrong in the first minute on someone else's machine, and the first minute is when a judge decides.

The `curl` line is tested too, from the outside: the release workflow's smoke test downloads the published binary on Linux, two Macs and Windows, the way a judge would, as the day-zero chapter describes.

## The demo GIF

The GIF at the top of the README is recorded, not drawn. It's made by [vhs](https://github.com/charmbracelet/vhs) from a script in the repository, `docs/demo.tape`, so it can be regenerated from the code at any time:

```text
cargo build --release && cargo build --features blind-lvs --target-dir target/blind && vhs docs/demo.tape
```

vhs is a tool run from outside the project. Like the coverage and mutation tools, it never becomes a dependency.

The script has four beats, about 40 seconds in all, each introduced by a shell comment typed on screen so a viewer with the sound off still knows what they're looking at:

1. **"a full adder: 1+1+1 = 11 in binary. s = sum, co = carry"**, then `tapeout 's = a^b^c; co = a&b | c&(a^b)'`. I chose the full adder over the running example because it's a design a viewer can check in their head: two outputs, the sum and the carry, and 1+1+1 is 3, binary 11.
2. **"now swap two wires: legal metal, wrong pins"**, then the same formula with `--break swap`. An X appears on each of the two crossed pins, the first XOR's B pin and the A pin of the carry's first NAND, the one that reads `a` and `b`, and the verdict lines end:

   ```text
   planted: nets b and a swapped at cell 0 (XR2) pin B and cell 2 (ND2) pin A
   DRC   pass     wiring rules: 0 violations
   LVS   FAIL     structural: cell 0 (XR2) pin B: expected net b, found net a
                  (functional: output s is 0 at a=1 b=0 c=0, should be 1)
   ATPG  not run  the layout failed LVS
   caught: the planted swap was found by LVS (structural and functional)
   ```

   I chose the swap over a short because a short is the fault every wiring check catches. A swap is legal metal, so DRC passes it, and only LVS, pin by pin and row by row, sees it: the sum is now wrong on row 100. (The GIF before commit `dc7d9ab` showed `--break short`; a later fresh-clone review pointed out that it hid the one fault only LVS can catch. Until commit `dea5ec8` the swap was the first XOR's own two inputs, which an XOR doesn't care about, so the functional check passed and the punchline was a chip that still worked.)

3. **"now it checks itself on 20 random chips"**, then `tapeout verify 20`: six check lines, the skipped count and PASS.
4. **"now blind its LVS to pins on purpose: verify must fail"**, then `cargo run -q --features blind-lvs --target-dir target/blind -- verify 20`: the same self-checks on a build whose LVS skips its structural half, failing on the first design, with the bug block that says the bug was planted. The verify chapter explains the switch.

That's the README's argument in four beats: it builds a chip, its checks catch a broken one that looks fine, the checks themselves are checked, and you watch that last claim fail when it should. The fourth beat came from the H48 fresh-clone review: a self-check seen only passing proves little, and until then the GIF only ever showed PASS. The blind build is made before the recording starts, so the beat shows the run, not the compiler. The window is 960 × 880 pixels, with a 16-point font and the Catppuccin Mocha theme.

The setup at the start of the script is hidden: it puts the freshly built release binary on the `PATH` and sets a plain `$ ` prompt, so the recording shows `tapeout`, the command a judge would type, and not a path into `target/release`.

## The video

The launch video is separate from the GIF. Its voice is AI-generated, with Kokoro, and it was composed with HyperFrames. The README said so in its section on AI tools until commit `ed8f7ec` took the sentence out, to go back in when the video is linked. The next chapter still says it.

## How it's tested

At commit `9c5f9d5`, `tests/repo.rs` has six tests: `release_builds_no_feature`, which keeps every `blind-*` switch out of the release workflow, `no_dependencies_in_manifest`, `readme_examples_run`, `readme_claims_name_real_tests`, `claim_bullets_name_tests`, and `readme_line_counts_match_the_code`, which recounts the line counts in the README's code tour, and CI passed on that commit on Linux, macOS and Windows. The book has a test of its own of the same kind: CI builds it with mdbook on every push, and its code samples are included from `src/` by anchor, so a sample can't drift from the code it shows.

## What's next

The README says how I used AI tools in a few lines. The next chapter says the same thing at more length.
