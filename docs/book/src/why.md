# Why I'm building this

This chapter has no code. It covers the event I'm building tapeout for, the lane I picked inside it, why the idea is chip design, and why the language is Rust with no dependencies. Most of what comes later in the book follows from these four choices, so I want them written down before the clock starts.

## The event

[Code Olympics Winter Championship 2026](https://codeolympics.com/winter-2026/brief/) is an online competition run by Hackathon Raptors. The build window is 72 hours, from Friday 18 December, 18:00 UTC, to Monday 21 December, 18:00 UTC. Any language is allowed, and you can enter alone or in a team of up to four. I'm entering alone.

Three rules shape my week more than any others.

- **All code is written inside the window.** Planning before kickoff is allowed; writing project code isn't. The brief puts it plainly: "The commit history should show the build, so commit often."
- **AI tools are allowed, with a condition.** "Someone on the team must be able to explain every part of the code, and the README says how you used the tools." On a team of one, that someone is me.
- **The submission is a public GitHub repository** with a README that names the lane, says how to run the project, explains the main decisions and says how AI tools were used, plus one way to see the project: a live link, a build or a short video. My repository stays private while I build and goes public three hours before the deadline, in time to submit.

### The four lanes

The brief calls them disciplines. Each team picks one, with one project:

| Lane | The constraint | What the judges reward |
|---|---|---|
| Sprint | 300 lines, standard library only | how much useful, working software fits in the budget |
| Precision | ship your own test suite | correct behaviour under hostile input, and tests that cover the edge cases |
| Endurance | no size limit | finished scope, and how well the parts hold together |
| Freestyle | open topic | originality, and how far the idea is taken |

Every project, in every lane, is scored on the same four criteria. Functionality is 30%: it works as described, handles bad input without crashing, and runs from the README. Discipline Mastery is 30%, and means whatever the lane rewards. Code Quality is 20%: readable structure, sensible names, comments that explain why. Innovation is 20%: an approach the judges didn't expect, or a familiar problem solved in a better way.

## Why Precision

The brief's description of the lane is short: "Ship your own test suite. Build something where being right matters: a parser, a calculator, a converter, a scheduler." Then it says how the judges check it:

- The test suite is in the repository and runs with one command, written in the README. For tapeout that command is `cargo test`.
- The judges run the suite from a clean checkout, then read the tests.
- Then they feed the program inputs of their own: "empty, malformed, huge or ambiguous".
- "Name the edge cases you cover. If there is a case you do not handle, say so in the README. A claim with no test behind it counts against you."

I like this lane because "right" has a definite meaning in it, and the judges come to check. A judge might type an empty formula, paste one from a word processor with curly quotes in it, or hand the program thirty thousand bytes of brackets. Each of those needs a clear error message, and a test that proves it gets one.

The last rule cuts both ways. A claim with no test behind it counts against me, so I plan to end every claim in the README with the name of the test behind it, and to add a test that fails if a README claim names a test that doesn't exist.

## Why chip design

I wanted one sharp idea with a result anyone can check. When I read through the results of earlier editions of this event, several of the award winners were focused command-line tools with one clear job. That's the shape I'm aiming for.

Chip design suits the Precision lane because the whole field is organised around checking. A bug in software can be fixed by shipping an update. A mistake in a chip's wiring can't be patched once the chip is made: fixing it means new masks and another trip through the factory. So before anything is made, every layout is checked against the factory's rules for the drawing, which is DRC (design-rule checking), and against the circuit it is supposed to be, which is LVS (layout versus schematic). After the chips are made, every one of them is tested, with a set of inputs chosen to expose manufacturing defects. Each of those checks gives a yes or no answer, and each answer can itself be checked. That's exactly what a Precision entry needs.

Size is what makes it work in 72 hours. tapeout accepts at most 4 inputs, so a design has at most 2^4 = 16 input patterns. Every check can try every pattern, and the smallest factory test can be shown to be the smallest by trying the smaller sets. At the size of the running example, `(a&b)|~c`, you can work out the circuit and its factory test by hand, and the crash course does.

There's a second layer, and it's the part I find most interesting. If DRC and LVS say "pass", how do I know they would ever say "fail"? The checks can be tested too: plant a fault on purpose and watch a check catch it, or try every single wire-segment and via edit near a finished layout's metal and make sure each one is caught or proved harmless. Part III of this book is about that.

If you test software for a living, here's another way in. A wire stuck at 0 or at 1 is a mutant of the circuit, and a test input kills it if the output changes. tapeout looks for the fewest inputs that kill every mutant that can be killed, and lists the ones that can't, the way a mutation-testing report lists equivalent mutants.

## Why Rust, and why no dependencies

Rust gives me three things this lane needs.

- **One file to download.** I can't assume a judge has Rust installed. A Rust program compiles to a single executable, and my release pipeline builds one each for Linux, macOS (Apple silicon and Intel) and Windows. The Linux one is statically linked, so it doesn't depend on the system's C library. A judge without Rust downloads one file and runs it.
- **The compiler as a reviewer.** Errors are values (`Result`), a `match` has to handle every case, and clippy lints can forbid the shortcuts that panic. A judge's input should end in a clear error message, not a panic; Rust lets me turn much of that into rules the build enforces. The next chapter lists them.
- **Speed.** My plan has `cargo test` build and check 500 random designs, plus thousands of fuzz inputs (random and deliberately damaged text, to see whether anything panics), inside a 20-second budget. Native code makes that budget realistic.

The Precision lane allows libraries, so zero dependencies is my choice, not a rule of the event. My reasons:

- A judge's `cargo test` has nothing to download beyond the Rust toolchain itself, so nothing between my last commit and their run can change.
- Every line that runs is code I wrote and can explain, which is what the brief's AI rule asks of me anyway.
- What I'd otherwise pull in is small: a random number generator for the property tests (tests that check a rule on many random designs instead of on one hand-picked case), a loop that runs those tests over many seeds, and terminal colour codes. Each is small enough to write and test myself.

`Cargo.toml` has no `[dependencies]`, `[dev-dependencies]` or `[build-dependencies]` table, and I plan a test that fails if one ever appears. (It exists now: `no_dependencies_in_manifest`.) The tools I use to measure the project from outside, such as coverage, mutation testing and the GIF recorder, never become dependencies.

The cost is real. A property-testing library would shrink a failing case down to a minimal one; mine won't. When a random test fails, I get the seed and the formula that failed, and I shrink by hand if I need to.

## What I'm not building

Naming the cases I don't handle is part of the lane, so here they are, up front. tapeout has no sequential logic (no flip-flops, no clock), no timing analysis, no transistor-level or analogue layout, no process data, and no GDS output (GDSII is a standard file format for handing a layout to a factory). There's no GUI and no way to bring your own gate library. It doesn't share gates between parts of a formula: `~a&b | ~a&c` builds the inverter for `a` twice. And synthesis doesn't simplify tautologies away: the library builds `a | ~a` from gates, even though its output is always 1, and notes it. The command line reads the truth table first and refuses it, as it refuses `1`.

## What's next

The next chapter is the rules I set myself before kickoff: the limits on what tapeout accepts and why, and the rules for how I write the code.
