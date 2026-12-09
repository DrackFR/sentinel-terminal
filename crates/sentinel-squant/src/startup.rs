//! Per-spawn check of everything Python runs before the sandbox hook is armed (SPEC-0009
//! §4.8.1, A2.1 TL-2/TL-3).
//!
//! The import system finds a start-up module by searching directories in order, preferring a
//! package directory, then an extension module, then a source file (or its matching cached
//! bytecode), then a sourceless `.pyc`. Hashing the source files proves nothing on its own: a
//! planted `__pycache__` file, package directory, extension module, earlier path hit or `._pth`
//! file replaces or disables the guard. Therefore the records hold **complete non-recursive
//! listings** of every directory the start-up imports search, plus the SHA-256 of every
//! start-up file, and every spawn compares the live state with them exactly.
//!
//! * `EnvStartup` (scope `env:<dir>`): the search path recorded at provisioning
//!   (`<env python> -I -S`, then the env's site directories), listings of the env's watched
//!   directories, and hashes of `pyvenv.cfg`, every `.pth` file, the modules their import lines
//!   name, and the `sitecustomize` package (with its bytecode).
//! * `InterpreterManifest` (scope `python:<install>`): every file (with its SHA-256) and every
//!   directory of the managed installation. Per spawn only the **start-up subset** is
//!   re-checked: the listings of the interpreter's search-path directories, their
//!   `__pycache__`, the start-up packages and the executable's directory, and the hashes of the
//!   executable, its shared libraries, the `encodings` package and the [`STARTUP_STDLIB`]
//!   modules. The full manifest is checked at provisioning and at the first spawn after start.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::SQuantError;

/// Standard-library modules loaded when the hook is armed (top-level names), compiled from the
/// pinned CPython 3.12.16 on Windows and Linux (union, plus the frozen start-up modules named
/// by §4.8.1). A test spawns a worker and requires every file-backed module present at
/// hook-arm time to be covered.
pub(crate) const STARTUP_STDLIB: &[&str] = &[
    "__future__",
    "_collections_abc",
    "_ctypes",
    "_posixsubprocess",
    "_sitebuiltins",
    "_socket",
    "_struct",
    "_weakrefset",
    "abc",
    "codecs",
    "collections",
    "contextlib",
    "copyreg",
    "ctypes",
    "encodings",
    "enum",
    "functools",
    "genericpath",
    "importlib",
    "io",
    "json",
    "keyword",
    "locale",
    "ntpath",
    "operator",
    "os",
    "posixpath",
    "re",
    "reprlib",
    "select",
    "signal",
    "site",
    "stat",
    "struct",
    "subprocess",
    "threading",
    "types",
    "warnings",
    "zipimport",
];

/// The first-sorting `.pth` the `squant` wheel installs (only line: `import sitecustomize`).
pub(crate) const SANDBOX_PTH: &str = "00-squant-sandbox.pth";
/// Its exact bytes.
pub(crate) const SANDBOX_PTH_BYTES: &[u8] = b"import sitecustomize\n";

