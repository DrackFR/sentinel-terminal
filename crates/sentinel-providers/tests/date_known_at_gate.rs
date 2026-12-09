//! SPEC-0028 §4.4.7 grep gate: no `known_at` in `src/{official,brapi}/**` is derived from
//! `date_to_timestamp` (midnight UTC of a date-only field is look-ahead, Rule D3).

#![allow(clippy::print_stdout)] // the gate token is printed by design (SPEC-0028 §4.4.7)

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn date_known_at_gate() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root.join("official"), &mut files);
    rust_files(&root.join("brapi"), &mut files);
    assert!(files.len() > 5, "scanned {} files", files.len());
    let mut offenders = Vec::new();
    for file in &files {
        // The helper's own definition (and its unit test) live in common.rs.
        if file.ends_with(Path::new("official").join("common.rs")) {
            continue;
        }
        let text = std::fs::read_to_string(file).unwrap_or_default();
        for (n, line) in text.lines().enumerate() {
            if line.contains("date_to_timestamp(") {
                offenders.push(format!("{}:{}: {}", file.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "date_to_timestamp in known_at paths: {offenders:#?}"
    );
    let common =
        std::fs::read_to_string(root.join("official").join("common.rs")).unwrap_or_default();
    assert!(common.contains("pub(crate) fn date_known_at(date: Date, tz: &TimeZone)"));
    println!("DATE_KNOWN_AT_OK files={}", files.len());
}
