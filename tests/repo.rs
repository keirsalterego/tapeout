//! Checks on the repository itself, not on the program: the claims the
//! README makes about the project have to stay true as the code changes.
//!
//! The first one is "zero dependencies". It is easy to say and easy to break
//! by accident: one `cargo add` for a convenience crate, and the binary a
//! judge downloads is no longer std-only. So the claim is a test.

// The helpers here aren't `#[test]` functions, so clippy's "allow unwrap in
// tests" setting doesn't reach them; a failed unwrap is a failed test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

/// Reads a file from the repository root.
fn repo_file(name: &str) -> String {
    let path = format!("{}/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {path}: {e}"))
}

/// `Cargo.toml` declares no dependency table of any kind (normal, dev, build,
/// or target-specific), and `Cargo.lock` lists exactly one package: tapeout
/// itself. Checking the lock file too catches a dependency added some way the
/// manifest check would miss, such as a workspace inheriting one.
#[test]
fn no_dependencies_in_manifest() {
    let manifest = repo_file("Cargo.toml");
    for line in manifest.lines().map(str::trim) {
        let is_table = line.starts_with('[') && line.ends_with(']');
        assert!(
            !(is_table && line.contains("dependencies")),
            "Cargo.toml declares a dependency table: {line}"
        );
    }
    let lock = repo_file("Cargo.lock");
    let packages: Vec<&str> = lock
        .lines()
        .filter_map(|l| l.strip_prefix("name = "))
        .collect();
    assert_eq!(packages, ["\"tapeout\""], "Cargo.lock lists other packages");
}
