use super::*;

#[cfg(unix)]
fn dir_with_mode(parent: &Path, name: &str, mode: u32) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = parent.join(name);
    fs::create_dir(&path).expect("mkdir fixture");
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod fixture");
    assert_eq!(
        fs::metadata(&path)
            .expect("stat fixture")
            .permissions()
            .mode()
            & 0o7777,
        mode,
        "{} lost its mode",
        path.display()
    );
    path
}

#[cfg(unix)]
fn file_with_mode(parent: &Path, name: &str, mode: u32) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = parent.join(name);
    fs::write(&path, b"").expect("write fixture");
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod fixture");
    assert_eq!(
        fs::metadata(&path)
            .expect("stat fixture")
            .permissions()
            .mode()
            & 0o7777,
        mode,
        "{name} lost its mode"
    );
    path
}

#[cfg(unix)]
fn assert_ls(
    path: impl AsRef<Path>,
    kind: CompletionFileKind,
    prefix: &[u8],
    spec: &str,
    want: Option<&str>,
) {
    let path = path.as_ref();
    let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
    assert_eq!(
        filename_ls_color_code(prefix, &replacement, None, spec).as_deref(),
        want,
        "{} with LS_COLORS={spec:?}",
        path.display()
    );
    let metadata = FilenameMetadata::Filesystem {
        path: path.to_path_buf(),
        kind,
        alias: false,
    };
    assert_eq!(
        filename_ls_color_code(prefix, &replacement, Some(&metadata), spec).as_deref(),
        want,
        "cached {} with LS_COLORS={spec:?}",
        path.display()
    );
}

#[test]
fn regular_file_colors_use_the_last_literal_suffix_before_fi() {
    let dir = tempfile::tempdir().expect("temp dir");
    let spec = "*.tar.gz=33:*.gz=32:*alpha.tx?=34:fi=31";
    for (name, expected) in [
        ("alpha.tar.gz", "32"),
        ("alpha.txt", "31"),
        ("alpha.GZ", "31"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, b"").expect("write regular-file fixture");
        let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
        assert_eq!(
            filename_ls_color_code(b"al", &replacement, None, spec).as_deref(),
            Some(expected),
            "{name}"
        );
    }
}

#[cfg(unix)]
#[test]
fn filesystem_directory_classes_precede_measured_suffix_colors() {
    let dir = tempfile::tempdir().expect("temp dir");
    let plain = dir_with_mode(dir.path(), "match-dir.txt", 0o755);
    let sticky = dir_with_mode(dir.path(), "match-sticky.txt", 0o1777);
    let other_writable = dir_with_mode(dir.path(), "match-ow.txt", 0o777);
    let sticky_only = dir_with_mode(dir.path(), "match-st.txt", 0o1700);
    let file = file_with_mode(dir.path(), "match-file.txt", 0o644);

    let fixtures = [
        ("match-dir.txt", &plain, CompletionFileKind::Directory),
        ("match-sticky.txt", &sticky, CompletionFileKind::Directory),
        (
            "match-ow.txt",
            &other_writable,
            CompletionFileKind::Directory,
        ),
        ("match-st.txt", &sticky_only, CompletionFileKind::Directory),
        ("match-file.txt", &file, CompletionFileKind::RegularFile),
    ];
    let cases: [(&str, [&str; 5]); 4] = [
        (
            "di=36:ow=33:st=35:*.txt=32",
            ["36", "30;42", "33", "35", "32"],
        ),
        ("*.txt=32", ["01;34", "30;42", "34;42", "37;44", "32"]),
        ("di=36:ow=:st=:*.txt=32", ["36", "30;42", "36", "36", "32"]),
        ("di=36:tw=:ow=:st=:*.txt=32", ["36", "36", "36", "36", "32"]),
    ];
    for (spec, expected) in cases {
        for ((_, path, kind), want) in fixtures.iter().zip(expected) {
            assert_ls(path, *kind, b"mat", spec, Some(want));
        }
    }
}

