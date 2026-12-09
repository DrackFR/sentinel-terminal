//! SPEC-0009 §4.14 (A2.1): unchecked code lives only under `src/sys/`. Every other Rust file of
//! the crate (sources, tests, benches) is free of the keyword and of the lint allowance; every
//! file under `src/sys/` carries the two lint attributes.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn unchecked_code_only_under_src_sys() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let sys = root.join("src").join("sys");
    // Built at run time so this file does not contain the token it searches for.
    let keyword = ["un", "safe"].concat();
    let allowance = format!("allow({keyword}_code)");
    let mut files = Vec::new();
    for dir in ["src", "tests", "benches"] {
        rust_files(&root.join(dir), &mut files);
    }
    let mut offenders = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        if file.starts_with(&sys) {
            assert!(
                text.contains(&format!("#![{allowance}]")),
                "{}: missing the module allowance",
                file.display()
            );
            assert!(
                text.contains("#![deny(clippy::undocumented_unsafe_blocks, clippy::multiple_unsafe_ops_per_block)]"),
                "{}: missing the lint attributes",
                file.display()
            );
            continue;
        }
        let token = text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|word| word == keyword);
        if token || text.contains(&allowance) {
            offenders.push(file.display().to_string());
        }
    }
    assert!(offenders.is_empty(), "outside src/sys: {offenders:?}");
}
