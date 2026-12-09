//! Real-data isolation guard (SPEC-0027 §4.2).
//!
//! [`locate`] says whether a path lies inside a protected folder. A dev or test store
//! refuses `Inside` **and** `Unresolvable` (fail-closed). The guard only stats and
//! canonicalizes; it never creates anything.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// Where a candidate path lies relative to a protected root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Outside,
    Inside,
    /// The path cannot be told apart from the root; the reason is fixed text.
    Unresolvable(&'static str),
}

/// Where `candidate` lies relative to `root`. Pure apart from stat/canonicalize; never
/// creates anything. A root that cannot be canonicalized makes every candidate
/// `Unresolvable`.
#[must_use]
pub fn locate(candidate: &Path, root: &Path) -> Location {
    let root = match Resolved::new(root) {
        Ok(root) => root,
        Err(_) => return Location::Unresolvable("the protected folder cannot be resolved"),
    };
    match canonical(candidate) {
        Ok(candidate) => root.locate(&candidate),
        Err(reason) => Location::Unresolvable(reason),
    }
}

/// A protected root resolved once, so one check can compare many candidates.
pub(crate) struct Resolved {
    canonical: PathBuf,
    #[cfg(unix)]
    identity: Option<(u64, u64)>,
}

impl Resolved {
    pub(crate) fn new(root: &Path) -> Result<Self, &'static str> {
        let canonical = canonical(root)?;
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            fs::metadata(&canonical)
                .ok()
                .map(|meta| (meta.dev(), meta.ino()))
        };
        Ok(Self {
            canonical,
            #[cfg(unix)]
            identity,
        })
    }

    /// `candidate` must already be in canonical form.
    pub(crate) fn locate(&self, candidate: &Path) -> Location {
        if is_prefix(&self.canonical, candidate) {
            return Location::Inside;
        }
        #[cfg(unix)]
        if let Some(identity) = self.identity {
            use std::os::unix::fs::MetadataExt;
            // Bind mounts: an existing ancestor with the root's (dev, ino) is the root.
            for ancestor in candidate.ancestors() {
                if let Ok(meta) = fs::metadata(ancestor) {
                    if (meta.dev(), meta.ino()) == identity {
                        return Location::Inside;
                    }
                }
            }
        }
        Location::Outside
    }
}

/// Component-wise prefix test: case-insensitive on Windows and macOS, byte-exact elsewhere.
fn is_prefix(root: &Path, candidate: &Path) -> bool {
    let mut candidate = candidate.components();
    for part in root.components() {
        match candidate.next() {
            Some(other) if same(part, other) => {}
            _ => return false,
        }
    }
    true
}

fn same(a: Component<'_>, b: Component<'_>) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        a.as_os_str().to_string_lossy().to_lowercase()
            == b.as_os_str().to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// The canonical form of §4.2 (steps 1–7). Errors are fixed reasons.
pub(crate) fn canonical(path: &Path) -> Result<PathBuf, &'static str> {
    // 1. Windows: valid Unicode only, then the textual alias rules.
    #[cfg(windows)]
    let aliased = windows::alias_path(path)?;
    #[cfg(windows)]
    let path = aliased.as_path();
    // 2. Lexical absolute form (GetFullPathNameW on Windows), then the alias rules again.
    let absolute = std::path::absolute(path).map_err(|_| "cannot make the path absolute")?;
    #[cfg(windows)]
    let absolute = windows::alias_path(&absolute)?;
    // A share is never dev or test data (step 5); refuse before any network I/O.
    #[cfg(windows)]
    windows::refuse_device_or_share(&absolute, false)?;
    // 3. The nearest existing ancestor.
    let mut existing = None;
    for ancestor in absolute.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => {
                if fs::metadata(ancestor).is_err() {
                    return Err("dangling link");
                }
                existing = Some(ancestor);
                break;
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err("unreadable ancestor"),
        }
    }
    let existing = existing.ok_or("no existing ancestor")?;
    // 4. Resolve links, junctions, 8.3 names, subst drives and volume spellings.
    let resolved = fs::canonicalize(existing).map_err(|_| "cannot canonicalize")?;
    #[cfg(windows)]
    let resolved = windows::alias_path(&resolved)?;
    // 5. Windows: no device or network form may remain.
    #[cfg(windows)]
    windows::refuse_device_or_share(&resolved, true)?;
    // 6. The missing tail must be plain names.
    let tail = absolute
        .strip_prefix(existing)
        .map_err(|_| "unreadable ancestor")?;
    for part in tail.components() {
        match part {
            Component::Normal(name) => {
                if cfg!(windows) && name.to_string_lossy().contains(':') {
                    return Err("alternate data stream in a missing path");
                }
            }
            _ => return Err("dot segment in a missing path"),
        }
    }
    // 7.
    Ok(resolved.join(tail))
}

#[cfg(windows)]
mod windows {
    use std::path::{Path, PathBuf};