#[cfg(unix)]
#[test]
fn regular_file_color_suffix_uses_path_bytes_not_display_escapes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("alpha\x07");
    fs::write(&path, b"").expect("write regular-file fixture");
    let metadata = FilenameMetadata::Filesystem {
        path,
        kind: CompletionFileKind::RegularFile,
        alias: false,
    };
    for (spec, expected) in [
        ("*\x07=32:fi=31", "32"),
        ("*^G=33:fi=31", "33"),
        (r"*\a=33:fi=31", "33"),
        (r"*\007=33:fi=31", "33"),
        (r"*^G=33:*\x07=32:fi=31", "32"),
        (r"*\^G=33:fi=31", "31"),
    ] {
        assert_eq!(
            filename_ls_color_code(b"al", b"alpha\x07", Some(&metadata), spec).as_deref(),
            Some(expected),
            "{spec:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn regular_file_color_suffix_keys_accept_escaped_delimiters_and_non_utf8_bytes() {
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let spec = r"fi=31:*\:fi=33:*tag\=end=34:*\xFF=35";
    for (name, expected) in [
        (&b"alpha:fi"[..], "33"),
        (&b"alpha-tag=end"[..], "34"),
        (&b"alpha\xff"[..], "35"),
        (&b"alpha.txt"[..], "31"),
    ] {
        let path = dir.path().join(std::ffi::OsStr::from_bytes(name));
        fs::write(&path, b"").expect("write regular-file fixture");
        let metadata = FilenameMetadata::Filesystem {
            path,
            kind: CompletionFileKind::RegularFile,
            alias: false,
        };
        assert_eq!(
            filename_ls_color_code(b"al", name, Some(&metadata), spec).as_deref(),
            Some(expected),
            "{name:?}"
        );
    }
}

#[test]
fn escaped_suffix_key_colons_do_not_create_class_entries() {
    assert_eq!(
        ls_color_type_code(r"cd=36:*foo\:cd=35", "cd").as_deref(),
        Some("36")
    );
}

#[test]
fn non_suffix_class_values_decode_escaped_colons() {
    assert_eq!(
        ls_color_type_code(r"di=31\:1", "di").as_deref(),
        Some("31:1")
    );
    assert_eq!(
        ls_color_type_code(r"di=31\:1:di=", "di").as_deref(),
        Some("")
    );
    assert_eq!(
        ls_color_code_from_spec("directory", None, "di", r"di=31\:1"),
        Some("31:1".to_string())
    );
    assert_eq!(
        ls_color_regular_file_code(r"fi=31\:1", b"file", None).as_deref(),
        Some("31:1")
    );
    assert_eq!(
        ls_color_regular_file_code(r"fi=31\:1:*.txt=32", b"file.txt", None).as_deref(),
        Some("32")
    );
}

#[test]
fn ls_color_values_decode_gnu_backslash_escapes() {
    // Single-letter escapes measured on the host PTY.
    for (spec, expected) in [
        (r"di=3\a1", "3\x071"),
        (r"di=3\e1", "3\x1b1"),
        (r"di=\?", "\x7f"),
        (r"di=\q", "q"),
        (r"di=31\\:fi=34", "31\\"),
        (r"di=3\x411", "3\u{11}"),
        (r"di=\1011", "\t"),
        (r"di=\00001", "\x01"),
        (r"di=\xZ1", "\0Z1"),
        (r"di=\cA", "cA"),
        ("di=31\\", "31"),
    ] {
        assert_eq!(
            ls_color_type_code(spec, "di").as_deref(),
            Some(expected),
            "{spec:?}"
        );
    }
    for (spec, expected) in [(r"di=\xC3\xA9", vec![0xc3, 0xa9]), (r"di=\xE9", vec![0xe9])] {
        assert_eq!(
            ls_color_type_code(spec, "di")
                .as_deref()
                .map(|text| crate::buffer::rendered_string_to_bytes(text).into_owned()),
            Some(expected),
            "{spec:?}"
        );
    }
    for (spec, expected) in [(r"*file=\x33\x31", "31"), (r"*file=3\a1", "3\x071")] {
        assert_eq!(
            ls_color_suffix_code(spec, b"match-file").as_deref(),
            Some(expected),
            "{spec:?}"
        );
    }
    // GNU caret notation measured on the host PTY: `^X` emits
    // `toupper(X) & 0x1f` (lowercase included), `^?` emits DEL while the
    // `?` stays literal, and `^` before anything else — or at the end of
    // the value — truncates the decoded value there. Byte-exact checks go
    // through `rendered_string_to_bytes` since NUL and DEL travel inside
    // the lossless encoding.
    for (spec, expected) in [
        (r"di=3^A1", b"3\x011".as_slice()),
        (r"di=3^G1", b"3\x071".as_slice()),
        (r"di=3^@1", b"3\x001".as_slice()),
        (r"di=3^[1", b"3\x1b1".as_slice()),
        (r"di=3^\1", b"3\x1c1".as_slice()),
        (r"di=3^]1", b"3\x1d1".as_slice()),
        (r"di=3^^1", b"3\x1e1".as_slice()),
        (r"di=3^_1", b"3\x1f1".as_slice()),
        (r"di=3^a1", b"3\x011".as_slice()),
        (r"di=3^z1", b"3\x1a1".as_slice()),
        (r"di=3^?1", b"3\x7f?1".as_slice()),
        (r"di=3^01", b"3".as_slice()),
        (r"di=3^ 1", b"3".as_slice()),
        ("di=3^", b"3".as_slice()),
        // `\_` is a space, overriding the generic `\c` rule.
        (r"di=3\_1", b"3 1".as_slice()),
        (r"di=3a\_b1", b"3a b1".as_slice()),
        // The backslash branch wins at its own position: `\^` stays
        // literal, and sequential `^^A` decodes left to right.
        (r"di=3\^A1", b"3^A1".as_slice()),
        (r"di=3^^^A1", b"3\x1e\x011".as_slice()),
        // An escape that produces `^` is emitted, never rescanned:
        // `\x5e` stops at the caret, then the raw `^A` decodes to 0x01.
        (r"di=\x5e^A", b"^\x01".as_slice()),
        // A caret operand is the next raw byte even when it is `\`.
        (r"di=3^\A1", b"3\x1cA1".as_slice()),
    ] {
        assert_eq!(
            ls_color_type_code(spec, "di")
                .as_deref()
                .map(|text| crate::buffer::rendered_string_to_bytes(text).into_owned()),
            Some(expected.to_vec()),
            "{spec:?}"
        );
    }
    // Suffix values decode caret and `\_` escapes identically.
    assert_eq!(
        ls_color_suffix_code(r"*file=3^G1", b"match-file").as_deref(),
        Some("3\x071")
    );
    assert_eq!(
        ls_color_suffix_code(r"*file=3\_1", b"match-file").as_deref(),
        Some("3 1")
    );
}

#[test]
fn ls_color_literal_markers_encode_like_escaped_bytes() {
    // A literal U+200B pair must emit the same terminal bytes as the
    // escaped spelling of the same raw byte sequence.
    let literal = "3\u{200b}\u{200b}1";
    // Trailing `1` is spelled `\x31`: `\x` consumes all following hex digits.
    let escaped = r"3\xe2\x80\x8b\xe2\x80\x8b\x31";
    // Ordinary values keep the borrowed fast path.
    assert!(matches!(ls_color_value_decode("01;34"), Cow::Borrowed(_)));
    assert_eq!(ls_color_value_decode("01;34").as_ref(), "01;34");
    // Direct decode: both spellings render to the same terminal bytes.
    let literal_decoded = ls_color_value_decode(literal);
    assert!(matches!(literal_decoded, Cow::Owned(_)));
    let escaped_decoded = ls_color_value_decode(escaped);
    assert_eq!(
        crate::buffer::rendered_string_to_bytes(literal_decoded.as_ref()),
        crate::buffer::rendered_string_to_bytes(escaped_decoded.as_ref()),
    );
    assert_eq!(
        crate::buffer::rendered_string_to_bytes(literal_decoded.as_ref()),
        "3\u{200b}\u{200b}1".as_bytes(),
    );
    // Class path (`di=`).
    let literal_spec = format!("di={literal}");
    let escaped_spec = format!("di={escaped}");
    let literal_color = ls_color_type_code(&literal_spec, "di").expect("literal di color");
    let escaped_color = ls_color_type_code(&escaped_spec, "di").expect("escaped di color");
    assert_eq!(
        crate::buffer::rendered_string_to_bytes(&literal_color),
        crate::buffer::rendered_string_to_bytes(&escaped_color),
    );
    // Suffix path (`*.txt=`).
    let literal_suffix = format!("*.txt={literal}");
    let escaped_suffix = format!("*.txt={escaped}");
    let literal_suffix_color =
        ls_color_suffix_code(&literal_suffix, b"file.txt").expect("literal suffix color");
    let escaped_suffix_color =
        ls_color_suffix_code(&escaped_suffix, b"file.txt").expect("escaped suffix color");
    assert_eq!(
        crate::buffer::rendered_string_to_bytes(&literal_suffix_color),
        crate::buffer::rendered_string_to_bytes(&escaped_suffix_color),
    );
    // Ordinary class and suffix values stay verbatim.
    assert_eq!(
        ls_color_type_code("di=01;34", "di").as_deref(),
        Some("01;34")
    );
    assert_eq!(
        ls_color_suffix_code("*.txt=01;34", b"file.txt").as_deref(),
        Some("01;34")
    );
}

#[test]
fn annotated_filename_colors_use_portable_classes() {
    use CompletionFileKind::*;

    let color = |kind, spec| {
        let name = b"virtual-item";
        let candidate = CompletionCandidate::with_file_kind(name.to_vec(), None, kind);
        filename_ls_color_code(b"vi", name, candidate.filename_metadata(), spec)
    };
    let spec = "di=31:ln=32:ex=33:fi=34:pi=35:so=36:cd=37:bd=38;5;42";
    for (kind, expected) in [
        (Directory, Some("31")),
        (Symlink { to_directory: true }, Some("32")),
        (
            Symlink {
                to_directory: false,
            },
            Some("32"),
        ),
        (Executable, Some("33")),
        (RegularFile, Some("34")),
        (Fifo, Some("35")),
        (Socket, Some("36")),
        (CharacterDevice, Some("37")),
        (BlockDevice, Some("38;5;42")),
        (Other, None),
    ] {
        assert_eq!(color(kind, spec).as_deref(), expected, "{kind:?}");
    }
    assert_eq!(color(Directory, "*item=37:di=31").as_deref(), Some("37"));
    assert_eq!(color(RegularFile, "*item=37:fi=34").as_deref(), Some("34"));
    assert_eq!(
        ls_color_code_from_spec("virtual-item^", None, "di", r"*item^=37:di=31").as_deref(),
        Some("37"),
        "annotated suffix matching retains its raw pattern when key decoding rejects it"
    );
}

const LINK_TARGET_COLORS: &str = "ln=target:fi=31:ex=32:di=34:or=35:mi=36:pi=37:so=38:cd=39:bd=40";

#[test]
fn annotated_symlink_target_colors_keep_link_markers() {
    use CompletionFileKind::{Symlink, SymlinkWithTarget};
    use SymlinkTargetKind::*;

    let name = b"virtual-link";
    for (kind, expected) in [
        (SymlinkWithTarget { target: Directory }, Some("34")),
        (SymlinkWithTarget { target: Executable }, Some("32")),
        (
            SymlinkWithTarget {
                target: RegularFile,
            },
            Some("31"),
        ),
        (SymlinkWithTarget { target: Missing }, Some("35")),
        (SymlinkWithTarget { target: Fifo }, Some("37")),
        (SymlinkWithTarget { target: Socket }, Some("38")),
        (
            SymlinkWithTarget {
                target: CharacterDevice,
            },
            Some("39"),
        ),
        (
            SymlinkWithTarget {
                target: BlockDevice,
            },
            Some("40"),
        ),
        (Symlink { to_directory: true }, None),
        (
            Symlink {
                to_directory: false,
            },
            None,
        ),
    ] {
        let candidate = CompletionCandidate::with_file_kind(name.to_vec(), None, kind);
        let metadata = candidate.filename_metadata();
        let color = |spec| filename_ls_color_code(b"vi", name, metadata, spec);
        assert_eq!(color(LINK_TARGET_COLORS).as_deref(), expected, "{kind:?}");
        assert_eq!(color("ln=36").as_deref(), Some("36"), "{kind:?}");
        assert_eq!(
            color(
                "ln=target:di=target:ex=target:fi=target:or=target:pi=target:so=target:cd=target:bd=target"
            ),
            None
        );
        assert_eq!(
            crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
                b"vi",
                name,
                metadata,
                &mut (),
                editor
            )),
            Some('@')
        );
    }
    let executable = CompletionCandidate::with_file_kind(
        name.to_vec(),
        None,
        SymlinkWithTarget { target: Executable },
    );
    assert_eq!(
        filename_ls_color_code(b"vi", name, executable.filename_metadata(), "ln=target:ex=",)
            .as_deref(),
        Some(""),
        "annotated targets retain the Sushline empty-class style"
    );
}