fn ends_with_ci(name: &str, suffix: &str) -> bool {
    name.len() >= suffix.len()
        && name.is_char_boundary(name.len() - suffix.len())
        && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

fn stem(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

/// Whether `site` would skip `path` as hidden (§4.8 A2.1 review fix, H1): Windows
/// `FILE_ATTRIBUTE_HIDDEN`, macOS `UF_HIDDEN`; Linux has no such flag.
pub(crate) fn is_hidden(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const UF_HIDDEN: u32 = 0x8000;
        meta.st_flags() & UF_HIDDEN != 0
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = meta;
        false
    }
}

/// `pyvenv.cfg` exactly as the pinned `uv` 0.13.13 writes it (probed on Windows and Linux):
/// `home`, `implementation`, `uv`, `version_info`, `include-system-site-packages = false`,
/// `prompt`, LF line endings. `home` is taken from the file only when it resolves to the
/// managed install (Windows: its directory; Unix: its `bin`), directly or through uv's
/// minor-version link; everything else is rendered.
pub(crate) fn expected_pyvenv_cfg(
    actual: &str,
    install: &Path,
    uv_version: &str,
    python: &str,
    prompt: &str,
) -> Option<String> {
    let home = actual.lines().next()?.strip_prefix("home = ")?;
    let resolved = canonical(Path::new(home));
    let expected_home = if cfg!(windows) {
        canonical(install)
    } else {
        canonical(install).join("bin")
    };
    if resolved != expected_home {
        return None;
    }
    Some(format!(
        "home = {home}\nimplementation = CPython\nuv = {uv_version}\nversion_info = {python}\ninclude-system-site-packages = false\nprompt = {prompt}\n"
    ))
}

/// The §4.8 "Every interpreter of an env is guarded" provisioning rule, items 1–4 (A2.1 review
/// fix, B1), over the live env. Returns the first violation, naming the file.
pub(crate) fn rule_violation(env_dir: &Path, site: &Path) -> Option<String> {
    // 1. pyvenv.cfg keeps the system site-packages out; no other pyvenv.cfg, no `._pth`.
    let cfg = std::fs::read_to_string(env_dir.join("pyvenv.cfg")).unwrap_or_default();
    let isolated = cfg.lines().any(|l| {
        l.split_once('=').is_some_and(|(k, v)| {
            k.trim()
                .eq_ignore_ascii_case("include-system-site-packages")
                && v.trim().eq_ignore_ascii_case("false")
        })
    });
    if !isolated {
        return Some("pyvenv.cfg does not set include-system-site-packages = false".into());
    }
    let mut stack = vec![env_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path);
                continue;
            }
            if name.eq_ignore_ascii_case("pyvenv.cfg") && dir != env_dir {
                return Some(format!("{} (a second pyvenv.cfg)", path.display()));
            }
            if ends_with_ci(&name, "._pth") {
                return Some(format!("{} (a ._pth file)", path.display()));
            }
        }
    }
    // 2. Earlier site directories: `<env>` itself (Windows: a site directory before site-packages;
    // checked on every OS) holds no `.pth` in any letter case.
    if let Ok(entries) = std::fs::read_dir(env_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if ends_with_ci(&name, ".pth") {
                return Some(format!(
                    "{} (a .pth before the sandbox guard)",
                    env_dir.join(&name).display()
                ));
            }
        }
    }
    // 3. The last directory: ours exists exactly; nothing ending in .pth compares lower.
    let has_runtime = site.join("squant").exists() || site.join("sitecustomize").exists();
    let names: Vec<String> = std::fs::read_dir(site)
        .map(|r| {
            r.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    if has_runtime {
        let own = site.join(SANDBOX_PTH);
        let regular = std::fs::symlink_metadata(&own).is_ok_and(|m| m.is_file());
        if !names.iter().any(|n| n == SANDBOX_PTH)
            || !regular
            || std::fs::read(&own).ok().as_deref() != Some(SANDBOX_PTH_BYTES)
        {
            return Some(format!(
                "{} (missing or not the shipped file)",
                own.display()
            ));
        }
        if is_hidden(&own) {
            // `site` skips a hidden .pth: every other .pth would run before the hook (H1).
            return Some(format!("{} (hidden: site would skip it)", own.display()));
        }
    }
    for name in &names {
        if ends_with_ci(name, ".pth") && name != SANDBOX_PTH && name.as_str() < SANDBOX_PTH {
            return Some(format!(
                "{} (sorts before {SANDBOX_PTH})",
                site.join(name).display()
            ));
        }
    }
    // 4. `sitecustomize` resolves to the shipped package in the last directory, and nothing
    // named `usercustomize` exists.
    if has_runtime {
        for name in &names {
            let s = stem(name);
            if (s.eq_ignore_ascii_case("sitecustomize") && name != "sitecustomize")
                || s.eq_ignore_ascii_case("usercustomize")
            {
                return Some(format!(
                    "{} (shadows the sandbox guard)",
                    site.join(name).display()
                ));
            }
        }
        if let Ok(entries) = std::fs::read_dir(env_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let s = stem(&name);
                if s.eq_ignore_ascii_case("sitecustomize")
                    || s.eq_ignore_ascii_case("usercustomize")
                {
                    return Some(format!(
                        "{} (shadows the sandbox guard)",
                        env_dir.join(&name).display()
                    ));
                }
            }
        }
    }
    None
}

