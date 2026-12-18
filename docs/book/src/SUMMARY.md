# Summary

[Introduction](introduction.md)

# Part I: Before the clock

- [Why I'm building this](why.md)
- [The rules I set myself](rules.md)
- [A crash course in chip design](crash-course.md)

# Part II: The pipeline

- [Day zero: skeleton, lints, CI and releases](day-zero.md)
- [Parsing a formula](parsing.md)
- [Synthesis: from formula to gates](synthesis.md)
- [Placement: a spot for every gate](placement.md)
- [Routing: drawing the wires](routing.md)
- [Extraction and DRC: reading the metal back](extract-drc.md)
- [LVS: does the layout compute the formula?](lvs.md)
- [The factory test: stuck wires and the smallest test set](factory-test.md)
- [Drawing the chip in a terminal](render.md)
- [The command line: errors, exit codes and hostile input](cli.md)

# Part III: Checking the checkers

- [Property tests and fuzzing](properties.md)
- [The corruption sweep](sweep.md)
- [Planting a fault on purpose: --break](break.md)
- [Self-checks without Rust: verify](verify.md)
- [What a pass does not mean](limits.md)

# Part IV: Shipping

- [The README and the demo](readme-demo.md)
- [How I used AI tools](ai-tools.md)
- [What I'd do next](next.md)