#[test]
fn annotated_symlink_targets_use_measured_default_colors() {
    use CompletionFileKind::SymlinkWithTarget;
    use SymlinkTargetKind::{BlockDevice, Directory, Missing, RegularFile, Socket};

    let name = b"virtual-link";
    let color = |kind, spec| {
        let candidate = CompletionCandidate::with_file_kind(name.to_vec(), None, kind);
        let metadata = candidate.filename_metadata();
        filename_ls_color_code(b"vi", name, metadata, spec)
    };
    for (target, spec, expected) in [
        (Directory, "ln=target", Some("01;34")),
        (Directory, "ln=target:di=", Some("")),
        (Directory, "ln=target:di=34", Some("34")),
        (BlockDevice, "ln=target", Some("01;33")),
        (BlockDevice, "ln=target:bd=", Some("")),
        (BlockDevice, "ln=target:bd=32", Some("32")),
        (Socket, "ln=target", Some("01;35")),
        (Socket, "ln=target:so=", Some("")),
        (Missing, "ln=target", None),
        (RegularFile, "ln=target", None),
    ] {
        assert_eq!(
            color(SymlinkWithTarget { target }, spec).as_deref(),
            expected,
            "{target:?} with {spec:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn filesystem_symlink_target_colors_require_a_measured_target_class() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;
    use std::path::Path;

    let dir = tempfile::tempdir().expect("temp dir");
    fs::create_dir(dir.path().join("dir")).unwrap();
    for (name, mode) in [
        ("file", 0o644),
        ("exec", 0o755),
        ("setuid-exec", 0o4755),
        ("setgid-exec", 0o2755),
        ("both-exec", 0o6755),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, b"").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        let actual = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
        assert_eq!(actual, mode, "{name} lost its mode");
    }
    let fifo = dir.path().join("fifo");
    let fifo_c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: the path is a NUL-terminated temporary fixture path and the
    // mode is a valid permission mask; the FIFO is removed with the tempdir.
    assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
    let _socket = UnixListener::bind(dir.path().join("socket")).unwrap();
    let sticky_dir = dir.path().join("sticky-dir");
    fs::create_dir(&sticky_dir).unwrap();
    fs::set_permissions(&sticky_dir, fs::Permissions::from_mode(0o1777)).unwrap();
    symlink("dir", dir.path().join("match-plain-dir")).unwrap();
    symlink("sticky-dir", dir.path().join("match-sticky-dir")).unwrap();
    symlink("setuid-exec", dir.path().join("match-setuid-exec")).unwrap();
    symlink("setgid-exec", dir.path().join("match-setgid-exec")).unwrap();
    symlink("both-exec", dir.path().join("match-both-exec")).unwrap();
    for (name, expected) in [
        ("match-plain-dir", Some("36")),
        ("match-sticky-dir", Some("32")),
    ] {
        let replacement = os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, "ln=target:di=36:tw=32",).as_deref(),
            expected,
            "{name} with mode-aware target colors"
        );
    }
    let replacement =
        os_str_to_completion_bytes(dir.path().join("match-setuid-exec").as_os_str()).unwrap();
    assert_eq!(
        filename_ls_color_code(b"mat", &replacement, None, "ln=target:ex=35:su=31").as_deref(),
        Some("31"),
        "mode-04755 executable target uses its measured `su` class"
    );
    for (spec, expected) in [
        ("ln=target", Some("37;41")),
        ("ln=target:ex=35", Some("37;41")),
        ("ln=target:ex=35:su=", Some("35")),
        ("ln=target:ex=35:su=0", Some("35")),
        ("ln=target:ex=35:su=00", Some("35")),
    ] {
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
            expected,
            "mode-04755 executable target with LS_COLORS={spec:?}"
        );
    }
    for (target, name, expected) in [
        (Some("dir"), "match-dir", Some("34")),
        (Some("exec"), "match-exec", Some("32")),
        (Some("file"), "match-file", Some("31")),
        (Some("missing"), "match-missing", Some("35")),
        (Some("fifo"), "match-fifo", Some("37")),
        (Some("socket"), "match-socket", Some("38")),
        // A self-loop fails `stat` with ELOOP, so GNU styles it as an
        // orphan like the dangling link above.
        (Some("match-loop"), "match-loop", Some("35")),
        (None, "match-absent", None),
    ] {
        let path = dir.path().join(name);
        if let Some(target) = target {
            symlink(target, &path).unwrap();
        }
        let replacement = os_str_to_completion_bytes(path.as_os_str()).unwrap();
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, LINK_TARGET_COLORS).as_deref(),
            expected,
            "{name}"
        );
    }
    let target_names = ["match-exec", "match-setgid-exec", "match-both-exec"];
    for (name, expected) in target_names.iter().zip(["35", "31", "33"]) {
        let replacement = os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, "ln=target:ex=35:sg=31:su=33",)
                .as_deref(),
            Some(expected),
            "{name} with measured executable-target classes"
        );
        assert_eq!(
            crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
                b"mat",
                &replacement,
                None,
                &mut (),
                editor
            )),
            Some('@'),
            "{name} keeps the symlink marker"
        );
    }
    let target_fallback_cases: [(&str, [&str; 3]); 9] = [
        ("ln=target:ex=35", ["35", "30;43", "37;41"]),
        ("ln=target:ex=35:sg=:su=", ["35", "35", "35"]),
        ("ln=target:ex=35:sg=0:su=00", ["35", "35", "35"]),
        ("ln=target:ex=35:su=", ["35", "30;43", "30;43"]),
        ("ln=target:ex=35:su=00", ["35", "30;43", "30;43"]),
        ("ln=target:ex=35:sg=31", ["35", "31", "37;41"]),
        ("ln=target:ex=35:sg=31:su=", ["35", "31", "31"]),
        ("ln=target:ex=35:sg=31:su=0", ["35", "31", "31"]),
        ("ln=target:ex=35:sg=0:su=33", ["35", "35", "33"]),
    ];
    for (spec, expected) in target_fallback_cases {
        for (name, want) in target_names.iter().zip(expected) {
            let replacement =
                os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                Some(want),
                "{name} with target fallback map {spec:?}"
            );
            assert_eq!(
                crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
                    b"mat",
                    &replacement,
                    None,
                    &mut (),
                    editor
                )),
                Some('@'),
                "{name} keeps the symlink marker with {spec:?}"
            );
        }
    }
    for (spec, expected) in [
        ("ln=target:ex=:sg=:su=", None),
        ("ln=target:ex=target:sg=:su=", Some("target")),
    ] {
        for name in target_names {
            let replacement =
                os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                expected,
                "{name} with filesystem executable-target fallback {spec:?}"
            );
        }
    }
    let annotated = FilenameMetadata::Annotated(CompletionFileKind::SymlinkWithTarget {
        target: SymlinkTargetKind::Executable,
    });
    assert_eq!(
        filename_ls_color_code(
            b"mat",
            b"match-annotated-exec",
            Some(&annotated),
            "ln=target:ex=target",
        )
        .as_deref(),
        None,
        "portable annotated target retains the non-filesystem sentinel behavior"
    );
    if Path::new("/dev/null")
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.file_type().is_char_device())
    {
        let path = dir.path().join("match-char");
        symlink("/dev/null", &path).unwrap();
        let replacement = os_str_to_completion_bytes(path.as_os_str()).unwrap();
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, LINK_TARGET_COLORS).as_deref(),
            Some("39"),
            "character-device target"
        );
    }
    for (name, spec, expected) in [
        ("match-dir", "ln=target", Some("01;34")),
        ("match-exec", "ln=target", Some("01;32")),
        ("match-fifo", "ln=target", Some("33")),
        ("match-socket", "ln=target", Some("01;35")),
        ("match-char", "ln=target", Some("01;33")),
        ("match-dir", "ln=target:di=", Some("")),
        ("match-exec", "ln=target:ex=", None),
        ("match-fifo", "ln=target:pi=", Some("")),
        ("match-socket", "ln=target:so=", Some("")),
        ("match-socket", "ln=target:so=0", Some("0")),
        ("match-socket", "ln=target:so=00", Some("00")),
        ("match-char", "ln=target:cd=", Some("")),
        ("match-file", "ln=target", None),
    ] {
        let replacement = os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
            expected,
            "{name} with LS_COLORS={spec:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn ln_target_suffix_precedence_uses_the_visible_link_spelling() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(dir.path().join("target.txt"), b"").expect("write target.txt");
    fs::write(dir.path().join("target.bin"), b"").expect("write target.bin");
    for (name, target) in [
        ("match-target-suffix", "target.txt"),
        ("match-class", "target.bin"),
        ("match-link-suffix.txt", "target.bin"),
        ("match-both-suffixes.txt", "target.txt"),
        ("match-broken.txt", "missing-target"),
    ] {
        symlink(target, dir.path().join(name)).expect("link fixture");
    }
    fs::write(dir.path().join("match-unmarked-control"), b"").expect("write control");
    let spec = "ln=target:*.txt=32:fi=31";
    for (name, expected) in [
        ("match-both-suffixes.txt", Some("32")),
        ("match-link-suffix.txt", Some("32")),
        ("match-target-suffix", Some("31")),
        ("match-class", Some("31")),
        ("match-unmarked-control", Some("31")),
    ] {
        let replacement = os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
            expected,
            "{name} with LS_COLORS={spec:?}"
        );
    }
    // An explicitly empty visible-link suffix stays empty.
    let link =
        os_str_to_completion_bytes(dir.path().join("match-link-suffix.txt").as_os_str()).unwrap();
    assert_eq!(
        filename_ls_color_code(b"mat", &link, None, "ln=target:*.txt=:fi=31").as_deref(),
        Some(""),
        "empty visible-link suffix stays empty"
    );
    // Preserve the existing missing-target `or` class outside the
    // measured regular-file suffix case.
    let broken =
        os_str_to_completion_bytes(dir.path().join("match-broken.txt").as_os_str()).unwrap();
    assert_eq!(
        filename_ls_color_code(b"mat", &broken, None, "ln=target:*.txt=32:or=35").as_deref(),
        Some("35"),
        "missing target retains its `or` class"
    );
}

