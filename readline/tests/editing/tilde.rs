use super::*;

#[cfg(unix)]
fn current_account_name_and_home() -> Option<(String, Vec<u8>)> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let uid = unsafe { libc::geteuid() };
    let passwd = std::fs::read("/etc/passwd").ok()?;
    passwd.split(|byte| *byte == b'\n').find_map(|line| {
        let fields = line.split(|byte| *byte == b':').collect::<Vec<_>>();
        if fields.len() < 6
            || std::str::from_utf8(fields[2])
                .ok()?
                .parse::<libc::uid_t>()
                .ok()?
                != uid
        {
            return None;
        }
        let name = std::str::from_utf8(fields[0]).ok()?.to_string();
        let home = std::path::PathBuf::from(std::ffi::OsString::from_vec(fields[5].to_vec()));
        home.is_dir()
            .then(|| (name, home.as_os_str().as_bytes().to_vec()))
    })
}

// Measurement-only fixtures: their driver supplies a child-only interposer,
// fresh test-owned homes and sanitized comparison with pinned GNU output.

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum ControlledTildeHome {
    Unset,
    Empty,
    Nonempty,
    NamedUser,
    NamedUserVi,
    UnsetVi,
    EmptyVi,
    NonemptyVi,
    NamedFilename,
    NamedOffFilename,
    UnsetFilename,
    NonemptyFilename,
    NonemptyBareFilename,
    EmptyBareFilename,
    NonemptyOffFilename,
    NonemptyBareOffFilename,
    UnsetBareOffFilename,
    EmptyBareOffFilename,
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-unset measurement driver"]
fn tilde_expand_home_unset_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::Unset);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-empty measurement driver"]
fn tilde_expand_home_empty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::Empty);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty measurement driver"]
fn tilde_expand_home_nonempty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::Nonempty);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled named-user measurement driver"]
fn tilde_expand_named_user_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NamedUser);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled named-user vi measurement driver"]
fn vi_tilde_expand_named_user_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NamedUserVi);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-unset current-user vi measurement driver"]
fn vi_tilde_expand_home_unset_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::UnsetVi);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-empty current-user vi measurement driver"]
fn vi_tilde_expand_home_empty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::EmptyVi);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty current-user vi measurement driver"]
fn vi_tilde_expand_home_nonempty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NonemptyVi);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled named-user filename measurement driver"]
fn complete_filename_named_user_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NamedFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled named-user expand-tilde off filename measurement driver"]
fn complete_filename_named_user_tilde_off_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NamedOffFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-unset filename measurement driver"]
fn complete_filename_home_unset_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::UnsetFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty filename measurement driver"]
fn complete_filename_home_nonempty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NonemptyFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty bare-tilde filename measurement driver"]
fn complete_filename_bare_tilde_home_nonempty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NonemptyBareFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-empty bare-tilde filename measurement driver"]
fn complete_filename_bare_tilde_home_empty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::EmptyBareFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty expand-tilde off filename measurement driver"]
fn complete_filename_home_nonempty_tilde_off_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NonemptyOffFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty bare-tilde expand-tilde off filename driver"]
fn complete_filename_bare_tilde_home_nonempty_tilde_off_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NonemptyBareOffFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-unset bare-tilde expand-tilde off filename driver"]
fn complete_filename_bare_tilde_home_unset_tilde_off_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::UnsetBareOffFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-empty bare-tilde expand-tilde off filename driver"]
fn complete_filename_bare_tilde_home_empty_tilde_off_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::EmptyBareOffFilename);
}

