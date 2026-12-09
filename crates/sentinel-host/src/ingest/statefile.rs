//! Host state files (quota ledgers, history floor): write-ahead atomic replacement
//! (SPEC-0026 §0.5.5 "Persistence"). Blocking; callers run it in `spawn_blocking`.
//!
//! Each snapshot goes to a unique temp file `<name>.<seq>.tmp` (mode `0600` on Unix),
//! which is `sync_all`ed and renamed over `<name>`; the folder is synced on Unix. A
//! Windows sharing violation on the rename is retried at most 5 times over 250 ms.
//! These are host state files, never analytical data (rule W4 does not apply).

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

/// Atomically replaces `dir/name` with `bytes`.
///
/// # Errors
/// Any I/O error; the previous file is then left as it was.
pub(crate) fn replace(dir: &Path, name: &str, seq: u64, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join(format!("{name}.{seq}.tmp"));
    let target = dir.join(name);
    {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    let mut attempt = 0;
    loop {
        match fs::rename(&tmp, &target) {
            Ok(()) => break,
            Err(err) if attempt < 5 && err.kind() == io::ErrorKind::PermissionDenied => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                return Err(err);
            }
        }
    }
    #[cfg(unix)]
    {
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// Creates `dir` (owner-only on Unix).
pub(crate) fn ensure_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(dir)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)
    }
}

/// Removes stale `*.tmp` files left by an interrupted write.
pub(crate) fn remove_stale_tmp(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "tmp") {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}

/// Reads a file; `Ok(None)` when it does not exist.
pub(crate) fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}