#[cfg(unix)]
#[test]
fn filesystem_orphan_symlink_colors_prefer_or_over_ln() {
    use std::os::unix::fs::symlink;

    // Measured GNU resolves a filesystem symlink with an unresolvable
    // target as an orphan before the `ln=target` target-class path: a
    // present `or` value wins verbatim, else a present `ln` value wins
    // verbatim, else the built-in `01;36` applies. `mi` is ignored.
    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(dir.path().join("match-file"), b"").expect("write target");
    symlink("match-file", dir.path().join("match-link")).expect("link fixture");
    symlink("missing-target", dir.path().join("match-orphan")).expect("orphan fixture");
    let orphan = os_str_to_completion_bytes(dir.path().join("match-orphan").as_os_str()).unwrap();
    let link = os_str_to_completion_bytes(dir.path().join("match-link").as_os_str()).unwrap();
    let orphan_metadata = FilenameMetadata::Filesystem {
        path: dir.path().join("match-orphan"),
        kind: CompletionFileKind::Symlink {
            to_directory: false,
        },
        alias: false,
    };
    for (spec, expected) in [
        ("ln=36:or=31:fi=34", "31"),
        ("ln=36:or=:fi=34", ""),
        ("ln=36:or=0:fi=34", "0"),
        ("ln=36:or=00:fi=34", "00"),
        ("ln=36:or=target:fi=34", "target"),
        ("ln=target:or=31:fi=34", "31"),
        ("ln=target:fi=34", "target"),
        ("ln=36:fi=34", "36"),
        ("ln=:fi=34", ""),
        ("or=31:fi=34", "31"),
        ("ln=36:or=31:mi=33:fi=34", "31"),
        ("ln=36:mi=33:fi=34", "36"),
        ("fi=34", "01;36"),
        ("", "01;36"),
    ] {
        assert_eq!(
            filename_ls_color_code(b"mat", &orphan, None, spec).as_deref(),
            Some(expected),
            "orphan with LS_COLORS={spec:?}"
        );
        assert_eq!(
            filename_ls_color_code(b"mat", &orphan, Some(&orphan_metadata), spec).as_deref(),
            Some(expected),
            "cached orphan with LS_COLORS={spec:?}"
        );
    }
    // A non-orphan symlink keeps the existing `ln`/target behavior.
    for (spec, expected) in [
        ("ln=36:or=31:fi=34", "36"),
        ("ln=target:or=31:fi=34", "34"),
        ("ln=target:fi=34", "34"),
        ("or=31:fi=34", "01;36"),
    ] {
        assert_eq!(
            filename_ls_color_code(b"mat", &link, None, spec).as_deref(),
            Some(expected),
            "link with LS_COLORS={spec:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn filesystem_unresolvable_symlink_targets_share_orphan_style() {
    use std::os::unix::fs::symlink;

    // Measured GNU treats any `stat` failure behind a symlink as an
    // orphan, not just a missing target: a self-loop (ELOOP) and a link
    // through a regular file (ENOTDIR) take the same `or` path as a
    // dangling link.
    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(dir.path().join("match-file"), b"").expect("write target");
    symlink("match-file", dir.path().join("match-valid")).expect("link fixture");
    symlink("missing-target", dir.path().join("match-dangling")).expect("dangling fixture");
    symlink("match-loop", dir.path().join("match-loop")).expect("loop fixture");
    fs::write(dir.path().join("hostfile"), b"").expect("write host file");
    symlink("hostfile/inner", dir.path().join("match-notdir")).expect("notdir fixture");
    assert_eq!(
        fs::metadata(dir.path().join("match-dangling"))
            .expect_err("dangling link must not resolve")
            .kind(),
        ErrorKind::NotFound,
        "dangling link fails with ENOENT"
    );
    let mut orphans = Vec::new();
    for name in ["match-dangling", "match-loop", "match-notdir"] {
        let err = fs::metadata(dir.path().join(name)).expect_err("link must not resolve");
        if name != "match-dangling" {
            assert_ne!(
                err.kind(),
                ErrorKind::NotFound,
                "{name} must fail without ENOENT"
            );
        }
        orphans.push(
            os_str_to_completion_bytes(dir.path().join(name).as_os_str()).expect("path bytes"),
        );
    }
    let valid =
        os_str_to_completion_bytes(dir.path().join("match-valid").as_os_str()).expect("path bytes");
    for orphan in &orphans {
        for (spec, expected) in [
            ("ln=36:or=31", "31"),
            ("or=31", "31"),
            ("ln=target", "target"),
            ("ln=target:or=31", "31"),
        ] {
            assert_eq!(
                filename_ls_color_code(b"mat", orphan, None, spec).as_deref(),
                Some(expected),
                "orphan with LS_COLORS={spec:?}"
            );
        }
    }
    // A resolvable link keeps the existing `ln`/target behavior.
    for (spec, expected) in [
        ("ln=36:or=31:fi=34", "36"),
        ("or=31:fi=34", "01;36"),
        ("ln=target:or=31:fi=34", "34"),
    ] {
        assert_eq!(
            filename_ls_color_code(b"mat", &valid, None, spec).as_deref(),
            Some(expected),
            "valid link with LS_COLORS={spec:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn filesystem_permission_denied_symlink_target_uses_orphan_style() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    // A link whose target `stat` fails with EACCES is an orphan too. The
    // permission gate does not hold for privileged users, so detect that
    // behaviorally and skip instead of asserting on a resolved link.
    let dir = tempfile::tempdir().expect("temp dir");
    let denied = dir.path().join("denied-dir");
    fs::create_dir(&denied).expect("denied dir");
    fs::write(denied.join("target"), b"").expect("write target");
    symlink("denied-dir/target", dir.path().join("match-eacces")).expect("eacces fixture");
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).expect("chmod denied dir");
    let restore = || fs::set_permissions(&denied, fs::Permissions::from_mode(0o700));
    if fs::metadata(denied.join("target")).is_ok() {
        restore().expect("restore denied dir");
        eprintln!(
            "Skipping EACCES orphan fixture: permission gate does not hold (privileged user?)"
        );
        return;
    }
    assert_eq!(
        fs::metadata(dir.path().join("match-eacces"))
            .expect_err("link must not resolve")
            .kind(),
        ErrorKind::PermissionDenied,
        "denied link must fail with EACCES"
    );
    let link = os_str_to_completion_bytes(dir.path().join("match-eacces").as_os_str())
        .expect("path bytes");
    for (spec, expected) in [
        ("ln=36:or=31", "31"),
        ("ln=target", "target"),
        ("ln=target:or=31", "31"),
    ] {
        assert_eq!(
            filename_ls_color_code(b"mat", &link, None, spec).as_deref(),
            Some(expected),
            "EACCES orphan with LS_COLORS={spec:?}"
        );
    }
    restore().expect("restore denied dir");
}

#[test]
fn annotated_devices_use_visible_markers_and_color_fallbacks() {
    use CompletionFileKind::{BlockDevice, CharacterDevice};

    let name = b"virtual-device";
    for (kind, marker) in [(CharacterDevice, '%'), (BlockDevice, '#')] {
        let candidate = CompletionCandidate::with_file_kind(name.to_vec(), None, kind);
        let metadata = candidate.filename_metadata();
        assert_eq!(
            crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
                b"vi",
                name,
                metadata,
                &mut (),
                editor
            )),
            Some(marker)
        );
        for spec in ["", "fi=31"] {
            assert_eq!(
                filename_ls_color_code(b"vi", name, metadata, spec).as_deref(),
                Some("01;33"),
                "{kind:?} with LS_COLORS={spec:?}"
            );
        }
        assert_eq!(
            filename_ls_color_code(b"vi", name, metadata, "cd=:bd=").as_deref(),
            Some(""),
            "an explicitly empty class stays empty for {kind:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn dev_null_is_classified_as_a_character_device() {
    use std::os::unix::fs::FileTypeExt;

    let path = Path::new("/dev/null");
    if !path
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.file_type().is_char_device())
    {
        eprintln!("Skipping character-device fixture: /dev/null is not a character device");
        return;
    }
    assert_eq!(
        CompletionFileKind::read(path),
        CompletionFileKind::CharacterDevice
    );
    assert_eq!(
        filename_ls_color_code(b"/dev/nul", b"/dev/null", None, "bd=35:cd=36").as_deref(),
        Some("36")
    );
}

#[cfg(unix)]
#[test]
fn executable_files_use_measured_setuid_and_setgid_classes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let spec = "fi=34:ex=32:su=33:sg=35";
    for (name, mode, expected) in [
        ("match-plain", 0o755, "32"),
        ("match-setuid", 0o4755, "33"),
        ("match-setgid", 0o2755, "35"),
        ("match-both", 0o6755, "33"),
    ] {
        let path = file_with_mode(dir.path(), name, mode);
        let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
            Some(expected),
            "{name}"
        );
    }
}

