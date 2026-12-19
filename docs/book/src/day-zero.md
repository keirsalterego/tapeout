# Day zero: skeleton, lints, CI and releases

Kickoff was at 18:00 UTC on 18 December. Before any chip code, I set up the empty project: a manifest with the lints from the rules chapter, a binary that can say exactly which build it is, CI on three operating systems, and a release pipeline that builds binaries and then runs them on fresh machines. None of this is chip design. It decides how every later change gets checked, though, so it goes in before everything else.

This chapter walks through it file by file. The files are included straight from the repository, so they show each file as it is now, not as it was on day zero. Where a file has changed since, I say what changed and when.

## The timeline

Git and the CI logs give the order of events, all on 18 December (UTC):

| Time | What happened |
|---|---|
| 18:00:00 | kickoff |
| 18:11:50 | `1d89091` chore: project skeleton, lints, licence |
| 18:17:55 | `30ac6ac` feat(cli): print the build identity with -V and --version |
| 18:17:55 | `0db67e3` ci: fmt, clippy, doc, book and tests on three OSes, plus the release pipeline |
| 18:18:03 | CI starts on `main`; all six jobs pass |
| 18:18:59 | the release workflow starts on the tag `v0.0.0-rc.1` |
| 18:19:46 | the prerelease is published with four binaries |
| 18:19:55 to 18:20:06 | the smoke jobs run each binary on a fresh runner, and the Linux one again inside Alpine |
| 18:21:21 | `e18b36a` build: strip release binaries; run CI on branch pushes only |

The `-rc` tag was a dry run of the release pipeline, so once the smoke jobs had passed I deleted the release and its tag.

## The manifest

Here is `Cargo.toml`:

```toml
{{#include ../../../Cargo.toml}}
```

**Edition and toolchain.** The crate uses edition 2024 and declares `rust-version = "1.87"`. I build with Rust 1.98.1, but CI also runs the tests on 1.87, so nobody needs a recent toolchain to check my work. Two facts sit behind the number. Edition 2024 needs Rust 1.85 or newer. And `std::io::pipe`, which `broken_pipe_no_panic` uses to hand the binary a pipe whose reader is already gone, became stable in 1.87. Declaring 1.87 also rules out let-chains, which became stable in 1.88; the msrv job in CI (msrv is short for minimum supported Rust version) makes sure I don't use them by accident.

**Metadata.** A description, the MIT licence, the repository and a few keywords. One keyword is `atpg`, the usual abbreviation for automatic test pattern generation; in tapeout that means exhaustive fault simulation plus an exact minimum test set.

**No dependencies.** There is no `[dependencies]`, `[dev-dependencies]` or `[build-dependencies]` table, and since commit `b5b4c19` a test, `no_dependencies_in_manifest`, fails if one appears. The lock file shows the result. It lists exactly one package, tapeout itself:

```toml
{{#include ../../../Cargo.lock}}
```

**Lints.** The `[lints]` tables are the ones the rules chapter explains: no unsafe code, no `unwrap` or `expect` outside tests, no `println!` or `eprintln!`, a doc comment on every item, and a warning for long functions.

**Profiles.** `[profile.test]` sets `opt-level = 1`. The property tests will do real work for every case, and a little optimisation keeps `cargo test` fast without making the build itself slow. `[profile.dist]` is the profile the release binaries are built with. It inherits from `release` and adds link-time optimisation, which lets the compiler optimise across the whole program at link time. That's slower to build, so everyday `--release` builds don't pay for it.

`strip = true` arrived at 18:21, after the dry run. Judges download the release binary, and the symbols in it are of no use to them. I measured the static Linux binary on a local build of the same commit: 485,496 bytes before stripping and 397,880 after, printing the same version line. That binary held little more than the version line; the comment in the manifest above has the measurement I redid on 19 December, on the full program: 2,533,392 bytes before and 692,816 after.

**The typos table.** The last table arrived at 18:26 with the netlist types, when the cell labels ND2, NR2 and XR2 entered the code. The spell checker reads those as misspellings of AND, NOR and XOR, so the manifest allows them, along with one more short word. Since `801ec65` it also skips commit hashes in backticks, which are hex and can contain a "word" the checker would flag. Keeping that in `Cargo.toml` saves a file in the repository root.

## clippy.toml

```toml
{{#include ../../../clippy.toml}}
```

Tests may call `unwrap` and `expect`, because a panic inside a test is a failing test, which is exactly what should happen. The function-length threshold drops from clippy's default of 100 lines to 60.

## Line endings: .gitattributes

