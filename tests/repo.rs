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

mod support;

/// Splits a shell line into words the way sh does for the quoting the README
/// uses: single quotes and double quotes group, and an unquoted `#` starts a
/// comment. Returns the words and the comment text.
fn shell_words(line: &str) -> (Vec<String>, String) {
    let (mut words, mut word, mut quote, mut started) = (Vec::new(), String::new(), None, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '#') => return (finish(words, word, started), chars.collect()),
            (None, ' ' | '\t') => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, '\'' | '"') => {
                quote = Some(c);
                started = true;
            }
            (Some(q), _) if c == q => quote = None,
            _ => {
                word.push(c);
                started = true;
            }
        }
    }
    (finish(words, word, started), String::new())
}

/// Ends a word list with the word in progress, if there is one.
fn finish(mut words: Vec<String>, word: String, started: bool) -> Vec<String> {
    if started {
        words.push(word);
    }
    words
}

/// Every `tapeout` command in the README's shell blocks runs as the README
/// says it does: exit 0, or the code its `# exit N` comment gives. Lines in
/// `text` blocks are output, not commands, so they're skipped, and so are
/// `verify` lines (`tapeout verify` has its own tests, and one run takes a
/// second or two). Each distinct line runs once.
#[test]
fn readme_examples_run() {
    let readme = repo_file("README.md");
    let mut shell = false;
    let mut seen = std::collections::BTreeSet::new();
    for line in readme.lines() {
        if let Some(info) = line.strip_prefix("```") {
            shell = !shell && ["sh", "bash", "console", "powershell", "bat"].contains(&info.trim());
            continue;
        }
        let cmd = line.trim_start();
        let is_tapeout = ["tapeout ", "./tapeout ", ".\\tapeout.exe "]
            .iter()
            .any(|p| cmd.starts_with(p));
        if !shell || !is_tapeout || cmd.contains(" verify") || !seen.insert(cmd.to_owned()) {
            continue;
        }
        let (words, comment) = shell_words(cmd);
        let want = comment
            .trim()
            .strip_prefix("exit ")
            .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
            .map_or(0, |n| n.parse().unwrap());
        let mut args = vec!["--no-color".to_owned()];
        args.extend(words.into_iter().skip(1));
        let r = support::tapeout(args);
        assert_eq!(r.code, want, "README line: {cmd}\n{}", r.stderr);
    }
    assert!(seen.len() >= 8, "only {} README commands found", seen.len());
}

/// Every test the README cites exists: each name after `test:` or `tests:`,
/// and each backticked name in the last column of a table row. A claim that
/// names a test that was renamed or deleted fails here, not in a judge's
/// reading.
#[test]
fn readme_claims_name_real_tests() {
    let readme = repo_file("README.md");
    let mut names = Vec::new();
    let backticked = |s: &str| -> Vec<String> {
        s.split('`')
            .skip(1)
            .step_by(2)
            .filter(|w| {
                w.contains('_')
                    && w.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            })
            .map(str::to_owned)
            .collect()
    };
    for line in readme.lines() {
        for (i, _) in line.match_indices("test") {
            let rest = &line[i..];
            if let Some(after) = rest
                .strip_prefix("tests: ")
                .or_else(|| rest.strip_prefix("test: "))
            {
                names.extend(backticked(after.split(')').next().unwrap_or(after)));
            }
        }
        if line.starts_with('|') {
            let cells: Vec<&str> = line.trim_end_matches('|').split('|').collect();
            names.extend(backticked(cells.last().unwrap_or(&"")));
        }
    }
    let mut sources = String::new();
    for dir in [
        "src",
        "src/render",
        "src/drc",
        "src/lvs",
        "src/corrupt",
        "tests",
    ] {
        let Ok(entries) = std::fs::read_dir(format!("{}/{dir}", env!("CARGO_MANIFEST_DIR"))) else {
            continue;
        };
        for e in entries.flatten() {
            if e.path().extension().is_some_and(|x| x == "rs") {
                sources += &std::fs::read_to_string(e.path()).unwrap();
            }
        }
    }
    assert!(
        names.len() >= 30,
        "only {} test names found in the README",
        names.len()
    );
    for name in &names {
        assert!(
            sources.contains(&format!("fn {name}(")),
            "README cites `{name}`, which is not a test"
        );
    }
}
