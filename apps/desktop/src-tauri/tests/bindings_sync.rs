//! SPEC-0006 §4.3: `apps/desktop/src/ipc/bindings.ts` is exactly the tauri-specta export
//! (`specta_typescript::Typescript::default()`, BigInt behavior left at `Fail`).
//!
//! Regenerate with `SENTINEL_WRITE_BINDINGS=1 cargo test -p sentinel-desktop --test
//! bindings_sync`; CI never sets it, so it never mutates the tree. The comparison ignores
//! only a `core.autocrlf` CRLF checkout of the committed LF file.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

fn committed_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src/ipc/bindings.ts")
}

#[test]
fn bindings_ts_is_byte_identical_to_the_specta_export() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("bindings.ts");
    sentinel_desktop_lib::export_bindings(&out).unwrap();
    let generated = std::fs::read_to_string(&out).unwrap();
    assert!(!generated.contains('\r'));
    if std::env::var_os("SENTINEL_WRITE_BINDINGS").is_some_and(|v| v == "1") {
        std::fs::write(committed_path(), &generated).unwrap();
    }
    let committed = std::fs::read_to_string(committed_path())
        .unwrap()
        .replace("\r\n", "\n");
    assert!(
        committed == generated,
        "bindings.ts is stale: run SENTINEL_WRITE_BINDINGS=1 cargo test -p sentinel-desktop --test bindings_sync"
    );
}

#[test]
fn bindings_list_exactly_the_control_commands() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("bindings.ts");
    sentinel_desktop_lib::export_bindings(&out).unwrap();
    let text = std::fs::read_to_string(&out).unwrap();
    // `__TAURI_INVOKE("name"` or `__TAURI_INVOKE<T>("name"`.
    let mut invoked: Vec<String> = text
        .match_indices("__TAURI_INVOKE")
        .filter_map(|(i, m)| {
            let rest = &text[i + m.len()..];
            let open = rest.find("(\"")?;
            if rest[..open].contains('\n') {
                return None;
            }
            let name = &rest[open + 2..];
            Some(name[..name.find('"')?].to_owned())
        })
        .collect();
    invoked.sort();
    let mut control: Vec<String> = sentinel_desktop_lib::control_command_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    control.sort();
    assert_eq!(invoked, control);
    for binary in sentinel_desktop_lib::commands::BINARY_COMMANDS {
        assert!(
            !invoked.iter().any(|c| c == binary),
            "{binary} must not be specta-typed"
        );
    }
    for dto in [
        "OhlcvArrowArgs",
        "MacroPitArrowArgs",
        "SubscriptionHandleDto",
        "FrameHeaderDto",
        "IpcError",
    ] {
        assert!(
            text.contains(&format!("export type {dto} ")),
            "{dto} exported"
        );
    }
}

#[test]
fn no_wire_dto_uses_a_64_bit_integer() {
    // BigIntExportBehavior::Fail: the export itself fails on i64/u64/usize/i128. It
    // succeeded above; also prove no `bigint` leaked into the bindings.
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("bindings.ts");
    sentinel_desktop_lib::export_bindings(&out).unwrap();
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(!text.contains("bigint"));
}