/// Items 1–3 of the rule applied to a recorded `EnvStartup` body (per spawn): a record that
/// lists a `.pth` in `<env>`, an early-sorting `.pth`, a second `pyvenv.cfg` or a `._pth` is
/// refused even though its tag is valid.
pub(crate) fn recorded_rule_violation(body: &str, site_rel: &str) -> Option<String> {
    for line in body.lines() {
        let Some(rest) = line.strip_prefix("list ") else {
            continue;
        };
        // "list <rel dir> <F|D> <name>"; the rel dir may be empty ("list  F name").
        let (dir, entry) = match rest.find(" F ").or_else(|| rest.find(" D ")) {
            Some(i) => (&rest[..i], &rest[i + 3..]),
            None => continue,
        };
        if entry.eq_ignore_ascii_case("pyvenv.cfg") && !dir.is_empty() {
            return Some(format!("{dir}/{entry} (a second pyvenv.cfg)"));
        }
        if ends_with_ci(entry, "._pth") {
            return Some(format!("{dir}/{entry} (a ._pth file)"));
        }
        if dir.is_empty() && ends_with_ci(entry, ".pth") {
            return Some(format!("{entry} (a .pth in the env root)"));
        }
        if dir == site_rel
            && ends_with_ci(entry, ".pth")
            && entry != SANDBOX_PTH
            && entry < SANDBOX_PTH
        {
            return Some(format!("{dir}/{entry} (sorts before {SANDBOX_PTH})"));
        }
    }
    None
}

/// Bytecode cache tag of the pinned interpreter.
const CACHE_TAG: &str = "cpython-312";

/// Canonical form of an existing path (junctions and symlinks resolved, e.g. uv's
/// minor-version link `cpython-3.12-…` to `cpython-3.12.16-…`); the path itself otherwise.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The executable with its directory canonicalized (the file name is kept: on Unix the env's
/// `python` is a symlink whose own directory is the one to watch).
fn canonical_executable(executable: &Path) -> PathBuf {
    match (executable.parent(), executable.file_name()) {
        (Some(dir), Some(name)) => canonical(dir).join(name),
        _ => executable.to_path_buf(),
    }
}

fn sha256_hex(path: &Path) -> String {
    crate::uv_env::sha256_file_hex(path).unwrap_or_else(|| "unreadable".into())
}

fn rel(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Complete non-recursive listing `"<F|D> <name>"` of `dir`, or `["absent"]`.
fn listing(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec!["absent".into()];
    };
    let mut out: Vec<String> = entries
        .flatten()
        .map(|e| {
            let kind = if e.file_type().is_ok_and(|t| t.is_dir()) {
                "D"
            } else {
                "F"
            };
            format!("{kind} {}", e.file_name().to_string_lossy())
        })
        .collect();
    out.sort();
    if cfg!(any(windows, target_os = "macos")) {
        // Case-insensitive file systems: a case variant of an existing name is a difference.
        let lower: BTreeSet<String> = out.iter().map(|l| l.to_lowercase()).collect();
        if lower.len() != out.len() {
            out.push("case-collision".into());
        }
    }
    out
}

fn add_tree(root: &Path, files: &mut BTreeSet<PathBuf>, dirs: &mut BTreeSet<PathBuf>) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        dirs.insert(dir.clone());
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    stack.push(path);
                } else {
                    files.insert(path);
                }
            }
        }
    }
}

/// The files a module name resolves to in one search directory (any form the import system
/// would take), and the directories to watch for it.
fn resolve_module(
    entry: &Path,
    name: &str,
    files: &mut BTreeSet<PathBuf>,
    dirs: &mut BTreeSet<PathBuf>,
) {
    let package = entry.join(name);
    if package.is_dir() {
        add_tree(&package, files, dirs);
    }
    if let Ok(read) = std::fs::read_dir(entry) {
        for e in read.flatten() {
            let file_name = e.file_name().to_string_lossy().into_owned();
            if file_name.split('.').next() == Some(name) && e.file_type().is_ok_and(|t| t.is_file())
            {
                files.insert(e.path());
            }
        }
    }
    let cache = entry.join("__pycache__");
    dirs.insert(cache.clone());
    if let Ok(read) = std::fs::read_dir(&cache) {
        for e in read.flatten() {
            let file_name = e.file_name().to_string_lossy().into_owned();
            if file_name.starts_with(&format!("{name}.{CACHE_TAG}")) {
                files.insert(e.path());
            }
        }
    }
}