```text
{{#include ../../../.gitattributes}}
```

`* text=auto eol=lf` tells git to store text files with LF line endings and to check them out with LF on every operating system, Windows included. Without it, a Windows checkout can turn LF into CRLF, and any test that compares text byte for byte would fail there and nowhere else.

`tests/snapshots/* -text` goes one step further for the saved output files the render tests compare against: git never converts their line endings at all, so they stay exactly as written.

On day zero the `.gitignore` held a single line, `/target`; the book builds into `target/book`, so its output is ignored too. Since `61ea8ac` it also ignores `/tapeout` and `/tapeout.exe`, because the README has judges download the release binary inside their clone.

## The library and the binary

On day zero, `src/lib.rs` was a crate doc comment and one attribute, `#![warn(missing_docs)]`, so every public item added later has to come with documentation. The later chapters show what it grew into.

`src/main.rs` did one thing: print the build identity for `-V` or `--version`. The file has since grown into the whole command line, which the command-line chapter covers, so instead of including it here I'll point at the day-zero version, [`src/main.rs` at commit `30ac6ac`](https://github.com/keirsalterego/tapeout/blob/30ac6ac/src/main.rs), and describe it. Today's file still builds the same line the same way; the hash lookup has moved into a small helper, `commit`.

I keep the binary thin. The library does the work and the binary turns its results into bytes and an exit code, so nearly everything can be unit-tested without starting a process. On day zero the only behaviour is `-V` or `--version`, anywhere among the arguments. Any other arguments exit 0 and print nothing, for now.

**Why a version line on day zero.** The release pipeline below downloads each binary on a fresh machine and needs it to prove which build it is. `version_line` prints three things: the crate version, the commit, and the platform. The commit comes from `GITHUB_SHA`, which GitHub Actions sets in every step, and `option_env!` reads it while the binary is being compiled, so the hash is baked into the file. A local build has no such variable and prints `dev` instead of guessing. I take the hash with `get(..7)` rather than slicing with `[..7]`, because slicing panics if the string is shorter than that, and this way the worst case is printing the whole string.

**Why `writeln!`.** `println!` panics if the write fails. Writing with `writeln!` to a locked stdout hands the failure back as an error instead. On Unix, Rust's runtime ignores the SIGPIPE signal, so writing to a pipe whose reader has gone away doesn't kill the process; it comes back as a `BrokenPipe` error. The reader has everything it wanted at that point, so I exit 0. Any other write failure is a real error, and I exit 1.

Here's what it prints, from a local build of commit `0db67e3`:

```text
$ ./target/debug/tapeout --version
tapeout 0.1.0 (dev, linux-x86_64)
$ ./target/debug/tapeout --version > /dev/full; echo $?
1
```

That build failed without a word. A build of commit `aaa7061` prints the same version line and still exits 1 on the full disk, and it now says why on stderr; the command-line chapter shows that message.

And here are the lines the smoke jobs printed for the dry-run release, built in CI from the same commit:

```text
tapeout 0.1.0 (0db67e3, linux-x86_64)
tapeout 0.1.0 (0db67e3, macos-aarch64)
tapeout 0.1.0 (0db67e3, macos-x86_64)
tapeout 0.1.0 (0db67e3, windows-x86_64)
```

Rust names the platform `macos` and the Apple-silicon architecture `aarch64`, while the release asset is called `tapeout-Darwin-arm64`. The asset names follow what `uname -s` and `uname -m` print on each machine, because that's what the one-line install command will use to pick the right file.

The single test, `version_line_shape`, pins the prefix `tapeout 0.1.0 (` that the smoke job checks for.

## CI

```yaml
{{#include ../../../.github/workflows/ci.yml}}
```

On day zero CI had four jobs. Two came later: `coverage` (commit `8e679b3`) fails the push if line or region coverage drops below 97%, and `quoting` (commit `b4fb1a6`) runs the README's quoting table, row by row, in bash, zsh, PowerShell and cmd.

**lint** runs the cheap checks in one job, to save Actions minutes while the repository is private: `cargo fmt --check`, clippy with `-D warnings` (so every warning fails the build), `cargo doc` with warnings denied, the typos spell checker, and `mdbook build`, so this book has to build on every push. The spell checker and mdbook are pinned to exact versions, like the toolchain.

**test** runs on Linux, macOS and Windows. Judges will use all three, the release ships a binary for each, and my determinism rule promises byte-identical output on all three. Windows is the one most likely to differ: it gives the main thread a 1 MB stack by default, and its terminals and line endings have habits of their own. The job builds the tests with `cargo test --no-run` before running them, so that on Linux the `timeout 30` around the run measures the tests and not the compiler. `fail-fast: false` keeps one failing OS from cancelling the others, so I see every OS's result.

