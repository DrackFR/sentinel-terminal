//! SPEC-0027 §4.2 / §7: the real-data isolation guard. R = fake real root, D = sibling.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;

use common::Fake;
use sentinel_storage::{locate, Location};

#[test]
fn portable_vectors() {
    let fake = Fake::new();
    let (r, d) = (&fake.real, &fake.sibling);
    fs::create_dir_all(r.join("state").join("x")).unwrap();
    let inside = [
        r.clone(),
        r.join("state"),
        r.join("state").join("x").join(".."),
        d.join("..").join("dev.sentinel.terminal").join("data"),
    ];
    for path in inside {
        assert_eq!(locate(&path, r), Location::Inside, "{}", path.display());
    }
    let outside = [
        d.clone(),
        d.join("state").join("x"),
        fake.local().join("dev.sentinel.terminalX").join("state"),
        fake.local(),
    ];
    for path in outside {
        assert_eq!(locate(&path, r), Location::Outside, "{}", path.display());
    }
}

#[cfg(unix)]
#[test]
fn unix_links_dots_and_unresolvable_roots() {
    use std::os::unix::fs::symlink;
    let fake = Fake::new();
    let r = &fake.real;
    assert_eq!(
        locate(&r.join("missing").join("..").join("state"), r),
        Location::Unresolvable("dot segment in a missing path")
    );
    let link = fake.tmp.path().join("L");
    symlink(r, &link).unwrap();
    assert_eq!(locate(&link.join("state"), r), Location::Inside);
    let dangling = fake.tmp.path().join("dangling");
    symlink(fake.tmp.path().join("nowhere"), &dangling).unwrap();
    assert_eq!(
        locate(&dangling.join("state"), r),
        Location::Unresolvable("dangling link")
    );
    let bad_root = dangling.join("root");
    for candidate in [fake.sibling.clone(), r.clone(), fake.local()] {
        assert!(matches!(
            locate(&candidate, &bad_root),
            Location::Unresolvable(_)
        ));
    }
}

#[cfg(windows)]
mod windows {
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::*;

    fn text(path: &Path) -> String {
        path.to_str().unwrap().to_owned()
    }

    fn refused(location: &Location) -> bool {
        !matches!(location, Location::Outside)
    }

    /// The volume GUID path of `drive` (`\\?\Volume{…}\`) from `mountvol`.
    fn volume_guid(path: &Path) -> String {
        let drive = &text(path)[..1];
        let output = Command::new("mountvol")
            .raw_arg(format!("{drive}:\\ /L"))
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&output.stdout);
        let line = out
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with(r"\\?\Volume{"))
            .unwrap_or_else(|| panic!("mountvol gave no volume GUID: {out}"));
        line.trim_end_matches('\\')
            .trim_start_matches(r"\\?\")
            .to_owned()
    }

    /// Every spelling of `path` from §7 (drive letter, loopback shares, device forms).
    fn aliases(path: &Path) -> (Vec<String>, Vec<String>) {
        let s = text(path);
        let (drive, rest) = s.split_at(2);
        let letter = &drive[..1];
        let textual = vec![
            format!(r"\\?\{s}"),
            format!(r"\\.\{s}"),
            format!(r"\\localhost\{letter}${rest}"),
            format!(r"\\127.0.0.1\{}${rest}", letter.to_lowercase()),
            format!(r"\\?\UNC\localhost\{letter}${rest}"),
            format!(r"\\?\UNC\LOCALHOST\{letter}${rest}"),
        ];
        let guid = volume_guid(path);
        let device = vec![
            format!(r"\\?\GLOBALROOT\??\{s}"),
            format!(r"\\.\GLOBALROOT\??\{s}"),
            format!(r"\\?\{guid}{rest}"),
            format!(r"\\.\{guid}{rest}"),
        ];
        (textual, device)
    }

    #[test]
    fn windows_uppercase_is_inside() {
        let fake = Fake::new();
        let upper = PathBuf::from(text(&fake.real).to_uppercase()).join("STATE");
        assert_eq!(locate(&upper, &fake.real), Location::Inside);
    }

    #[test]
    fn windows_aliases_of_the_real_root_are_never_outside() {
        let fake = Fake::new();
        let target = fake.real.join("state").join("sub");
        fs::create_dir_all(&target).unwrap();
        let (textual, device) = aliases(&target);
        for alias in textual.iter().chain(&device) {
            let location = locate(Path::new(alias), &fake.real);
            assert!(refused(&location), "{alias} -> {location:?}");
        }
        // The textual forms map back to the drive path, so they are proven inside.
        for alias in &textual {
            assert_eq!(
                locate(Path::new(alias), &fake.real),
                Location::Inside,
                "{alias}"
            );
        }
    }

    #[test]
    fn windows_aliases_of_the_sibling_are_never_inside() {
        let fake = Fake::new();
        let target = fake.sibling.join("state").join("sub");
        fs::create_dir_all(&target).unwrap();
        let (textual, device) = aliases(&target);
        for alias in &textual {
            assert_eq!(
                locate(Path::new(alias), &fake.real),
                Location::Outside,
                "{alias}"
            );
        }
        for alias in &device {
            let location = locate(Path::new(alias), &fake.real);
            assert_ne!(location, Location::Inside, "{alias}");
        }
    }

    #[test]
    fn windows_unknown_volume_is_unresolvable() {
        let fake = Fake::new();
        let path = Path::new(
            r"\\?\Volume{00000000-0000-0000-0000-000000000000}\dev.sentinel.devprofile\state",
        );
        assert!(matches!(
            locate(path, &fake.real),
            Location::Unresolvable(_)
        ));
    }

    #[test]
    fn windows_trailing_dots_spaces_and_streams() {
        let fake = Fake::new();
        let r = text(&fake.real);
        assert_eq!(
            locate(Path::new(&format!("{r}.")), &fake.real),
            Location::Inside
        );
        assert_eq!(
            locate(Path::new(&format!("{r} ")), &fake.real),
            Location::Inside
        );
        let stream = format!(r"{r}::$INDEX_ALLOCATION\state");
        let location = locate(Path::new(&stream), &fake.real);
        assert!(refused(&location), "{stream} -> {location:?}");
    }

    #[test]
    fn windows_network_path_is_unresolvable() {
        let fake = Fake::new();
        assert_eq!(
            locate(Path::new(r"\\SOMEHOST\share\x"), &fake.real),
            Location::Unresolvable("network path")
        );
    }

    #[test]
    fn windows_junction_into_the_real_root_is_inside() {
        let fake = Fake::new();
        let junction = fake.tmp.path().join("J");
        let status = Command::new("cmd")
            .raw_arg(format!(
                "/C mklink /J \"{}\" \"{}\"",
                text(&junction),
                text(&fake.real)
            ))
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
        assert_eq!(
            locate(&junction.join("state"), &fake.real),
            Location::Inside
        );
        fs::remove_dir(&junction).unwrap();
    }

    #[test]
    fn windows_short_name_of_the_real_root_is_inside() {
        let fake = Fake::new();
        let long = text(&fake.real);
        let output = Command::new("cmd")
            .raw_arg(format!("/C for %I in (\"{long}\") do @echo %~sI"))
            .output()
            .unwrap();
        let short = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        assert!(!short.is_empty(), "{output:?}");
        assert_ne!(
            short.to_lowercase(),
            long.to_lowercase(),
            "8.3 name generation is disabled on this volume: the test cannot prove anything"
        );
        assert_eq!(
            locate(&Path::new(&short).join("state"), &fake.real),
            Location::Inside
        );
    }
}