/// Watched directories and start-up files of the interpreter part of the start-up set.
pub(crate) fn interpreter_startup_set(
    install: &Path,
    search_path: &[PathBuf],
    executable: &Path,
) -> (BTreeSet<PathBuf>, BTreeSet<PathBuf>) {
    let mut files = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    let install = canonical(install);
    let install = install.as_path();
    let executable = canonical_executable(executable);
    let executable = executable.as_path();
    let entries: Vec<&PathBuf> = search_path
        .iter()
        .filter(|p| p.starts_with(install))
        .collect();
    for entry in &entries {
        dirs.insert((*entry).clone());
        dirs.insert(entry.join("__pycache__"));
        for name in STARTUP_STDLIB {
            resolve_module(entry, name, &mut files, &mut dirs);
        }
    }
    if cfg!(unix) {
        // The env's `python` is a symlink to `<base>/bin/python3.12`: CPython honours a `._pth`
        // beside the resolved executable too (A2.1 review fix, item 3); `<base>/lib` holds
        // `libpython*`.
        if let Some(real_dir) = dunce::canonicalize(executable)
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
        {
            if real_dir.starts_with(install) {
                dirs.insert(real_dir);
            }
        }
        dirs.insert(install.join("lib"));
    }
    if let Some(exe_dir) = executable.parent() {
        dirs.insert(exe_dir.to_path_buf());
        if exe_dir.starts_with(install) {
            files.insert(executable.to_path_buf());
            if let Ok(read) = std::fs::read_dir(exe_dir) {
                for e in read.flatten() {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    if n.ends_with(".dll") || n.contains(".so") || n.starts_with("libpython") {
                        files.insert(e.path());
                    }
                }
            }
        }
    }
    (dirs, files)
}

/// The search path of the start-up imports, recorded at provisioning: `<env python> -I -S`
/// (no `site`, so no env code runs), then the env's site directories.
pub(crate) fn probe_search_path(
    env_python: &Path,
    env_dir: &Path,
    site: &Path,
) -> Result<Vec<PathBuf>, SQuantError> {
    let mut cmd = std::process::Command::new(env_python);
    cmd.env_clear();
    if let Some(root) = std::env::var_os("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", root);
    }
    let out = cmd
        .args(crate::uv_env::HOST_PYTHON_FLAGS)
        .args(["-c", "import sys, json; print(json.dumps(sys.path))"])
        .current_dir(env_dir)
        .output()
        .map_err(|e| SQuantError::io("probe the interpreter search path", e))?;
    if !out.status.success() {
        return Err(SQuantError::Provision(
            "cannot read the interpreter search path".into(),
        ));
    }
    let raw: Vec<String> = serde_json::from_slice(&out.stdout)
        .map_err(|e| SQuantError::Provision(format!("unreadable search path: {e}")))?;
    let mut path: Vec<PathBuf> = raw
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(|p| canonical(Path::new(&p)))
        .collect();
    if cfg!(windows) {
        path.push(canonical(env_dir));
    }
    path.push(canonical(site));
    Ok(path)
}