**msrv** installs Rust 1.87 and runs `cargo +1.87 test`. It's the only job that doesn't use the pinned toolchain, because its whole purpose is to check the oldest Rust I promise.

**tier2** runs `cargo test --release -- --include-ignored` with `TAPEOUT_CASES=10000`: the same checks at 10,000 random cases, plus the bigger tests that `cargo test` skips by default. It's a separate job so that the one command a judge runs stays well inside its 30-second budget (20 seconds is my target), while the slow runs still happen on every push and give their own pass or fail. On day zero there was nothing to ignore yet, so it ran the one test in release mode.

Every job except msrv installs Rust 1.98.1, the pin in `RUST_PIN`, so a new stable release of Rust can't turn a green commit red overnight. `concurrency` cancels an older run of the same branch when a newer push arrives, and the token is read-only.

The run on `main` at 18:18 passed all six jobs: lint, the three test jobs, msrv and tier 2. With exactly one test in the crate, green meant the plumbing worked and nothing more.

The dry run turned up one waste. Pushing the tag started the whole CI a second time, on a commit it had already checked. Since `e18b36a`, CI runs only on branch pushes and pull requests; a tag runs the release workflow and nothing else.

## Releases

```yaml
{{#include ../../../.github/workflows/release.yml}}
```

The release workflow runs when I push a tag starting with `v`. It has three jobs.

**build** makes four binaries:

| Asset | Built on | How |
|---|---|---|
| `tapeout-Linux-x86_64` | Linux | the musl target, which links everything in statically |
| `tapeout-Darwin-arm64` | an Apple-silicon Mac | natively |
| `tapeout-Darwin-x86_64` | the same kind of Mac | cross-compiled after adding the Intel target with rustup |
| `tapeout-Windows-x86_64.exe` | Windows | with `+crt-static`, so the C runtime is inside the binary |

musl is a small C library made to be linked into a program whole; glibc, the usual one on Linux, is normally loaded from the machine at run time. So the Linux binary needs nothing from the machine it runs on: the build log's `file` line for the dry run says "static-pie linked". The Windows one runs without the Visual C++ redistributable installed. macOS has no supported way to link a program fully statically, so the two Mac binaries link only against the system libraries every Mac ships with.

**publish** downloads the four binaries, writes `SHA256SUMS`, one line per binary in the format `sha256sum -c` reads (added in `43de62a`), and creates the GitHub release. It needs every build job, so a release goes out with all four binaries or not at all. A tag with `-rc` in it becomes a prerelease, and anything else becomes the latest release. The install line the README carries points at the latest release, so a dry run can never be what a judge downloads.

**smoke** is the reason the pipeline exists. On four fresh runners (Linux, an Apple-silicon Mac, an Intel Mac and Windows) it downloads the binary for that machine and runs it, the way a judge without Rust would. It checks the download against `SHA256SUMS`, then checks that `--version` starts with `tapeout 0.1.0 (`. For a full release it also runs the running example, `'(a&b)|~c'`, the same formula with `--break swap`, and `verify 20`. On day zero the `verify` line waited until `--help` listed it; since `a3796d6` it runs unconditionally, and the `--break swap` line arrived in the same commit. On Linux it runs the binary again inside an Alpine container. Alpine is built on musl rather than glibc, so a binary that runs there carries everything it needs.

The smoke job lives in the same workflow as the release, rather than in a separate workflow triggered by the new release. GitHub doesn't start new workflow runs from events caused by a workflow's own token, so a separate `on: release` workflow would never fire.

While the repository is private, downloading a release asset needs authentication, and an anonymous download fails. So the smoke job reads `github.event.repository.private` and, while that's true, downloads with `gh release download`, authenticated with the workflow's token. Once the repository is public it switches to `curl`, and for a full release it runs the README's install line exactly as a judge would type it.

The dry run at 18:19 did all of that: four builds, a prerelease, and the version line from every smoke runner and from Alpine.

## What day zero proves, and what it doesn't

At the end of day zero, every push is formatted, lint-clean and documented, the book builds, the tests pass on three operating systems and on Rust 1.87, and a tag produces four binaries that run on machines that have never seen the code. That's the whole of it. There's one test, and it checks a version string. Nothing here says anything about chips yet.

## What's next

The pipeline starts where the user does: with the text of a formula. The next chapter is the parser, and the limits and error messages it enforces.
