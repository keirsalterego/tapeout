//! Snapshot tests: the exact bytes the binary prints for the showcase
//! designs, kept in `tests/snapshots/`.
//!
//! These are not evidence that anything is *correct*: a snapshot only says
//! "the output hasn't changed", and a wrong drawing would be snapshotted as
//! happily as a right one. The correctness claims rest on the oracles in
//! `tests/oracles.rs` and `tests/properties.rs`. Snapshots catch two other
//! things. A change to placement, routing or rendering that moves even one
//! character shows up here, and the README's pasted full adder must equal
//! its snapshot, so the README can't go stale unnoticed. And CI runs this
//! file on Linux, macOS and Windows, so passing it there means the same
//! formula prints byte-identical output on all three: no hash-ordered
//! iteration, no platform line endings, no locale.
//!
//! To accept a deliberate change, run `UPDATE_SNAPSHOTS=1 cargo test --test
//! render_regression` and review the diff by eye before committing it.

// The helpers here aren't `#[test]` functions, so clippy's "allow unwrap in
// tests" setting doesn't reach them; a failed unwrap is a failed test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use support::tapeout;

/// The showcase designs, each with the file its output is kept in: the
/// README's lead design and its full adder (the GIF shows the adder too),
/// and the NAND, multiplexer, 3-input XOR and majority the book walks
/// through.
const SHOWCASE: [(&str, &str); 6] = [
    ("hero", "(a&b)|~c"),
    ("nand", "~(a&b)"),
    ("mux", "y = s&a | ~s&b"),
    ("xor3", "a^b^c"),
    ("majority", "y = a&b | a&c | b&c"),
    ("full_adder", "s = a^b^c; co = a&b | c&(a^b)"),
];

/// Each showcase design prints exactly its snapshot, byte for byte, with
/// `--no-color` (colour codes would tie the files to a terminal).
#[test]
fn snapshots_match() {
    let update = std::env::var_os("UPDATE_SNAPSHOTS").is_some();
    for (name, formula) in SHOWCASE {
        let path = format!("{}/tests/snapshots/{name}.txt", env!("CARGO_MANIFEST_DIR"));
        let r = tapeout(["--no-color", formula]);
        assert_eq!(r.code, 0, "{formula}: {}", r.stderr);
        if update {
            std::fs::write(&path, &r.stdout).unwrap();
            continue;
        }
        let want = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{path}: {e} (run with UPDATE_SNAPSHOTS=1 to create it)"));
        assert_eq!(r.stdout, want, "{formula} no longer matches {path}");
    }
    // The README pastes the full adder's output; it must be the snapshot.
    let readme =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md")).unwrap();
    let adder = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/snapshots/full_adder.txt"
    ))
    .unwrap();
    assert!(
        readme.contains(&format!("```text\n{adder}```")),
        "the README's full adder output is stale"
    );
}