    pub(super) fn alias_path(path: &Path) -> Result<PathBuf, &'static str> {
        let text = path.to_str().ok_or("not valid Unicode")?;
        Ok(PathBuf::from(alias(text)))
    }

    /// Step 5 (and its early form before any I/O).
    pub(super) fn refuse_device_or_share(path: &Path, canonical: bool) -> Result<(), &'static str> {
        let text = path.as_os_str().to_string_lossy();
        let bytes = text.as_bytes();
        let unc = bytes.len() >= 2 && is_sep(bytes[0]) && is_sep(bytes[1]);
        if !unc {
            return Ok(());
        }
        let device = bytes.len() >= 4 && matches!(bytes[2], b'?' | b'.') && is_sep(bytes[3]);
        match (device, canonical) {
            (true, true) => Err("device path"),
            (true, false) => Ok(()),
            (false, _) => Err("network path"),
        }
    }

    fn is_sep(byte: u8) -> bool {
        byte == b'\\' || byte == b'/'
    }

    /// P1, P2 then P3 (§4.2), on the string form; `\` and `/` both separate.
    pub(super) fn alias(text: &str) -> String {
        let text = p1(text);
        let text = p2(&text);
        p3(&text)
    }

    /// `\\?\X:` / `\\.\X:` at the end or before a separator become `X:`.
    fn p1(text: &str) -> String {
        let bytes = text.as_bytes();
        let prefixed = bytes.len() >= 6
            && is_sep(bytes[0])
            && is_sep(bytes[1])
            && matches!(bytes[2], b'?' | b'.')
            && is_sep(bytes[3])
            && bytes[4].is_ascii_alphabetic()
            && bytes[5] == b':'
            && (bytes.len() == 6 || is_sep(bytes[6]));
        if prefixed {
            text[4..].to_owned()
        } else {
            text.to_owned()
        }
    }

    /// `\\?\UNC\host\share\…` (any case) becomes `\\host\share\…`.
    fn p2(text: &str) -> String {
        let bytes = text.as_bytes();
        let prefixed = bytes.len() >= 8
            && is_sep(bytes[0])
            && is_sep(bytes[1])
            && bytes[2] == b'?'
            && is_sep(bytes[3])
            && bytes[4..7].eq_ignore_ascii_case(b"UNC")
            && is_sep(bytes[7]);
        if prefixed {
            format!(r"\\{}", &text[8..])
        } else {
            text.to_owned()
        }
    }

    /// `\\<loopback or this computer>\X$\rest` becomes `X:\rest`.
    fn p3(text: &str) -> String {
        let bytes = text.as_bytes();
        if bytes.len() < 3 || !is_sep(bytes[0]) || !is_sep(bytes[1]) {
            return text.to_owned();
        }
        let rest = &text[2..];
        let Some(host_end) = rest.find(['\\', '/']) else {
            return text.to_owned();
        };
        let host = &rest[..host_end];
        let after_host = &rest[host_end + 1..];
        let share_end = after_host.find(['\\', '/']).unwrap_or(after_host.len());
        let share = &after_host.as_bytes()[..share_end];
        let tail = &after_host[share_end..];
        let admin_share = share.len() == 2 && share[0].is_ascii_alphabetic() && share[1] == b'$';
        if !admin_share || !is_this_machine(host) {
            return text.to_owned();
        }
        let drive = char::from(share[0]);
        if tail.is_empty() {
            format!("{drive}:\\")
        } else {
            format!("{drive}:{tail}")
        }
    }

    fn is_this_machine(host: &str) -> bool {
        let loopback = ["localhost", "127.0.0.1", "::1", "[::1]"];
        if loopback.iter().any(|name| host.eq_ignore_ascii_case(name)) {
            return true;
        }
        std::env::var("COMPUTERNAME")
            .ok()
            .filter(|name| !name.is_empty())
            .is_some_and(|name| host.eq_ignore_ascii_case(&name))
    }

    #[cfg(test)]
    mod tests {
        use super::alias;

        #[test]
        fn windows_alias_vectors() {
            let vectors = [
                (r"\\?\C:\x\y", r"C:\x\y"),
                (r"\\.\c:", "c:"),
                (r"\\?\UNC\srv\share\x", r"\\srv\share\x"),
                (r"\\localhost\C$\x", r"C:\x"),
                (r"\\127.0.0.1\c$\x", r"c:\x"),
                (r"\\?\UNC\localhost\C$\x", r"C:\x"),
                (
                    r"\\?\Volume{00000000-0000-0000-0000-000000000000}\x",
                    r"\\?\Volume{00000000-0000-0000-0000-000000000000}\x",
                ),
                (r"\\?\GLOBALROOT\??\C:\x", r"\\?\GLOBALROOT\??\C:\x"),
                (r"\\.\PhysicalDrive0", r"\\.\PhysicalDrive0"),
                (r"\\?\CC:\x", r"\\?\CC:\x"),
            ];
            for (input, output) in vectors {
                assert_eq!(alias(input), output, "{input}");
            }
        }

        #[test]
        fn windows_alias_extra_forms() {
            assert_eq!(alias(r"\\?\unc\LOCALHOST\d$\x"), r"d:\x");
            assert_eq!(alias(r"\\[::1]\C$"), r"C:\");
            assert_eq!(alias(r"\\localhost\share\x"), r"\\localhost\share\x");
            assert_eq!(alias(r"\\localhost\CD$\x"), r"\\localhost\CD$\x");
            assert_eq!(alias("//?/C:/x"), "C:/x");
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn component_prefix_is_not_a_string_prefix() {
        let root = Path::new("/a/dev.sentinel.terminal");
        assert!(is_prefix(root, Path::new("/a/dev.sentinel.terminal/x")));
        assert!(is_prefix(root, root));
        assert!(!is_prefix(root, Path::new("/a/dev.sentinel.terminalX/x")));
        assert!(!is_prefix(root, Path::new("/a")));
    }
}