#[cfg(unix)]
#[test]
fn executable_files_fall_back_without_setuid_setgid_class() {
    use std::os::unix::fs::PermissionsExt;

    // Measured GNU Readline 8.3 p6 fallbacks for the same four
    // executable modes: absent `su`/`sg` keeps `37;41`/`30;43`,
    // explicit-empty or reset-valued `su`/`sg` falls through to the next
    // measured class, and empty LS_COLORS uses `01;32` for plain files.
    let dir = tempfile::tempdir().expect("temp dir");
    let fixtures = [
        ("match-plain", 0o755),
        ("match-setuid", 0o4755),
        ("match-setgid", 0o2755),
        ("match-both", 0o6755),
    ];
    for (name, mode) in fixtures {
        let path = dir.path().join(name);
        fs::write(&path, b"").expect("write fallback fixture");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))
            .expect("chmod fallback fixture");
        let actual = fs::metadata(&path)
            .expect("stat fallback fixture")
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(actual, mode, "{name} lost its mode");
    }
    let cases: [(&str, [&str; 4]); 5] = [
        ("ex=32", ["32", "37;41", "30;43", "37;41"]),
        ("ex=32:su=:sg=", ["32", "32", "32", "32"]),
        ("ex=35:sg=0:su=00", ["35", "35", "35", "35"]),
        ("ex=35:sg=00:su=00", ["35", "35", "35", "35"]),
        ("", ["01;32", "37;41", "30;43", "37;41"]),
    ];
    for (spec, expected) in cases {
        for ((name, _), want) in fixtures.iter().zip(expected.iter()) {
            let path = dir.path().join(name);
            assert_ls(
                path,
                CompletionFileKind::Executable,
                b"mat",
                spec,
                Some(*want),
            );
        }
    }
}