/// Body of the `EnvStartup` record (or the live equivalent): the search path, then the listings
/// of the env's watched directories and the hashes of the env's start-up files.
pub(crate) fn env_snapshot(
    env_dir: &Path,
    site: &Path,
    search_path: &[PathBuf],
    executable: &Path,
) -> String {
    let mut lines: Vec<String> = search_path
        .iter()
        .enumerate()
        .map(|(i, p)| format!("path {i:03} {}", p.to_string_lossy()))
        .collect();
    let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
    let mut files: BTreeSet<PathBuf> = BTreeSet::new();
    dirs.insert(env_dir.to_path_buf());
    files.insert(env_dir.join("pyvenv.cfg"));
    for entry in search_path.iter().filter(|p| p.starts_with(env_dir)) {
        dirs.insert(entry.clone());
        dirs.insert(entry.join("__pycache__"));
    }
    let executable = canonical_executable(executable);
    if let Some(exe_dir) = executable.parent().filter(|d| d.starts_with(env_dir)) {
        dirs.insert(exe_dir.to_path_buf());
    }
    let names: Vec<String> = std::fs::read_dir(site)
        .map(|r| {
            r.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    for name in &names {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".pth") {
            let path = site.join(name);
            for line in std::fs::read_to_string(&path).unwrap_or_default().lines() {
                let Some(rest) = line
                    .strip_prefix("import ")
                    .or_else(|| line.strip_prefix("import\t"))
                else {
                    continue;
                };
                for module in rest.split(';').next().unwrap_or_default().split(',') {
                    let top = module.trim().split([' ', '.']).next().unwrap_or_default();
                    if !top.is_empty() {
                        resolve_module(site, top, &mut files, &mut dirs);
                    }
                }
            }
            files.insert(path);
        } else if lower.starts_with("sitecustomize") || lower.starts_with("usercustomize") {
            let path = site.join(name);
            if path.is_dir() {
                add_tree(&path, &mut files, &mut dirs);
            } else {
                files.insert(path);
            }
        }
    }
    resolve_module(site, "sitecustomize", &mut files, &mut dirs);
    for dir in &dirs {
        for entry in listing(dir) {
            lines.push(format!("list {} {entry}", rel(dir, env_dir)));
        }
    }
    for file in &files {
        lines.push(format!("hash {} {}", rel(file, env_dir), sha256_hex(file)));
    }
    lines.sort();
    lines.join("\n") + "\n"
}

/// Body of the full `InterpreterManifest`: `D <dir>` for every directory and
/// `F <sha256> <file>` for every file of the installation.
pub(crate) fn full_manifest(install: &Path) -> Result<String, SQuantError> {
    let mut files = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    if !install.is_dir() {
        return Err(SQuantError::Provision("managed interpreter missing".into()));
    }
    add_tree(install, &mut files, &mut dirs);
    let mut lines: Vec<String> = dirs
        .iter()
        .map(|d| format!("D {}", rel(d, install)))
        .collect();
    lines.extend(
        files
            .iter()
            .map(|f| format!("F {} {}", sha256_hex(f), rel(f, install))),
    );
    lines.sort();
    Ok(lines.join("\n") + "\n")
}

/// Parsed full manifest: relative file → hash, and the set of relative directories.
struct Manifest {
    files: BTreeMap<String, String>,
    dirs: BTreeSet<String>,
}

fn parse_manifest(body: &[u8]) -> Manifest {
    let text = String::from_utf8_lossy(body);
    let mut files = BTreeMap::new();
    let mut dirs = BTreeSet::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("F ") {
            if let Some((hash, path)) = rest.split_once(' ') {
                files.insert(path.to_owned(), hash.to_owned());
            }
        } else if let Some(rest) = line.strip_prefix("D ") {
            dirs.insert(rest.to_owned());
        }
    }
    Manifest { files, dirs }
}

/// Per-spawn interpreter check: the live listings of the watched interpreter directories and
/// the hashes of the start-up files must equal what the full manifest records.
pub(crate) fn interpreter_subset_matches(
    install: &Path,
    manifest_body: &[u8],
    search_path: &[PathBuf],
    executable: &Path,
) -> bool {
    let manifest = parse_manifest(manifest_body);
    let (dirs, files) = interpreter_startup_set(install, search_path, executable);
    for dir in &dirs {
        if !dir.starts_with(install) {
            continue;
        }
        let r = rel(dir, install);
        let prefix = if r.is_empty() {
            String::new()
        } else {
            format!("{r}/")
        };
        let mut expected: Vec<String> = manifest
            .dirs
            .iter()
            .filter_map(|d| {
                d.strip_prefix(&prefix)
                    .filter(|c| !c.is_empty() && !c.contains('/'))
                    .map(|c| format!("D {c}"))
            })
            .chain(manifest.files.keys().filter_map(|f| {
                f.strip_prefix(&prefix)
                    .filter(|c| !c.contains('/'))
                    .map(|c| format!("F {c}"))
            }))
            .collect();
        expected.sort();
        let recorded_present = r.is_empty() || manifest.dirs.contains(&r);
        let live = listing(dir);
        let live_absent = live == ["absent"];
        if recorded_present == live_absent {
            return false;
        }
        if !live_absent && live != expected {
            return false;
        }
    }
    for file in &files {
        if !file.starts_with(install) {
            continue;
        }
        match manifest.files.get(&rel(file, install)) {
            Some(hash) if *hash == sha256_hex(file) => {}
            _ => return false,
        }
    }
    true
}

/// Installs whose full manifest was verified in this process (first spawn after start).
static FULLY_VERIFIED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Whether the full manifest of `install` still has to be checked in this process.
pub(crate) fn needs_full_check(install: &Path) -> bool {
    FULLY_VERIFIED
        .lock()
        .map_or(true, |v| !v.iter().any(|p| p == install))
}

pub(crate) fn mark_fully_verified(install: &Path) {
    if let Ok(mut v) = FULLY_VERIFIED.lock() {
        if !v.iter().any(|p| p == install) {
            v.push(install.to_path_buf());
        }
    }
}

pub(crate) fn forget_fully_verified(install: &Path) {
    if let Ok(mut v) = FULLY_VERIFIED.lock() {
        v.retain(|p| p != install);
    }
}
