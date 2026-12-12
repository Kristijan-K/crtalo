use super::*;

fn exts(value: Option<&str>) -> Vec<String> {
    parse_pathext(value.map(OsStr::new))
}

#[test]
fn pathext_defaults_to_the_windows_list_when_unset_or_blank() {
    let defaults = vec![".com", ".exe", ".bat", ".cmd"];
    assert_eq!(exts(None), defaults);
    assert_eq!(exts(Some("  ")), defaults);
}

#[test]
fn pathext_is_lower_cased_and_ignores_junk_entries() {
    assert_eq!(
        exts(Some(".EXE; .CMD ;;PS1;.Bat")),
        vec![".exe", ".cmd", ".bat"]
    );
}

#[test]
fn windows_programs_are_files_with_a_pathext_extension_whatever_their_mode() {
    let pathext = exts(None);
    let file = FileFacts {
        is_file: true,
        unix_mode: None,
    };
    assert!(is_program_file(
        file,
        OsStr::new("opencode.cmd"),
        &pathext,
        true
    ));
    assert!(is_program_file(
        file,
        OsStr::new("ffmpeg.EXE"),
        &pathext,
        true
    ));
    assert!(is_program_file(file, OsStr::new("run.bat"), &pathext, true));
    assert!(!is_program_file(
        file,
        OsStr::new("notes.txt"),
        &pathext,
        true
    ));
    assert!(!is_program_file(
        file,
        OsStr::new("opencode"),
        &pathext,
        true
    ));
    // A mode without execute bits does not stop a Windows program.
    let plain = FileFacts {
        is_file: true,
        unix_mode: Some(0o644),
    };
    assert!(is_program_file(
        plain,
        OsStr::new("opencode.exe"),
        &pathext,
        true
    ));
}

#[test]
fn directories_are_never_programs() {
    let pathext = exts(None);
    let dir = FileFacts {
        is_file: false,
        unix_mode: Some(0o755),
    };
    assert!(!is_program_file(
        dir,
        OsStr::new("opencode.cmd"),
        &pathext,
        true
    ));
    assert!(!is_program_file(
        dir,
        OsStr::new("opencode"),
        &pathext,
        false
    ));
}

#[test]
fn unix_programs_need_an_execute_bit() {
    let pathext = exts(None);
    let runnable = FileFacts {
        is_file: true,
        unix_mode: Some(0o755),
    };
    let readable = FileFacts {
        is_file: true,
        unix_mode: Some(0o644),
    };
    let unknown = FileFacts {
        is_file: true,
        unix_mode: None,
    };
    assert!(is_program_file(
        runnable,
        OsStr::new("opencode"),
        &pathext,
        false
    ));
    assert!(!is_program_file(
        readable,
        OsStr::new("opencode"),
        &pathext,
        false
    ));
    assert!(!is_program_file(
        unknown,
        OsStr::new("opencode"),
        &pathext,
        false
    ));
}

#[test]
fn windows_candidates_try_the_name_as_typed_then_each_extension() {
    let pathext = exts(Some(".EXE;.CMD"));
    assert_eq!(
        candidate_names("opencode", &pathext, true),
        vec!["opencode", "opencode.exe", "opencode.cmd"]
    );
    assert_eq!(
        candidate_names("opencode", &pathext, false),
        vec!["opencode"]
    );
}

fn fake_files(files: &[(PathBuf, FileFacts)]) -> impl Fn(&Path) -> Option<FileFacts> + use<> {
    let table: Vec<(PathBuf, FileFacts)> = files.to_vec();
    move |path: &Path| {
        table
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, facts)| *facts)
    }
}

#[test]
fn find_program_with_finds_a_cmd_shim_on_windows_and_skips_other_directories() {
    // Relative folders keep the list valid on every platform: a colon in a drive letter would
    // split on Unix.
    let dirs = ["tools", "npm", "bin"];
    let joined = std::env::join_paths(dirs.map(PathBuf::from)).unwrap();
    let file = FileFacts {
        is_file: true,
        unix_mode: None,
    };
    let dir = FileFacts {
        is_file: false,
        unix_mode: None,
    };
    let facts = fake_files(&[
        (Path::new("tools").join("opencode"), file),
        (Path::new("npm").join("opencode.cmd"), file),
        (Path::new("npm").join("notes"), file),
        (Path::new("bin").join("opencode.exe"), dir),
    ]);
    let found = find_program_with(Some(&joined), "opencode", None, true, &facts);
    assert_eq!(found, Some(Path::new("npm").join("opencode.cmd")));
    assert_eq!(
        find_program_with(Some(&joined), "missing", None, true, &facts),
        None
    );
    assert_eq!(
        find_program_with(None, "opencode", None, true, &facts),
        None
    );
}

#[test]
fn find_program_with_uses_the_unix_execute_bit_off_windows() {
    let dirs = ["/a", "/b"];
    let joined = std::env::join_paths(dirs.map(PathBuf::from)).unwrap();
    let facts = fake_files(&[
        (
            Path::new("/a").join("opencode"),
            FileFacts {
                is_file: true,
                unix_mode: Some(0o644),
            },
        ),
        (
            Path::new("/b").join("opencode"),
            FileFacts {
                is_file: true,
                unix_mode: Some(0o755),
            },
        ),
    ]);
    assert_eq!(
        find_program_with(Some(&joined), "opencode", None, false, &facts),
        Some(Path::new("/b").join("opencode"))
    );
}

#[test]
fn a_private_mode_check_passes_without_a_mode_and_fails_on_shared_bits() {
    assert!(mode_is_private(None, 0o077));
    assert!(mode_is_private(Some(0o600), 0o077));
    assert!(mode_is_private(Some(0o700), 0o077));
    assert!(!mode_is_private(Some(0o640), 0o077));
    assert!(!mode_is_private(Some(0o775), 0o077));
    // The token folder may be read by its group, but not written by others.
    assert!(mode_is_private(Some(0o750), 0o022));
    assert!(!mode_is_private(Some(0o757), 0o022));
}

#[test]
fn privacy_is_described_by_the_mode_or_by_the_windows_profile() {
    assert_eq!(privacy_label(Some(0o600)), "owner-only");
    assert_eq!(privacy_label(None), WINDOWS_PROFILE_NOTE);
    assert!(WINDOWS_PROFILE_NOTE.starts_with("Windows:"));
}