#[cfg(target_os = "linux")]
fn tilde_expand_controlled_home_fixture(home_mode: ControlledTildeHome) {
    use std::os::unix::ffi::OsStrExt;

    // SAFETY: the driver loads these no-argument C functions from its own
    // interposer. Check every symbol before converting its function pointer.
    unsafe fn probe_function(name: &std::ffi::CStr) -> extern "C" fn() -> u32 {
        let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        assert!(!symbol.is_null(), "controlled interposer missing");
        unsafe { std::mem::transmute(symbol) }
    }
    let home = std::env::var_os("HOME");
    let expected_home = std::env::var_os("SUSHLINE_TILDE_HOME");
    let home_empty = matches!(
        home_mode,
        ControlledTildeHome::Empty
            | ControlledTildeHome::EmptyVi
            | ControlledTildeHome::EmptyBareFilename
            | ControlledTildeHome::EmptyBareOffFilename
    );
    let home_nonempty = matches!(
        home_mode,
        ControlledTildeHome::Nonempty
            | ControlledTildeHome::NonemptyFilename
            | ControlledTildeHome::NonemptyBareFilename
            | ControlledTildeHome::NonemptyOffFilename
            | ControlledTildeHome::NonemptyBareOffFilename
            | ControlledTildeHome::NamedOffFilename
            | ControlledTildeHome::NonemptyVi
    );
    let named = matches!(
        home_mode,
        ControlledTildeHome::NamedUser
            | ControlledTildeHome::NamedUserVi
            | ControlledTildeHome::NamedFilename
            | ControlledTildeHome::NamedOffFilename
    );
    let filename = matches!(
        home_mode,
        ControlledTildeHome::NamedFilename
            | ControlledTildeHome::NamedOffFilename
            | ControlledTildeHome::UnsetFilename
            | ControlledTildeHome::EmptyBareFilename
            | ControlledTildeHome::EmptyBareOffFilename
            | ControlledTildeHome::NonemptyFilename
            | ControlledTildeHome::NonemptyBareFilename
            | ControlledTildeHome::NonemptyOffFilename
            | ControlledTildeHome::NonemptyBareOffFilename
            | ControlledTildeHome::UnsetBareOffFilename
    );
    assert_eq!(
        std::env::var_os("SUSHLINE_FILENAME_PROBE").is_some(),
        filename
    );
    let off = matches!(
        home_mode,
        ControlledTildeHome::NonemptyOffFilename
            | ControlledTildeHome::NonemptyBareOffFilename
            | ControlledTildeHome::UnsetBareOffFilename
            | ControlledTildeHome::EmptyBareOffFilename
            | ControlledTildeHome::NamedOffFilename
    );
    assert_eq!(
        std::env::var_os("SUSHLINE_FILENAME_TILDE_OFF").is_some(),
        off
    );
    let bare = matches!(
        home_mode,
        ControlledTildeHome::NonemptyBareFilename
            | ControlledTildeHome::NonemptyBareOffFilename
            | ControlledTildeHome::UnsetBareOffFilename
            | ControlledTildeHome::EmptyBareFilename
            | ControlledTildeHome::EmptyBareOffFilename
    );
    assert_eq!(
        std::env::var_os("SUSHLINE_FILENAME_BARE_TILDE").is_some(),
        bare
    );
    let vi = matches!(
        home_mode,
        ControlledTildeHome::NamedUserVi
            | ControlledTildeHome::UnsetVi
            | ControlledTildeHome::EmptyVi
            | ControlledTildeHome::NonemptyVi
    );
    assert_eq!(std::env::var_os("SUSHLINE_TILDE_VI").is_some(), vi);
    assert_eq!(
        std::env::var_os("SUSHLINE_TILDE_NAMED_USER").is_some(),
        named
    );
    match home_mode {
        ControlledTildeHome::Unset
        | ControlledTildeHome::UnsetFilename
        | ControlledTildeHome::UnsetBareOffFilename
        | ControlledTildeHome::UnsetVi => {
            assert!(home.is_none(), "HOME must be absent");
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_EMPTY").is_none());
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_NONEMPTY").is_none());
            assert!(expected_home.is_none());
        }
        ControlledTildeHome::Empty
        | ControlledTildeHome::EmptyVi
        | ControlledTildeHome::EmptyBareFilename
        | ControlledTildeHome::EmptyBareOffFilename => {
            assert!(
                home.as_ref().is_some_and(|home| home.is_empty()),
                "HOME must be present and empty"
            );
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_EMPTY").is_some());
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_NONEMPTY").is_none());
            assert!(expected_home.is_none());
        }
        ControlledTildeHome::Nonempty
        | ControlledTildeHome::NonemptyVi
        | ControlledTildeHome::NonemptyFilename
        | ControlledTildeHome::NonemptyBareFilename
        | ControlledTildeHome::NonemptyOffFilename
        | ControlledTildeHome::NonemptyBareOffFilename
        | ControlledTildeHome::NamedUser
        | ControlledTildeHome::NamedUserVi
        | ControlledTildeHome::NamedFilename
        | ControlledTildeHome::NamedOffFilename => {
            let expected = expected_home.as_ref().expect("synthetic HOME required");
            assert!(
                home.as_ref()
                    .is_some_and(|home| !home.is_empty() && home == expected),
                "HOME must match the test-owned synthetic value"
            );
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_NONEMPTY").is_some());
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_EMPTY").is_none());
        }
    }
    let target = std::env::var_os("SUSHLINE_PASSWD_HOME").expect("fixture passwd home required");
    let (arm, hits, safe) = unsafe {
        (
            probe_function(c"sushline_tilde_guard"),
            probe_function(if named {
                c"sushline_named_home_hits"
            } else {
                c"sushline_passwd_home_hits"
            }),
            probe_function(c"sushline_tilde_safe"),
        )
    };
    assert!(arm() == 1, "file guard must be armed");
    let keys: &[u8] = if bare {
        b"~\x0f\r"
    } else if filename {
        if named {
            b"~sushline-audit-user/audit-c\x0f\r"
        } else {
            b"~/audit-c\x0f\r"
        }
    } else if named {
        b"~sushline-audit-user/\x0f\r"
    } else {
        b"~\x0f\r"
    };
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str(if off {
        "set expand-tilde off\n\"\\C-o\": complete-filename"
    } else if filename {
        "set expand-tilde on\n\"\\C-o\": complete-filename"
    } else if vi {
        r#""\C-o": vi-tilde-expand"#
    } else {
        r#""\C-o": tilde-expand"#
    })
    .unwrap();
    let result = line.read_line(Prompt::new(""), &mut ()).unwrap();
    let matches_passwd_home = matches!(&result, ReadlineResult::Line(actual)
        if actual == target.as_os_str().as_bytes());
    let matches_home = expected_home.as_ref().is_some_and(|home| {
        matches!(&result, ReadlineResult::Line(actual) if actual == home.as_os_str().as_bytes())
    });
    let empty = matches!(&result, ReadlineResult::Line(actual) if actual.is_empty());
    // Never format either target, line, terminal output, or account data.
    // Leave comparison acceptance to the measurement driver so a mismatch or
    // missing lookup remains available as sanitized evidence in the artifact.
    if filename {
        let ReadlineResult::Line(mut actual) = result else {
            panic!("line required");
        };
        if actual.last() == Some(&b' ') {
            actual.pop();
        }
        if home_nonempty || (home_empty && bare) || (off && bare) {
            let trailing_slash = bare && actual.ends_with(b"/");
            if trailing_slash {
                actual.pop();
            }
            let mut classifications = [false; 2];
            let mut candidate = false;
            for (index, home) in [home.as_ref(), Some(&target)].iter().enumerate() {
                let Some(home) = home else { continue };
                let bytes = home.as_os_str().as_bytes();
                if let Some(suffix) = actual.strip_prefix(bytes).filter(|_| !bytes.is_empty()) {
                    let completed = suffix
                        == if off && bare && index == 1 {
                            b"/audit-passwd-candidate".as_slice()
                        } else {
                            b"/audit-candidate".as_slice()
                        };
                    classifications[index] = completed
                        || if bare {
                            suffix.is_empty()
                        } else {
                            suffix == b"/audit-c"
                        };
                    candidate |= completed;
                }
            }
            let tilde_relative = if named {
                b"~sushline-audit-user/audit-cwd-candidate".as_slice()
            } else {
                b"~/audit-cwd-candidate".as_slice()
            };
            if off && home_nonempty && !named && actual == b"~/audit-candidate" {
                classifications[0] = true;
                candidate = true;
            }
            if off && named && actual == b"~sushline-audit-user/audit-candidate" {
                classifications[1] = true;
                candidate = true;
            }
            if off
                && bare
                && (home.is_none() || home_empty)
                && actual == b"~/audit-passwd-candidate"
            {
                classifications[1] = true;
                candidate = true;
            }
            let mut relative = off
                && (actual == tilde_relative
                    || std::env::var_os("SUSHLINE_FILENAME_LITERAL_HOME").is_some_and(|home| {
                        actual.strip_prefix(home.as_os_str().as_bytes())
                            == Some(b"/audit-cwd-candidate".as_slice())
                    }));
            candidate |= relative;
            if off && bare {
                relative |= std::env::var_os("SUSHLINE_FILENAME_LITERAL_HOME")
                    .is_some_and(|home| actual == home.as_os_str().as_bytes());
            }
            if home.is_none() {
                println!("home_absent=1");
            } else {
                println!("home_present=1");
                println!(
                    "{}=1",
                    if home_empty {
                        "home_empty"
                    } else {
                        "home_nonempty"
                    }
                );
            }
            let lookup = if named { "named" } else { "passwd" };
            println!("{lookup}_home_lookup_hits={}", hits());
            println!("result_home={}", u8::from(classifications[0]));
            println!("result_passwd_home={}", u8::from(classifications[1]));
            let escaped_prefix = off && bare && actual == b"\\~";
            let literal_prefix = escaped_prefix
                || actual
                    == if named {
                        b"~sushline-audit-user/audit-c".as_slice()
                    } else if bare {
                        b"~".as_slice()
                    } else {
                        b"~/audit-c".as_slice()
                    };
            let empty = actual.is_empty();
            let other =
                !(classifications[0] || classifications[1] || relative || literal_prefix || empty);
            println!("result_candidate={}", u8::from(candidate));
            println!("result_literal_prefix={}", u8::from(literal_prefix));
            println!("result_empty={}", u8::from(empty));
            println!("result_other={}", u8::from(other));
            if off {
                println!("result_relative={}", u8::from(relative));
            }
            if bare {
                println!("result_trailing_slash={}", u8::from(trailing_slash));
            }
            if off && bare {
                println!("result_escaped_literal_prefix={}", u8::from(escaped_prefix));
            }
            println!("guards_ok={}", safe());
            return;
        }
        let mut prefix = target.as_os_str().as_bytes().to_vec();
        prefix.push(b'/');
        println!(
            "{}_home_lookup_hits={}",
            if named { "named" } else { "passwd" },
            hits()
        );
        println!(
            "result_synthetic_home={}",
            u8::from(actual.starts_with(&prefix))
        );
        println!(
            "result_synthetic_candidate={}",
            u8::from(actual.ends_with(b"/audit-candidate"))
        );
        println!("guards_ok={}", safe());
        return;
    }
    if named {
        assert!(matches!(&result, ReadlineResult::Line(_)), "line required");
        let mut expected = target.as_os_str().as_bytes().to_vec();
        expected.push(b'/');
        let synthetic_home = matches!(&result, ReadlineResult::Line(actual) if actual == target.as_os_str().as_bytes() || *actual == expected);
        let trailing_slash =
            matches!(&result, ReadlineResult::Line(actual) if actual.ends_with(b"/"));
        println!("named_home_lookup_hits={}", hits());
        println!("result_synthetic_home={}", u8::from(synthetic_home));
        println!("result_trailing_slash={}", u8::from(trailing_slash));
        println!("guards_ok={}", safe());
        return;
    }
    if vi && home_nonempty {
        let ReadlineResult::Line(actual) = result else {
            panic!("line required");
        };
        let trailing_slash = actual.ends_with(b"/");
        let normalized = actual.strip_suffix(b"/").unwrap_or(&actual);
        let result_home = normalized == expected_home.as_ref().unwrap().as_os_str().as_bytes();
        let result_passwd = normalized == target.as_os_str().as_bytes();
        let empty = actual.is_empty();
        let other = !(result_home || result_passwd || empty);
        println!("home_present=1\nhome_nonempty=1");
        println!("passwd_home_lookup_hits={}", hits());
        println!("result_home={}", u8::from(result_home));
        println!("result_passwd_home={}", u8::from(result_passwd));
        println!("result_empty={}", u8::from(empty));
        println!("result_other={}", u8::from(other));
        println!("result_trailing_slash={}", u8::from(trailing_slash));
        println!("guards_ok={}", safe());
        return;
    }
    if home_empty {
        println!("home_present=1");
        println!("home_empty=1");
    } else if home_nonempty {
        println!("home_present=1");
        println!("home_empty=0");
        println!("home_nonempty=1");
    } else {
        println!("home_absent=1");
    }
    println!("passwd_home_lookup_hits={}", hits());
    if home_empty {
        println!("result_empty={}", u8::from(empty));
        println!("result_passwd_home={}", u8::from(matches_passwd_home));
    } else if home_nonempty {
        println!("result_home={}", u8::from(matches_home));
        println!("result_passwd_home={}", u8::from(matches_passwd_home));
    } else {
        println!("result_match={}", u8::from(matches_passwd_home));
    }
    println!("guards_ok={}", safe());
}

#[cfg(unix)]
#[test]
fn tilde_expand_preserves_named_user_trailing_slash() {
    let Some((username, home)) = current_account_name_and_home() else {
        return;
    };
    let mut expected = home;
    expected.extend_from_slice(b"/X");
    let mut keys = format!("~{username}/").into_bytes();
    keys.extend_from_slice(b"\x0fX\r");

    for command in ["tilde-expand", "vi-tilde-expand"] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.clone())]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(&format!("\"\\C-o\": {command}"))
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert!(
            matches!(result, ReadlineResult::Line(actual) if actual == expected),
            "{command} must preserve the explicitly typed slash"
        );
    }
}
