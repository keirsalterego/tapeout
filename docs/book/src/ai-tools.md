# How I used AI tools

The event allows AI tools, with a condition, quoted in the first chapter: "Someone on the team must be able to explain every part of the code, and the README says how you used the tools." On a team of one, that someone is me. This chapter is the longer version of the README's section "How I used AI tools". It says the same things, and it adds only what anyone can check in the git history.

I built tapeout with Claude Code, Anthropic's coding agent, running Claude Opus 5.5.

## Before kickoff: the plan

Before kickoff, as the rules allow, I wrote the design and the test plan with Claude Code's help: the pipeline, the limits, every error message, and the test tables. No code was written before 18 December, 18:00 UTC.

Part I of this book speaks as of that moment, and you can see the plan in it: the rules chapter sets the limits and explains why each one is where it is, and lists the oracles I planned for each kind of answer, before any of them existed. Where a chapter says "planned", a later chapter shows the code.

The first commit in the repository, `1d89091` (`chore: project skeleton, lints, licence`), is at 18:11 UTC on 18 December, eleven minutes after kickoff. Every commit is timestamped inside the window.

## The first two hours: agents in parallel

In the two hours after kickoff, Claude Code agents wrote the stages in parallel from that plan, each in its own git branch, and I reviewed and merged them. The merges are in the history, with the branch names:

| Time (UTC, 18 Dec) | Merge |
|---|---|
| 18:38 | `task1-parse` |
| 18:46 | `book` |
| 18:54 | `task3-4-place-route` |
| 18:57 | `task7-cli` |
| 18:58 | `task5-extract-drc` |
| 19:04 | `task2-synth` |
| 19:11 | `book` |
| 19:15 | `task7-render`, `task8-atpg` |
| 19:22 | `task6-lvs` |

The commit that joined the stages into one run, `0b39e1f` (`feat(cli): end-to-end run, terminal render, exit codes`), is at 19:24 UTC, and it's tagged `v0.0.1-mvp`. That's why the history shows the pipeline working about 90 minutes after kickoff.

## After that: one session, and review agents as judges

After the first two hours, the code and tests were written in a single session. Independent review agents acted as judges: a hostile tester, a fresh-clone reviewer and a code reviewer. Each round is named by the hour it ran in, so the H31 reviews ran 31 hours after kickoff. Their findings were fixed, each in its own commit, and every finding about what tapeout does got a test; a finding about wording was fixed in the text it was about.

This book cites those fixes where they happened, by commit, so the reviews are visible in the chapters they changed. Three examples, one from each:

- **The hostile tester** found that the echo under an error printed invisible characters raw, so a right-to-left override in a formula could reverse the error line on screen. Commit `1752c8c` fixed it, and `invisible_chars_escaped_in_error_echo` is the test. That's the README's own example, and the command-line chapter tells the story.
- **The fresh-clone reviewer** read the README the way a judge would and found that its bold line claimed the suite ran every command on the page, when it skipped `verify`, `curl` and `cargo`. Commit `a3796d6` made the line say exactly what `readme_examples_run` does. The README chapter covers it.
- **The code reviewer** pointed out that the corruption sweep's bucket logic had a path, counting an edit as missed, that sound checkers never take, so no test ran it. Commit `c64e29e` made the referee a function with its own test, `referee_counts_a_moved_connection_as_missed`. The sweep chapter covers it.

A finding that became a test stays fixed after the review is over.

## The book

This book in `docs/book/` was drafted by an agent from the code and checked against it. Two things keep it tied to the code:

- **Code samples are included, not copied.** Every block of Rust in these chapters comes from `src/` or `tests/` through an mdbook include with a named anchor, so it's the code as it is, and it can't drift.
- **Output is pasted from real runs.** The blocks of tapeout's output come from running the binary, and the chapters say which commit it was built from.

The introduction sets the rule for every statement in the book: you can check it against the code, the tests or the git history.

## The video

The launch video's voice is AI-generated, with Kokoro, and the video was composed with HyperFrames. The README carried this sentence until commit `ed8f7ec` took it out, to go back in when the video is linked.

## What I can explain

The README's section ended with one sentence when it was first written (commit `613e496`), and this chapter still ends with it: I can walk through every stage; the book is that walk-through.