#[test]
fn ls_color_malformed_spec_disables_all_coloring() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("match.txt");
    fs::write(&path, b"").expect("write regular-file fixture");
    let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
    let color = |spec| filename_ls_color_code(b"mat", &replacement, None, spec);
    for (spec, expected) in [
        ("fi=34", Some("34")),
        ("fi=34:", Some("34")),
        (":fi=34", Some("34")),
        ("fi=34::*.txt=33", Some("33")),
        ("*=31:fi=34", Some("31")),
        ("\u{e9}=32:fi=34", Some("34")),
        (r"f\=i=34:fi=35", Some("35")),
        (r"\*=32:fi=34", Some("34")),
        (r"di=31\\:fi=34", Some("34")),
        ("xx=32:fi=34", Some("34")),
        ("", None),
    ] {
        assert!(
            ls_color_spec_is_valid(spec),
            "valid spec rejected: {spec:?}"
        );
        assert_eq!(color(spec).as_deref(), expected, "valid spec {spec:?}");
        assert_eq!(
            ls_color_code_from_spec("match.txt", None, "fi", spec).as_deref(),
            expected,
            "valid spec via code_from_spec {spec:?}"
        );
    }
    assert!(ls_color_spec_is_valid("**=32:fi=34"));
    assert_eq!(
        color("**=32:fi=34").as_deref(),
        Some("34"),
        "double-star suffix stays literal"
    );
    for spec in [
        ".txt=32:fi=34",
        "fi=34:.txt=32",
        "f=32:fi=34",
        "afi=34:fi=35",
        "fi34:*.txt=32",
        "ab:fi=34",
        "fi=34:*",
        "fi=34:*ab",
        "*.txt=32:badentry",
        r"f\:i=34:fi=35",
        r"ab\=cd=32:fi=34",
        "\u{e9}\u{e9}=32:fi=34",
        "=32:fi=34",
        "a*b=32:fi=34",
        "readline-colored-completion-prefix=35:fi=34",
        ".txt=32",
    ] {
        assert!(
            !ls_color_spec_is_valid(spec),
            "invalid spec accepted: {spec:?}"
        );
        assert_eq!(color(spec), None, "malformed spec {spec:?}");
        assert_eq!(
            ls_color_code_from_spec("match.txt", None, "fi", spec),
            None,
            "malformed spec via code_from_spec {spec:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn executable_su_sg_inactive_colors_fall_through_to_suffix() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempfile::tempdir().expect("temp dir");
    for (name, mode) in [
        ("match-exec.txt", 0o755),
        ("match-su.txt", 0o4755),
        ("match-sg.txt", 0o2755),
        ("match.txt", 0o644),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, b"").expect("write fixture");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod fixture");
        assert_eq!(
            fs::metadata(&path)
                .expect("stat fixture")
                .permissions()
                .mode()
                & 0o7777,
            mode,
            "{name} lost its mode"
        );
    }
    symlink("match-exec.txt", dir.path().join("match-lex.txt")).expect("link fixture");
    let replacement = |name: &str| {
        os_str_to_completion_bytes(dir.path().join(name).as_os_str()).expect("path bytes")
    };
    for (name, spec, expected) in [
        ("match-exec.txt", "ex=:*.txt=32:fi=34", Some("32")),
        ("match-exec.txt", "ex=:fi=34", Some("34")),
        ("match-exec.txt", "ex=", None),
        ("match-exec.txt", "ex=0:*.txt=33:fi=34", Some("33")),
        ("match-exec.txt", "ex=00:*.txt=33:fi=34", Some("33")),
        ("match-exec.txt", "ex=000:*.txt=33:fi=34", Some("000")),
        ("match-su.txt", "su=:ex=:*.txt=32:fi=34", Some("32")),
        ("match-su.txt", "su=:ex=0:*.txt=32:fi=34", Some("32")),
        ("match-sg.txt", "sg=:ex=:*.txt=32:fi=34", Some("32")),
        ("match-sg.txt", "sg=:ex=0:*.txt=32:fi=34", Some("32")),
        ("match-lex.txt", "ln=target:ex=:*.txt=33:fi=34", Some("33")),
        ("match-lex.txt", "ln=target:ex=:fi=34", Some("34")),
        ("match-lex.txt", "ln=target:ex=", None),
        ("match-lex.txt", "ln=target:ex=0", None),
        ("match-lex.txt", "ln=target:ex=0:*.txt=33:fi=34", Some("33")),
    ] {
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement(name), None, spec).as_deref(),
            expected,
            "{name} with LS_COLORS={spec:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn empty_special_mode_colors_fall_through_on_measured_maps() {
    let dir = tempfile::tempdir().expect("temp dir");
    let sticky = dir_with_mode(dir.path(), "match-tw", 0o1777);
    for (spec, expected) in [
        ("di=36:tw=:ow=33:st=35", "33"),
        ("di=36:tw=:ow=:st=35", "35"),
    ] {
        assert_ls(
            &sticky,
            CompletionFileKind::Directory,
            b"mat",
            spec,
            Some(expected),
        );
    }

    let setuid = file_with_mode(dir.path(), "match-setuid", 0o4755);
    let both = file_with_mode(dir.path(), "match-both", 0o6755);
    // Pinned GNU Readline falls from an empty `su` to non-empty `sg`,
    // then to built-in `sg` if absent; an explicitly empty `sg` falls to `ex`.
    for (spec, setuid_expected, both_expected) in [
        ("ex=32:su=:sg=31", "32", "31"),
        ("ex=32:su=", "32", "30;43"),
        ("ex=32:su=:sg=", "32", "32"),
    ] {
        for (path, expected) in [(&setuid, setuid_expected), (&both, both_expected)] {
            assert_ls(
                path,
                CompletionFileKind::Executable,
                b"mat",
                spec,
                Some(expected),
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn reset_special_directory_colors_fall_back_to_di_or_builtin_before_suffix() {
    let dir = tempfile::tempdir().expect("temp dir");
    let ow = dir_with_mode(dir.path(), "match-ow.txt", 0o777);
    let st = dir_with_mode(dir.path(), "match-st.txt", 0o1700);
    let file = file_with_mode(dir.path(), "match-file.txt", 0o644);

    let fixtures = [
        (ow.as_path(), CompletionFileKind::Directory),
        (st.as_path(), CompletionFileKind::Directory),
        (file.as_path(), CompletionFileKind::RegularFile),
    ];
    let cases: [(&str, [&str; 3]); 4] = [
        ("di=36:ow=0:st=35:*.txt=32", ["36", "35", "32"]),
        ("di=36:ow=33:st=00:*.txt=32", ["33", "36", "32"]),
        ("di=36:ow=0:st=00:*.txt=32", ["36", "36", "32"]),
        ("*.txt=32:ow=0:st=00", ["01;34", "01;34", "32"]),
    ];
    for (spec, expected) in cases {
        for ((path, kind), expected) in fixtures.iter().zip(expected.iter()) {
            assert_ls(path, *kind, b"mat", spec, Some(*expected));
        }
    }
}

#[cfg(unix)]
#[test]
fn reset_sticky_directory_colors_follow_measured_fallbacks() {
    let dir = tempfile::tempdir().expect("temp dir");
    let tw = dir_with_mode(dir.path(), "match-tw.txt", 0o1777);
    let ow = dir_with_mode(dir.path(), "match-ow.txt", 0o777);
    let st = dir_with_mode(dir.path(), "match-st.txt", 0o1700);
    let file = file_with_mode(dir.path(), "match-file.txt", 0o644);

    let fixtures = [
        (tw.as_path(), CompletionFileKind::Directory),
        (ow.as_path(), CompletionFileKind::Directory),
        (st.as_path(), CompletionFileKind::Directory),
        (file.as_path(), CompletionFileKind::RegularFile),
    ];
    let cases: [(&str, [&str; 4]); 4] = [
        ("di=36:tw=0:ow=33:st=35:*.txt=32", ["33", "33", "35", "32"]),
        ("di=36:tw=00:ow=:st=35:*.txt=32", ["35", "36", "35", "32"]),
        ("di=36:tw=0:ow=00:st=00:*.txt=32", ["36", "36", "36", "32"]),
        (
            "*.txt=32:tw=0:ow=00:st=00",
            ["01;34", "01;34", "01;34", "32"],
        ),
    ];
    for (spec, expected) in cases {
        for ((path, kind), expected) in fixtures.iter().zip(expected.iter()) {
            assert_ls(path, *kind, b"mat", spec, Some(*expected));
        }
    }
}

#[cfg(unix)]
#[test]
fn ln_target_directory_targets_follow_measured_tw_ow_st_fallbacks() {
    use std::os::unix::fs::symlink;

    // Pinned GNU Readline 8.3 p6 `ln=target` matrix for visible `.txt`
    // links to mode-01777/0777/1700 directories. Target modes reuse the
    // direct directory classification (tw/ow/st); empty and reset
    // entries fall through ow -> st -> di, mirroring direct directories.
    let dir = tempfile::tempdir().expect("temp dir");
    for (name, mode) in [
        ("target-tw", 0o1777),
        ("target-ow", 0o0777),
        ("target-st", 0o1700),
    ] {
        dir_with_mode(dir.path(), name, mode);
    }
    for (link, target) in [
        ("match-tw.txt", "target-tw"),
        ("match-ow.txt", "target-ow"),
        ("match-st.txt", "target-st"),
    ] {
        symlink(target, dir.path().join(link)).expect("link fixture");
    }
    let cases: [(&str, [&str; 3]); 4] = [
        (
            "ln=target:di=36:tw=0:ow=33:st=35:*.txt=32",
            ["33", "33", "35"],
        ),
        (
            "ln=target:di=36:tw=00:ow=:st=35:*.txt=32",
            ["35", "36", "35"],
        ),
        (
            "ln=target:di=36:tw=0:ow=00:st=00:*.txt=32",
            ["36", "36", "36"],
        ),
        (
            "ln=target:*.txt=32:tw=0:ow=00:st=00",
            ["01;34", "01;34", "01;34"],
        ),
    ];
    for (spec, expected) in cases {
        for (link, want) in ["match-tw.txt", "match-ow.txt", "match-st.txt"]
            .iter()
            .zip(expected.iter())
        {
            let replacement =
                os_str_to_completion_bytes(dir.path().join(link).as_os_str()).expect("path bytes");
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                Some(*want),
                "{link} with LS_COLORS={spec:?}",
            );
            assert_eq!(
                crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
                    b"mat",
                    &replacement,
                    None,
                    &mut (),
                    editor
                )),
                Some('@'),
                "{link} keeps the symlink marker with {spec:?}",
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn hardlinked_regular_files_use_measured_mh_fallback_and_precedence() {
    // Pinned GNU Readline 8.3 p6: present `mh` wins for a two-link
    // regular file; absent or empty `mh` falls back to `fi`; a single
    // link keeps its `*.txt` suffix style.
    let dir = tempfile::tempdir().expect("temp dir");
    let hard = dir.path().join("match-hard.txt");
    let single = dir.path().join("match-single.txt");
    fs::write(&hard, b"").expect("write hard-link fixture");
    fs::write(&single, b"").expect("write single-link fixture");
    fs::hard_link(&hard, dir.path().join("anchor-hard.txt")).expect("link fixture");
    use std::os::unix::fs::MetadataExt;
    assert_eq!(hard.metadata().expect("stat hard").nlink(), 2);
    assert_eq!(single.metadata().expect("stat single").nlink(), 1);

    let cases = [
        ("fi=34:mh=31", ["31", "34"]),
        ("fi=34", ["34", "34"]),
        ("fi=34:mh=", ["34", "34"]),
        ("fi=34:mh=31:*.txt=32", ["31", "32"]),
    ];
    for (spec, expected) in cases {
        for ((name, path), want) in [("match-hard.txt", &hard), ("match-single.txt", &single)]
            .into_iter()
            .zip(expected)
        {
            let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
            let metadata = FilenameMetadata::Filesystem {
                path: path.to_path_buf(),
                kind: CompletionFileKind::RegularFile,
                alias: false,
            };
            assert_ls(
                path,
                CompletionFileKind::RegularFile,
                b"mat",
                spec,
                Some(want),
            );
            assert_eq!(
                crate::hooks::with_detached_hook_editor(|editor| {
                    filename_visible_stats_marker(
                        b"mat",
                        &replacement,
                        Some(&metadata),
                        &mut (),
                        editor,
                    )
                }),
                None,
                "{name} keeps no visible-stats marker"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn hardlinked_executable_files_keep_ex_class() {
    // Measured GNU Readline 8.3 p6 with `LS_COLORS='ex=32:mh=31'`: both
    // hard-linked and single-link executables stay `ex` with `*`.
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let hard = dir.path().join("match-hard");
    let single = dir.path().join("match-single");
    fs::write(&hard, b"").expect("write hard-link fixture");
    fs::write(&single, b"").expect("write single-link fixture");
    fs::hard_link(&hard, dir.path().join("anchor-hard")).expect("link fixture");
    for path in [&hard, &single] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .expect("chmod executable fixture");
    }
    let spec = "ex=32:mh=31";
    for name in ["match-hard", "match-single"] {
        let path = dir.path().join(name);
        let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
        let metadata = FilenameMetadata::Filesystem {
            path: path.clone(),
            kind: CompletionFileKind::Executable,
            alias: false,
        };
        assert_ls(
            &path,
            CompletionFileKind::Executable,
            b"mat",
            spec,
            Some("32"),
        );
        assert_eq!(
            crate::hooks::with_detached_hook_editor(|editor| {
                filename_visible_stats_marker(
                    b"mat",
                    &replacement,
                    Some(&metadata),
                    &mut (),
                    editor,
                )
            }),
            Some('*'),
            "{name} keeps the executable marker"
        );
    }
}

#[cfg(unix)]
#[test]
fn multihardlink_visible_links_use_mh_for_regular_file_targets() {
    // Pinned GNU Readline 8.3 p6: under `ln=target`, a visible link with
    // more than one hard link uses an active `mh` style when its target
    // reaches the regular-file stage (plain `fi`, or an inactive
    // `ex` class). Directory, executable, FIFO, and orphan targets keep
    // their target class, and a single-link visible link keeps `fi`.
    use std::os::unix::{fs::PermissionsExt, fs::symlink};

    let dir = tempfile::tempdir().expect("temp dir");
    let hard = dir.path().join("match-hard");
    let single = dir.path().join("match-single");
    fs::write(&hard, b"").expect("write hard-link target");
    fs::write(&single, b"").expect("write single-link target");
    fs::hard_link(&hard, dir.path().join("anchor-hard")).expect("link target");
    let executable = dir.path().join("match-exec");
    fs::write(&executable, b"").expect("write executable target");
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))
        .expect("chmod executable target");
    symlink("match-single", dir.path().join("match-hlsl")).expect("link hard-linked symlink");
    symlink("match-hard", dir.path().join("match-tgthard")).expect("link symlink to hard target");
    symlink("match-exec", dir.path().join("match-tgtexec")).expect("link symlink to exec target");
    let subdir = dir.path().join("match-dir");
    fs::create_dir(&subdir).expect("mkdir symlink target");
    symlink("match-dir", dir.path().join("match-tgtdir")).expect("link symlink to dir target");
    symlink("no-such-target", dir.path().join("match-dang")).expect("link dangling symlink");
    fs::hard_link(
        dir.path().join("match-hlsl"),
        dir.path().join("match-hlsl2"),
    )
    .expect("link symlink itself");
    use std::os::unix::fs::MetadataExt;
    assert_eq!(
        dir.path()
            .join("match-hlsl")
            .symlink_metadata()
            .expect("stat link")
            .nlink(),
        2
    );

    // (fixture, expected style) under `ln=target` with an active `mh`.
    let spec = "ln=target:fi=30:di=31:or=33:pi=34:ex=37:mh=36";
    for (name, want) in [
        ("match-hlsl", "36"),
        ("match-hlsl2", "36"),
        ("match-tgthard", "30"),
        ("match-tgtexec", "37"),
        ("match-tgtdir", "31"),
        ("match-dang", "33"),
        ("match-hard", "36"),
        ("match-single", "30"),
    ] {
        let path = dir.path().join(name);
        let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
            Some(want),
            "{name} with LS_COLORS={spec:?}"
        );
        let metadata = FilenameMetadata::Filesystem {
            path: path.clone(),
            kind: CompletionFileKind::Symlink {
                to_directory: false,
            },
            alias: false,
        };
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
            Some(want),
            "cached {name} with LS_COLORS={spec:?}"
        );
    }
    // Without `mh` the hard-linked visible links fall back to `fi`.
    let spec = "ln=target:fi=30:di=31:or=33:pi=34:ex=37";
    for (name, want) in [
        ("match-hlsl", "30"),
        ("match-tgthard", "30"),
        ("match-hard", "30"),
    ] {
        let path = dir.path().join(name);
        let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
            Some(want),
            "{name} with LS_COLORS={spec:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn inactive_ex_and_setid_classes_reach_mh_for_multihardlink_files() {
    // Pinned GNU Readline 8.3 p6: an inactive (`""`) `ex` falls through
    // to `mh` for multi-link files before the suffix/`fi` chain, and an
    // inactive `su`/`sg` on a non-executable file resolves as a regular
    // file, skipping `ex` for the same chain.
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let hard_exec = dir.path().join("match-hard-exec");
    let single_exec = dir.path().join("match-single-exec");
    fs::write(&hard_exec, b"").expect("write hard-link fixture");
    fs::write(&single_exec, b"").expect("write single-link fixture");
    fs::hard_link(&hard_exec, dir.path().join("anchor-hard-exec")).expect("link fixture");
    for path in [&hard_exec, &single_exec] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .expect("chmod executable fixture");
    }
    let nosuid = dir.path().join("match-nosuid");
    fs::write(&nosuid, b"").expect("write setuid fixture");
    fs::set_permissions(&nosuid, fs::Permissions::from_mode(0o4644)).expect("chmod setuid fixture");

    let cases: [(&str, &[(&str, &str)]); 4] = [
        (
            "mh=36:fi=30:ex=",
            &[("match-hard-exec", "36"), ("match-single-exec", "30")],
        ),
        (
            "mh=36:fi=30:ex=0",
            &[("match-hard-exec", "36"), ("match-single-exec", "30")],
        ),
        ("su=:ex=37:fi=30:mh=36", &[("match-nosuid", "30")]),
        (
            "su=:sg=:ex=:mh=36:fi=30",
            &[("match-nosuid", "30"), ("match-hard-exec", "36")],
        ),
    ];
    for (spec, expected) in cases {
        for (name, want) in expected.iter() {
            let path = dir.path().join(name);
            let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                Some(*want),
                "{name} with LS_COLORS={spec:?}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn filesystem_directories_use_measured_sticky_classes() {
    // Measured GNU Readline 8.3 p6 matrix with
    // LS_COLORS='di=34:tw=32:ow=33:st=35': 0755 is di, 1777 is tw,
    // 0777 is ow, and 1700 is st.
    let dir = tempfile::tempdir().expect("temp dir");
    let spec = "di=34:tw=32:ow=33:st=35";
    for (name, mode, expected) in [
        ("match-plain", 0o755, "34"),
        ("match-tw", 0o1777, "32"),
        ("match-ow", 0o0777, "33"),
        ("match-st", 0o1700, "35"),
    ] {
        let path = dir_with_mode(dir.path(), name, mode);
        assert_ls(
            path,
            CompletionFileKind::Directory,
            b"mat",
            spec,
            Some(expected),
        );
    }
    // Portable annotations stay di even when tw/ow/st are defined.
    let candidate = CompletionCandidate::with_file_kind(
        b"virtual-dir".to_vec(),
        None,
        CompletionFileKind::Directory,
    );
    assert_eq!(
        filename_ls_color_code(b"vi", b"virtual-dir", candidate.filename_metadata(), spec)
            .as_deref(),
        Some("34"),
        "annotated directory with LS_COLORS={spec:?}"
    );
}
#[cfg(unix)]
#[test]
fn filesystem_directories_follow_measured_fallbacks() {
    // GNU Readline keeps built-in special-class styles for absent keys;
    // explicitly empty keys fall through, reaching di when all are empty.
    let dir = tempfile::tempdir().expect("temp dir");
    let fixtures = [
        ("match-plain", 0o755),
        ("match-tw", 0o1777),
        ("match-ow", 0o0777),
        ("match-st", 0o1700),
    ];
    for (name, mode) in fixtures {
        dir_with_mode(dir.path(), name, mode);
    }
    let cases: [(&str, [&str; 4]); 5] = [
        ("di=36", ["36", "30;42", "34;42", "37;44"]),
        ("", ["01;34", "30;42", "34;42", "37;44"]),
        ("di=36:tw=:ow=:st=", ["36", "36", "36", "36"]),
        ("di=36:tw=", ["36", "34;42", "34;42", "37;44"]),
        ("di=36:tw=:ow=", ["36", "37;44", "36", "37;44"]),
    ];
    for (spec, expected) in cases {
        for ((name, _), want) in fixtures.iter().zip(expected.iter()) {
            let path = dir.path().join(name);
            assert_ls(
                path,
                CompletionFileKind::Directory,
                b"mat",
                spec,
                Some(*want),
            );
        }
    }
}
