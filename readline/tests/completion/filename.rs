use super::*;

#[derive(Default)]
struct FilenameRewrite {
    response: Option<CompletionResponse>,
    calls: usize,
    entry_calls: usize,
}

impl Hooks for FilenameRewrite {
    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        self.response.clone()
    }

    fn rewrite_filename_prefix(
        &mut self,
        filename: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        assert_eq!(filename, b"typed-name");
        self.calls += 1;
        Some(b"rea".to_vec())
    }

    fn rewrite_filename_entry(
        &mut self,
        _: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        self.entry_calls += 1;
        None
    }
}

fn run_application_filename_completion(
    command: &str,
    variables: &str,
    hooks: &mut impl Hooks,
) -> (ReadlineResult, String) {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"vi\x0f\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .load_inputrc_str(&format!("\"\\C-o\": {command}\n{variables}"))
        .unwrap();
    let accepted = editor.read_line(Prompt::new("probe> "), hooks).unwrap();
    (accepted, editor.terminal().out.clone())
}

#[test]
fn application_file_kinds_apply_filename_policies_to_nonexistent_paths() {
    use CompletionFileKind::*;

    let root = tempfile::tempdir().unwrap();
    let parent = root.path().to_str().unwrap().replace('\\', "/");
    let replacement = format!("{parent}/virtual-item");
    let bytes = replacement.as_bytes();
    let display = Some("remote item".to_owned());
    let directory = CompletionCandidate::directory(bytes.to_vec(), display.clone());
    let plain = CompletionCandidate::new(bytes.to_vec(), display.clone());
    assert_eq!(directory, plain);
    assert_eq!(format!("{directory:?}"), format!("{plain:?}"));

    let link_dir = Symlink { to_directory: true };
    let link_file = Symlink {
        to_directory: false,
    };
    let link_with_dir_target = SymlinkWithTarget {
        target: readline::SymlinkTargetKind::Directory,
    };
    let (on, off) = ("on", "off");
    // With both listing flags on, a symlink to a directory lists as `/@`,
    // while export uses only `@`. Insertion needs both directory-marking
    // options; the symlink-specific option is an additional gate.
    for (kind, filenames, (mark_dir, mark_link, stats), (insert, list, export)) in [
        (None, true, (on, off, off), ("/", "/", "/")), // Directory shorthand
        (Some(Directory), true, (on, off, off), ("/", "/", "/")),
        (Some(Directory), true, (off, off, on), ("", "/", "/")),
        (Some(Directory), true, (off, off, off), ("", "", "")),
        (Some(link_dir), true, (on, on, off), ("/", "/", "/")),
        (Some(link_dir), true, (on, off, off), ("", "/", "/")),
        (Some(link_dir), true, (on, on, on), ("/", "/@", "@")),
        (Some(link_dir), true, (on, off, on), ("", "/@", "@")),
        (Some(link_dir), true, (off, on, on), ("", "@", "@")),
        (Some(link_dir), true, (off, on, off), ("", "", "")),
        (
            Some(link_with_dir_target),
            true,
            (on, on, on),
            ("/", "/@", "@"),
        ),
        (
            Some(link_with_dir_target),
            true,
            (on, off, on),
            ("", "/@", "@"),
        ),
        (
            Some(link_with_dir_target),
            true,
            (off, on, on),
            ("", "@", "@"),
        ),
        (Some(link_file), true, (on, on, on), (" ", "@", "@")),
        (Some(Executable), true, (on, off, on), (" ", "*", "*")),
        (Some(Executable), true, (on, off, off), (" ", "", "")),
        (Some(Fifo), true, (on, off, on), (" ", "|", "|")),
        (Some(Socket), true, (on, off, on), (" ", "=", "=")),
        (Some(RegularFile), true, (on, off, on), (" ", "", "")),
        (Some(Other), true, (on, off, on), (" ", "", "")),
        (Some(link_dir), false, (on, on, on), (" ", "", "")),
    ] {
        let candidate = kind.map_or_else(
            || directory.clone(),
            |kind| CompletionCandidate::with_file_kind(bytes.to_vec(), display.clone(), kind),
        );
        let variables = format!(
            "set mark-directories {mark_dir}\nset mark-symlinked-directories {mark_link}\nset visible-stats {stats}"
        );
        let mut hooks = OptionCompletion {
            options: CompletionOptions {
                filenames,
                noquote: true,
                ..Default::default()
            },
            candidates: vec![candidate],
        };
        let mut run =
            |command| run_application_filename_completion(command, &variables, &mut hooks);
        let case = format!("{kind:?}, filenames={filenames}, {mark_dir}/{mark_link}/{stats}");
        assert_eq!(
            run("complete").0,
            ReadlineResult::Line(format!("{replacement}{insert}").into_bytes()),
            "{case}"
        );
        for (command, expected) in [
            ("possible-completions", format!("\r\nremote item{list}\r\n")),
            (
                "export-completions",
                format!("\r\n1\nvi\n0:2\n{replacement}{export}\n"),
            ),
        ] {
            let (accepted, output) = run(command);
            assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
            assert!(output.contains(&expected), "{case}, {command}: {output:?}");
        }
    }
}

#[test]
fn application_mark_symlinked_directories_override_controls_symlink_insertion() {
    use CompletionFileKind::Symlink;

    struct Override {
        mark: Option<bool>,
    }

    impl Hooks for Override {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::with_file_kind(
                    b"link".to_vec(),
                    None,
                    Symlink { to_directory: true },
                )],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    mark_symlinked_directories: self.mark,
                    ..Default::default()
                },
                ..Default::default()
            })
        }
    }

    // With mark-directories on, an explicit response override follows the
    // callback rather than the inputrc value in both polarities, while unset
    // keeps editor policy. The gate stays closed when mark-directories is off.
    for (inputrc_link, mark, expected) in [
        ("off", Some(true), b"link/".as_slice()),
        ("on", Some(false), b"link".as_slice()),
        ("off", None, b"link".as_slice()),
        ("on", None, b"link/".as_slice()),
    ] {
        let mut hooks = Override { mark };
        let (accepted, _) = run_application_filename_completion(
            "complete",
            &format!("set mark-directories on\nset mark-symlinked-directories {inputrc_link}"),
            &mut hooks,
        );
        assert_eq!(
            accepted,
            ReadlineResult::Line(expected.to_vec()),
            "inputrc={inputrc_link}, override={mark:?}",
        );
    }

    // The mark-symlinked-directories override cannot open the separate
    // mark-directories gate or affect listing/export. With editor policy
    // marking symlinked directories but the response disabling them,
    // insertion drops the slash while listing and export keep it.
    let mut hooks = Override { mark: Some(true) };
    let (accepted, _) = run_application_filename_completion(
        "complete",
        "set mark-directories off\nset mark-symlinked-directories on",
        &mut hooks,
    );
    assert_eq!(accepted, ReadlineResult::Line(b"link".to_vec()));
    let (accepted, output) = run_application_filename_completion(
        "possible-completions",
        "set mark-directories on\nset mark-symlinked-directories on",
        &mut Override { mark: Some(false) },
    );
    assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
    assert!(output.contains("\r\nlink/\r\n"), "{output:?}");
    let (accepted, output) = run_application_filename_completion(
        "export-completions",
        "set mark-directories on\nset mark-symlinked-directories on",
        &mut Override { mark: Some(false) },
    );
    assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
    assert!(output.contains("\nlink/\n"), "{output:?}");

    // A real directory keeps its slash when mark-directories is on, even with
    // the symlink override disabled.
    struct RealDir;
    impl Hooks for RealDir {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::directory(b"real".to_vec(), None)],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    mark_symlinked_directories: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            })
        }
    }
    let (accepted, _) = run_application_filename_completion(
        "complete",
        "set mark-directories on\nset mark-symlinked-directories on",
        &mut RealDir,
    );
    assert_eq!(accepted, ReadlineResult::Line(b"real/".to_vec()));
}

#[test]
fn application_mark_directories_override_controls_directory_listing_markers() {
    struct Override {
        mark: Option<bool>,
        candidate: CompletionCandidate,
    }

    impl Hooks for Override {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![self.candidate.clone()],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    mark_directories: self.mark,
                    ..Default::default()
                },
                ..Default::default()
            })
        }
    }

    let root = tempfile::tempdir().unwrap();
    let dir_path = root.path().join("real-dir");
    std::fs::create_dir(&dir_path).unwrap();
    #[cfg(windows)]
    let dir_bytes = dir_path.to_str().unwrap().replace('\\', "/").into_bytes();
    #[cfg(not(windows))]
    let dir_bytes = {
        use std::os::unix::ffi::OsStrExt;
        dir_path.as_os_str().as_bytes().to_vec()
    };

    // Insertion follows the response override in both polarities, while `None`
    // keeps editor policy.
    for (inputrc, mark, expected) in [
        ("off", Some(true), "/"),
        ("on", Some(false), ""),
        ("off", None, ""),
        ("on", None, "/"),
    ] {
        let mut hooks = Override {
            mark,
            candidate: CompletionCandidate::new(dir_bytes.clone(), None),
        };
        let (accepted, _) = run_application_filename_completion(
            "complete",
            &format!("set mark-directories {inputrc}"),
            &mut hooks,
        );
        assert_eq!(
            accepted,
            ReadlineResult::Line([dir_bytes.as_slice(), expected.as_bytes()].concat()),
            "insertion inputrc={inputrc}, override={mark:?}",
        );
    }

    // Listing follows the same ordinary-directory override.
    for (inputrc, mark, expected) in [
        ("off", Some(true), "real-dir/"),
        ("on", Some(false), "real-dir"),
        ("off", None, "real-dir"),
        ("on", None, "real-dir/"),
    ] {
        let mut hooks = Override {
            mark,
            candidate: CompletionCandidate::new(dir_bytes.clone(), None),
        };
        let (accepted, output) = run_application_filename_completion(
            "possible-completions",
            &format!("set mark-directories {inputrc}"),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
        assert!(
            output.contains(&format!("\r\n{expected}\r\n")),
            "listing inputrc={inputrc}, override={mark:?}: {output:?}",
        );
    }

    // Export keeps editor policy regardless of the ordinary override.
    for (inputrc, mark, expected_suffix) in [("off", Some(true), ""), ("on", Some(false), "/")] {
        let mut hooks = Override {
            mark,
            candidate: CompletionCandidate::new(dir_bytes.clone(), None),
        };
        let (accepted, output) = run_application_filename_completion(
            "export-completions",
            &format!("set mark-directories {inputrc}"),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
        let expected = [dir_bytes.as_slice(), expected_suffix.as_bytes()].concat();
        assert!(
            output
                .as_bytes()
                .windows(expected.len())
                .any(|window| window == expected),
            "export inputrc={inputrc}, override={mark:?}: {output:?}",
        );
    }

    use CompletionFileKind::Symlink;

    // Symlink insertion uses the response mark-directories value as its gate,
    // with mark-symlinked-directories as an additional gate; `None` keeps
    // editor policy.
    for (inputrc_mark, mark_directories_override, inputrc_link, expected) in [
        ("off", Some(true), "off", "link"),
        ("off", Some(true), "on", "link/"),
        ("on", Some(false), "off", "link"),
        ("on", Some(false), "on", "link"),
        ("off", None, "on", "link"),
        ("on", None, "on", "link/"),
    ] {
        let mut hooks = Override {
            mark: mark_directories_override,
            candidate: CompletionCandidate::with_file_kind(
                b"link".to_vec(),
                None,
                Symlink { to_directory: true },
            ),
        };
        let (accepted, _) = run_application_filename_completion(
            "complete",
            &format!(
                "set mark-directories {inputrc_mark}\nset mark-symlinked-directories {inputrc_link}"
            ),
            &mut hooks,
        );
        assert_eq!(
            accepted,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "symlink insertion inputrc={inputrc_mark}, mark-directories override={mark_directories_override:?}, link={inputrc_link}",
        );
    }

    // Listing uses the mark-directories response override, while the
    // mark-symlinked-directories inputrc value has no effect on its slash.
    for (inputrc_mark, mark_directories_override, inputrc_link, expected) in [
        ("off", Some(true), "off", "link/"),
        ("off", Some(true), "on", "link/"),
        ("on", Some(false), "off", "link"),
        ("on", Some(false), "on", "link"),
    ] {
        let mut hooks = Override {
            mark: mark_directories_override,
            candidate: CompletionCandidate::with_file_kind(
                b"link".to_vec(),
                None,
                Symlink { to_directory: true },
            ),
        };
        let (accepted, output) = run_application_filename_completion(
            "possible-completions",
            &format!(
                "set mark-directories {inputrc_mark}\nset mark-symlinked-directories {inputrc_link}"
            ),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
        assert!(
            output.contains(&format!("\r\n{expected}\r\n")),
            "symlink listing inputrc={inputrc_mark}, mark-directories override={mark_directories_override:?}, link={inputrc_link}: {output:?}",
        );
    }

    // Unset keeps the editor mark-directories policy for symlink listings.
    for (inputrc_mark, inputrc_link, expected) in [("off", "off", "link"), ("on", "on", "link/")] {
        let mut hooks = Override {
            mark: None,
            candidate: CompletionCandidate::with_file_kind(
                b"link".to_vec(),
                None,
                Symlink { to_directory: true },
            ),
        };
        let (accepted, output) = run_application_filename_completion(
            "possible-completions",
            &format!(
                "set mark-directories {inputrc_mark}\nset mark-symlinked-directories {inputrc_link}"
            ),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
        assert!(
            output.contains(&format!("\r\n{expected}\r\n")),
            "symlink listing inputrc={inputrc_mark}, override=None, link={inputrc_link}: {output:?}",
        );
    }

    // Export continues to use editor policy, not the per-response override.
    for (inputrc_mark, mark_directories_override, expected) in
        [("off", Some(true), "link"), ("on", Some(false), "link/")]
    {
        let mut hooks = Override {
            mark: mark_directories_override,
            candidate: CompletionCandidate::with_file_kind(
                b"link".to_vec(),
                None,
                Symlink { to_directory: true },
            ),
        };
        let (accepted, output) = run_application_filename_completion(
            "export-completions",
            &format!("set mark-directories {inputrc_mark}\nset mark-symlinked-directories on"),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
        assert!(
            output.contains(&format!("\n{expected}\n")),
            "symlink export inputrc={inputrc_mark}, mark-directories override={mark_directories_override:?}: {output:?}",
        );
    }
}

#[test]
fn filename_stat_path_rewrite_changes_classification_not_the_candidate() {
    struct StatPath {
        candidate: CompletionCandidate,
        alternate: Option<Vec<u8>>,
        seen: Vec<Vec<u8>>,
    }

    impl Hooks for StatPath {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![self.candidate.clone()],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    ..Default::default()
                },
                ..Default::default()
            })
        }

        fn rewrite_filename_stat_path(
            &mut self,
            path: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.seen.push(path.to_vec());
            self.alternate.clone()
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let path = |name| {
        let path = dir.path().join(name);
        if cfg!(windows) {
            path.to_str().unwrap().replace('\\', "/").into_bytes()
        } else {
            path.as_os_str().as_encoded_bytes().to_vec()
        }
    };
    let missing = path("unmapped");
    let existing = path("target");
    std::fs::create_dir(dir.path().join("target")).unwrap();
    for (spelling, kind, alternate, marked) in [
        (&missing, None, Some(existing.clone()), true),
        (&missing, None, None, false),
        (&existing, None, None, true),
        (
            &missing,
            Some(CompletionFileKind::RegularFile),
            Some(existing.clone()),
            false,
        ),
    ] {
        let label = Some("candidate label".to_owned());
        let mut hooks = StatPath {
            candidate: match kind {
                Some(kind) => CompletionCandidate::with_file_kind(spelling.clone(), label, kind),
                None => CompletionCandidate::new(spelling.clone(), label),
            },
            alternate,
            seen: Vec::new(),
        };
        let (accepted, _) =
            run_application_filename_completion("complete", "set mark-directories on", &mut hooks);
        let suffix = if marked { b"/" } else { b" " };
        assert_eq!(
            accepted,
            ReadlineResult::Line([spelling.as_slice(), suffix].concat())
        );
        for variables in [
            "set mark-directories on\nset visible-stats off",
            "set mark-directories off\nset visible-stats on",
        ] {
            let (accepted, output) =
                run_application_filename_completion("possible-completions", variables, &mut hooks);
            assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
            let label = if marked {
                "candidate label/"
            } else {
                "candidate label"
            };
            assert!(output.contains(&format!("\r\n{label}\r\n")), "{output:?}");
        }
        let (_, output) = run_application_filename_completion(
            "export-completions",
            "set mark-directories off\nset visible-stats on",
            &mut hooks,
        );
        let exported = [spelling.as_slice(), if marked { b"/\n" } else { b"\n" }].concat();
        assert!(
            output
                .as_bytes()
                .windows(exported.len())
                .any(|bytes| bytes == exported)
        );
        if kind.is_some() {
            assert!(hooks.seen.is_empty());
        } else {
            assert_eq!(hooks.seen, [spelling.as_slice(); 4]);
        }

        hooks.seen.clear();
        run_application_filename_completion(
            "possible-completions",
            "set mark-directories off\nset visible-stats off\nset colored-stats on",
            &mut hooks,
        );
        assert!(
            hooks.seen.is_empty(),
            "coloring must not rewrite the stat path"
        );
    }

    // Both insertion and visible stats pass a basename relative to the typed directory.
    let mut hooks = StatPath {
        candidate: CompletionCandidate::plain(b"unmapped".to_vec()),
        alternate: Some(existing),
        seen: Vec::new(),
    };
    let input = path("unmap");
    assert_eq!(
        complete_line(&input, &mut hooks),
        ReadlineResult::Line(b"unmapped/".to_vec())
    );
    let (_, listing) = run_filename_rewrite(
        &[input.as_slice(), b"\x0f\r"].concat(),
        "possible-completions\nset mark-directories off\nset visible-stats on",
        &mut hooks,
    );
    assert_eq!(listing, "unmapped/\r\n");
    assert_eq!(hooks.seen, [missing.as_slice(); 2]);
}

#[test]
fn filename_stat_path_rewrite_does_not_change_dirnames_matches() {
    struct StatPath {
        file: String,
        directory: String,
        calls: usize,
    }

    impl Hooks for StatPath {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                options: CompletionOptions {
                    dirnames: true,
                    ..Default::default()
                },
                ..Default::default()
            })
        }

        fn rewrite_filename_stat_path(
            &mut self,
            path: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.calls += 1;
            if path.ends_with(b"match-file") {
                Some(self.directory.as_bytes().to_vec())
            } else if path.ends_with(b"match-dir") {
                Some(self.file.as_bytes().to_vec())
            } else {
                None
            }
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("match-file"), b"").unwrap();
    std::fs::create_dir(root.path().join("match-dir")).unwrap();
    std::fs::create_dir(root.path().join("other-dir")).unwrap();
    let parent = root.path().to_str().unwrap().replace('\\', "/");
    let mut hooks = StatPath {
        file: format!("{parent}/match-file"),
        directory: format!("{parent}/match-dir"),
        calls: 0,
    };
    let word = format!("{parent}/match-");
    let input = format!("'{word}'");
    let (accepted, exported) = run_filename_rewrite(
        format!("{input}\x0f\r").as_bytes(),
        "export-completions\nset mark-directories off\nset visible-stats off",
        &mut hooks,
    );
    assert_eq!(accepted, ReadlineResult::Line(input.as_bytes().to_vec()));
    assert_eq!(
        exported,
        format!("1\n{word}\n0:{}\n{}\n", input.len(), hooks.directory)
    );
    assert_eq!(hooks.calls, 0, "directory filtering must not call the hook");
}

#[cfg(unix)]
#[test]
fn filename_stat_path_rewrite_uses_visible_raw_path_for_a_filesystem_alias() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    struct StatPath {
        visible: Vec<u8>,
        alternate: Option<Vec<u8>>,
        calls: usize,
    }

    impl Hooks for StatPath {
        fn rewrite_filename_entry(
            &mut self,
            name: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            (name == b"original-\xff").then(|| b"alias".to_vec())
        }

        fn rewrite_filename_stat_path(
            &mut self,
            path: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(path, self.visible);
            self.calls += 1;
            self.alternate.clone()
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join(OsStr::from_bytes(b"parent-\xfe"));
    std::fs::create_dir(&dir).unwrap();
    let original = dir.join(OsStr::from_bytes(b"original-\xff"));
    let alternate = dir.join(OsStr::from_bytes(b"runner-\xfd"));
    std::fs::create_dir(&original).unwrap();
    std::fs::write(&alternate, b"").unwrap();
    std::fs::set_permissions(&alternate, std::fs::Permissions::from_mode(0o755)).unwrap();
    let parent = dir.as_os_str().as_bytes();
    let input = [parent, b"/al"].concat();
    let listing_input = [input.as_slice(), b"\x0f\r"].concat();
    let mut hooks = StatPath {
        visible: [parent, b"/alias"].concat(),
        alternate: None,
        calls: 0,
    };
    for (alternate, tail, listed) in [
        (None, b"/alias ".as_slice(), "alias\r\n"),
        (
            Some(alternate.as_os_str().as_bytes().to_vec()),
            b"/alias ",
            "alias*\r\n",
        ),
    ] {
        hooks.alternate = alternate;
        assert_eq!(
            complete_line(&input, &mut hooks),
            ReadlineResult::Line([parent, tail].concat())
        );
        let (accepted, listing) = run_filename_rewrite(
            &listing_input,
            "possible-completions\nset mark-directories off\nset visible-stats on",
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(input.clone()));
        assert_eq!(listing, listed);

        let expected_directory_label = "alias\r\n";
        let (_, directory_listing) = run_filename_rewrite(
            &listing_input,
            "possible-completions\nset mark-directories on\nset visible-stats off",
            &mut hooks,
        );
        assert_eq!(directory_listing, expected_directory_label);
    }
    assert!(hooks.calls > 0);
}

#[test]
fn colored_stats_styles_annotated_filename_labels_before_markers() {
    const CHILD: &str = "SUSHLINE_COLORED_STATS_LABELS_TEST";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "colored_stats_styles_annotated_filename_labels_before_markers",
            ])
            .env(CHILD, "1")
            .env("LS_COLORS", "ex=97;46:ln=92:di=01;34")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    use CompletionFileKind::Executable;
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            filenames: true,
            ..Default::default()
        },
        candidates: vec![
            CompletionCandidate::with_file_kind(
                b"virtual/default-runner".to_vec(),
                None,
                Executable,
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/custom-runner".to_vec(),
                Some("remote runner".to_owned()),
                Executable,
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/styled-runner".to_vec(),
                Some("\x1b[35mstyled runner\x1b[0m".to_owned()),
                Executable,
            ),
            CompletionCandidate::directory(
                b"virtual/directory".to_vec(),
                Some("remote directory".to_owned()),
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/directory-label".to_vec(),
                Some("remote labeled directory/".to_owned()),
                CompletionFileKind::Directory,
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/runner-label".to_vec(),
                Some("remote labeled runner*".to_owned()),
                Executable,
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/runner-slash-label".to_vec(),
                Some("remote runner/".to_owned()),
                Executable,
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/link-label".to_vec(),
                Some("remote link@".to_owned()),
                CompletionFileKind::Symlink {
                    to_directory: false,
                },
            ),
        ],
    };
    let (_, output) = run_application_filename_completion(
        "possible-completions",
        "set colored-stats on\nset visible-stats on\nset mark-directories on",
        &mut hooks,
    );
    let (_, without_visible_stats) = run_application_filename_completion(
        "possible-completions",
        "set colored-stats on\nset visible-stats off\nset mark-directories on",
        &mut hooks,
    );
    assert!(
        without_visible_stats.contains("\x1b[01;34mremote labeled directory\x1b[0m/"),
        "pre-suffixed directory slash must remain outside SGR without visible-stats: {without_visible_stats:?}"
    );
    assert!(
        without_visible_stats.contains("\x1b[97;46mremote runner/\x1b[0m"),
        "slash in an executable display label must remain part of its colored label: {without_visible_stats:?}"
    );

    for expected in [
        "\x1b[97;46mdefault-runner\x1b[0m*",
        "\x1b[97;46mremote runner\x1b[0m*",
        "\x1b[35mstyled runner\x1b[0m*",
        "\x1b[01;34mremote directory\x1b[0m/",
        "\x1b[01;34mremote labeled directory\x1b[0m/",
        "\x1b[97;46mremote labeled runner\x1b[0m*",
        "\x1b[97;46mremote runner/\x1b[0m*",
        "\x1b[92mremote link\x1b[0m@",
    ] {
        assert!(
            output.contains(expected),
            "missing {expected:?}: {output:?}"
        );
    }
}

#[test]
fn application_file_kinds_follow_surviving_rows_and_reject_replacement_edits() {
    use CompletionFileKind::*;

    struct Transform(OptionCompletion);
    impl Hooks for Transform {
        fn complete(
            &mut self,
            request: CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0.complete(request, editor)
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            candidates.retain(|candidate| candidate.display_text() != Some("drop"));
            candidates.reverse(); // Put the executable ahead of the directory with the same bytes.
            for candidate in candidates {
                match candidate.display_text() {
                    Some("update display") => candidate.set_display(Some("kept runner".to_owned())),
                    Some("setter edit") => {
                        let mut changed = candidate.replacement_bytes().to_vec();
                        changed.pop();
                        candidate.set_replacement(changed);
                    }
                    Some("in-place edit") => {
                        candidate.replacement.pop();
                    }
                    _ => {}
                }
            }
        }
    }

    let root = tempfile::tempdir().unwrap();
    let parent = root.path().to_str().unwrap().replace('\\', "/");
    let virtual_name = format!("{parent}/virtual");
    let candidate = |suffix, display: &str, kind| {
        CompletionCandidate::with_file_kind(
            format!("{virtual_name}{suffix}").into_bytes(),
            Some(display.to_owned()),
            kind,
        )
    };
    let mut hooks = Transform(OptionCompletion {
        options: CompletionOptions {
            filenames: true,
            ..Default::default()
        },
        candidates: vec![
            candidate("", "losing duplicate", Directory),
            candidate("-c!", "in-place edit", Symlink { to_directory: true }),
            candidate("", "update display", Executable),
            candidate("-drop", "drop", Socket),
            candidate("-b!", "setter edit", Fifo),
            candidate("-a", "kept directory", Directory),
        ],
    });
    let variables = "set mark-directories on\nset visible-stats on";
    let (accepted, output) =
        run_application_filename_completion("export-completions", variables, &mut hooks);
    assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
    // The exact common-prefix record also uses the winning row's kind.
    let expected = format!(
        "\r\n5\nvi\n0:2\n{virtual_name}*\n{virtual_name}*\n{virtual_name}-a/\n{virtual_name}-b\n{virtual_name}-c\n"
    );
    assert!(output.contains(&expected), "{output:?}");

    let (_, output) =
        run_application_filename_completion("possible-completions", variables, &mut hooks);
    assert!(
        output.contains("kept runner*") && output.contains("kept directory/"),
        "{output:?}"
    );
    assert!(
        !output.contains("losing duplicate") && !output.contains("drop"),
        "{output:?}"
    );
}

#[test]
fn glob_complete_marks_directories_but_glob_expand_does_not() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("alpha-dir")).unwrap();
    let word = format!("{}/al*", dir.path().display());

    for (command, suffix) in [("glob-complete-word", "/"), ("glob-expand-word", "")] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(word.as_bytes().to_vec()),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str(&format!("\"\\C-o\": {command}"))
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(
                format!("{}/alpha-dir{suffix}", dir.path().display()).into_bytes()
            ),
            "{command}"
        );
    }
}

#[test]
fn glob_completion_hook_can_expand_non_utf8_patterns() {
    struct ByteGlobHook;

    impl Hooks for ByteGlobHook {
        fn glob_expand(
            &mut self,
            pattern: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            assert_eq!(pattern, b"pre\xff*");
            Some(vec![b"pre\xff-match".to_vec()])
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"pre\xff*".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ByteGlobHook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": glob-complete-word")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"pre\xff-match ".to_vec()));
}

fn run_filename_rewrite(
    input: &[u8],
    command: &str,
    hooks: &mut impl Hooks,
) -> (ReadlineResult, String) {
    run_filename_rewrite_with_inputrc(
        input,
        &format!("\"\\C-o\": {command}\n\"\\C-i\": complete"),
        hooks,
    )
}

fn run_filename_rewrite_with_inputrc(
    input: &[u8],
    inputrc: &str,
    hooks: &mut impl Hooks,
) -> (ReadlineResult, String) {
    let mut terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(input.to_vec())]);
    terminal.columns = 512;
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor.load_inputrc_str(inputrc).unwrap();
    let accepted = editor.read_line(Prompt::new("probe> "), hooks).unwrap();
    let out = &editor.terminal().out;
    let (_, below_input) = out.split_once("\r\n").unwrap_or_else(|| panic!("{out:?}"));
    let (listing, _) = below_input
        .split_once("probe> ")
        .unwrap_or_else(|| panic!("{out:?}"));
    (accepted, listing.to_owned())
}

#[cfg(unix)]
#[test]
fn filename_rewrite_edit_cancels_completion() {
    use std::os::unix::ffi::OsStrExt;

    struct EditEntry {
        calls: usize,
    }

    impl Hooks for EditEntry {
        fn rewrite_filename_entry(
            &mut self,
            _name: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.calls += 1;
            editor.insert_text(b"!");
            None
        }
    }

    let temp = tempfile::tempdir().unwrap();
    for name in ["alpha", "alpine", "alps"] {
        std::fs::write(temp.path().join(name), b"").unwrap();
    }
    let input = [temp.path().as_os_str().as_bytes(), b"/al"].concat();
    let mut hooks = EditEntry { calls: 0 };
    let result = complete_line(&input, &mut hooks);
    assert_eq!(hooks.calls, 1, "the first edit must stop the filename scan");
    assert_eq!(
        result,
        ReadlineResult::Line([input.as_slice(), b"!"].concat())
    );
}

#[test]
fn filename_rewrite_matches_the_readline_8_3_fixture() {
    const CHILD: &str = "SUSHLINE_FILENAME_REWRITE_TEST";
    if std::env::var_os(CHILD).is_none() {
        // Run the relative-path fixture without changing the test runner's CWD.
        let dir = tempfile::tempdir().unwrap();
        for name in ["real-one", "real-two", "other"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "filename_rewrite_matches_the_readline_8_3_fixture",
            ])
            .current_dir(dir.path())
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let input = b"./typed-name\x0f\t\r";
    let mut hooks = FilenameRewrite::default();
    assert_eq!(
        run_filename_rewrite(input, "export-completions", &mut hooks),
        (
            ReadlineResult::Line(b"./real-".to_vec()),
            "3\n./typed-name\n0:12\n./real-\n./real-one\n./real-two\n".into()
        )
    );
    assert_eq!(hooks.calls, 2);
    assert_eq!(
        run_filename_rewrite(input, "export-completions", &mut ()),
        (
            ReadlineResult::Line(b"./typed-name".to_vec()),
            "0\n./typed-name\n0:12\n".into()
        )
    );
    assert_eq!(
        run_filename_rewrite(
            b"./typed-name\x0f\r",
            "possible-filename-completions",
            &mut hooks
        ),
        (
            ReadlineResult::Line(b"./typed-name".to_vec()),
            "real-one  real-two\r\n".into()
        )
    );
}

#[test]
fn filename_rewrite_only_matches_builtin_fallback_candidates() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("real-file"), "").unwrap();
    std::fs::create_dir(dir.path().join("real-folder")).unwrap();
    let directory = dir.path().display();
    // The filename spans a quote boundary, so the callback must see dequoted bytes.
    let input = format!("'{directory}/typed'-name");
    let keys = format!("{input}\x0f\r");
    let application = format!("{directory}/typed-name-from-app");
    let for_app = || vec![CompletionCandidate::plain(application.as_bytes().to_vec())];
    for (candidates, default, dirnames, plusdirs, calls, expected) in [
        (
            vec![],
            true,
            false,
            false,
            1,
            format!("{directory}/real-f\n{directory}/real-file\n{directory}/real-folder/\n"),
        ),
        (
            vec![],
            false,
            true,
            false,
            1,
            format!("{directory}/real-folder/\n"),
        ),
        (
            for_app(),
            false,
            false,
            true,
            1,
            format!("{directory}/\n{directory}/real-folder/\n{application}\n"),
        ),
        (
            for_app(),
            false,
            false,
            false,
            0,
            format!("{application}\n"),
        ),
    ] {
        let mut hooks = FilenameRewrite {
            response: Some(CompletionResponse {
                common_prefix: None,
                candidates,
                options: CompletionOptions {
                    filenames: true,
                    default,
                    dirnames,
                    plusdirs,
                    ..Default::default()
                },
            }),
            ..Default::default()
        };
        let (accepted, output) =
            run_filename_rewrite(keys.as_bytes(), "export-completions", &mut hooks);
        assert_eq!(accepted, ReadlineResult::Line(input.as_bytes().to_vec()));
        assert_eq!(hooks.calls, calls);
        assert_eq!(hooks.entry_calls, calls * 4); // two entries plus `.` and `..`
        let count = expected.lines().count();
        let word = format!("{directory}/typed-name");
        assert_eq!(
            output,
            format!("{count}\n{word}\n0:{}\n{expected}", input.len())
        );
    }
}

#[test]
fn filename_directory_rewrite_composes_with_completion_word_dequoting() {
    struct Dequote<'a> {
        root: &'a str,
        directories_only: bool,
        lookup_calls: usize,
        directory_calls: usize,
    }

    impl Hooks for Dequote<'_> {
        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            _scope: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            // The fixture pins Meta input policy so its raw 0xff marker reaches
            // the hook unchanged on every host.
            let suffix = context.word.strip_prefix(b"@/\xff").unwrap();
            Some([b"@/".as_slice(), suffix].concat())
        }

        fn rewrite_filename_directory(
            &mut self,
            directory: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.directory_calls += 1;
            let expected = if cfg!(windows) {
                b"@/".as_slice()
            } else {
                b"@"
            };
            assert_eq!(directory, expected);
            Some(self.root.as_bytes().to_vec())
        }

        fn rewrite_completion_word(
            &mut self,
            _: &CompletionContext,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            Some(b"application-only".to_vec())
        }

        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.directories_only.then(|| CompletionResponse {
                options: CompletionOptions {
                    dirnames: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }

        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            quote: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.lookup_calls += 1;
            assert_eq!(word, b"@/report f");
            assert_eq!(quote, Some('\''));
            self.directories_only
                .then(|| word.strip_suffix(b"f").unwrap().to_vec())
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("report file"), b"").unwrap();
    std::fs::create_dir(root.path().join("report dir")).unwrap();
    let path = root.path().to_str().unwrap().replace('\\', "/");
    let input = b"'@/\xffreport f";
    for (directories_only, display, inserted) in [
        (false, "report file\r\n", b"'@/report file' ".as_slice()),
        (true, "report dir/\r\n", b"'@/report dir'/"),
    ] {
        let mut hooks = Dequote {
            root: &path,
            directories_only,
            lookup_calls: 0,
            directory_calls: 0,
        };
        let listing_inputrc = "set convert-meta off\nset input-meta on\nset mark-directories on\n\"\\C-o\": possible-completions\n\"\\C-i\": complete";
        let (accepted, listing) = run_filename_rewrite_with_inputrc(
            &[input.as_slice(), b"\x0f\r"].concat(),
            listing_inputrc,
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(input.to_vec()));
        assert_eq!(listing, display);
        let insertion_inputrc =
            "set convert-meta off\nset input-meta on\nset mark-directories on\n\"\\C-o\": complete";
        assert_eq!(
            completion_line_with_inputrc(input, insertion_inputrc, &mut hooks),
            ReadlineResult::Line(inserted.to_vec())
        );
        assert_eq!(hooks.lookup_calls, 2);
        assert_eq!(hooks.directory_calls, 2);
    }
}

#[test]
fn filename_directory_rewrite_dequotes_reopened_filename_scope() {
    struct Dequote {
        replace_percent: bool,
        dequote_contexts: Vec<(CompletionWordScope, CompletionContext)>,
        application_contexts: Vec<CompletionContext>,
        lookup_words: Vec<Vec<u8>>,
    }

    impl Hooks for Dequote {
        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            scope: CompletionWordScope,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            editor.ring_bell();
            self.dequote_contexts.push((scope, context.clone()));
            Some(
                context
                    .word
                    .iter()
                    .map(|byte| {
                        if self.replace_percent && *byte == b'%' {
                            b't'
                        } else {
                            *byte
                        }
                    })
                    .collect(),
            )
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.application_contexts.push(request.context);
            Some(CompletionResponse {
                options: CompletionOptions {
                    default: true,
                    plusdirs: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }

        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            quote: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.lookup_words.push(word.to_vec());
            assert_eq!(quote, Some('\''));
            None
        }
    }

    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("match file"), b"").unwrap();
    let directory = directory.path().to_str().unwrap().replace('\\', "/");

    for (typed_suffix, replace_percent) in [("mat", false), ("ma%", true)] {
        let input = format!("echo 'prefix'x'{directory}/{typed_suffix}");
        let expected_path = format!("{directory}/mat");
        let expected_application_word = format!("prefixx{expected_path}");
        let expected = format!("echo 'prefix'x'{directory}/match file' ");
        let mut hooks = Dequote {
            replace_percent,
            dequote_contexts: Vec::new(),
            application_contexts: Vec::new(),
            lookup_words: Vec::new(),
        };

        assert_eq!(
            complete_line(input.as_bytes(), &mut hooks),
            ReadlineResult::Line(expected.into_bytes())
        );
        assert_eq!(hooks.dequote_contexts.len(), 2);
        let (application_scope, application_context) = &hooks.dequote_contexts[0];
        let (filename_scope, filename_context) = &hooks.dequote_contexts[1];
        assert_eq!(*application_scope, CompletionWordScope::Application);
        assert_eq!(*filename_scope, CompletionWordScope::Filename);
        assert_eq!(
            application_context.word,
            format!("prefixx{directory}/{typed_suffix}").into_bytes()
        );
        assert_eq!(
            filename_context.word,
            format!("{directory}/{typed_suffix}").into_bytes()
        );
        assert!(filename_context.word_start > application_context.word_start);
        assert_eq!(application_context.line, input.as_bytes());
        assert_eq!(filename_context.line, input.as_bytes());
        assert_eq!(
            hooks.application_contexts[0].word,
            expected_application_word.into_bytes()
        );
        assert_eq!(hooks.lookup_words, [expected_path.as_bytes(); 2]);
    }
}

#[cfg(windows)]
#[test]
fn filename_directory_rewrite_dequotes_same_range_windows_filename_context() {
    struct Dequote<'a> {
        root: &'a str,
        calls: Vec<(CompletionWordScope, CompletionContext)>,
    }

    impl Hooks for Dequote<'_> {
        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            scope: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.calls.push((scope, context.clone()));
            (scope == CompletionWordScope::Application).then(|| b"application-only".to_vec())
        }

        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            _quote_character: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(word, br"dir\mat");
            None
        }

        fn rewrite_filename_directory(
            &mut self,
            directory: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(directory, b"dir\\");
            Some(self.root.as_bytes().to_vec())
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("match-file"), b"").unwrap();
    let mut hooks = Dequote {
        root: root.path().to_str().unwrap(),
        calls: Vec::new(),
    };
    let input = br"dir\mat";
    assert_eq!(
        complete_line(input, &mut hooks),
        ReadlineResult::Line(br"dir\match-file ".to_vec())
    );

    assert_eq!(hooks.calls.len(), 2);
    let (application_scope, application) = &hooks.calls[0];
    let (filename_scope, filename) = &hooks.calls[1];
    assert_eq!(*application_scope, CompletionWordScope::Application);
    assert_eq!(*filename_scope, CompletionWordScope::Filename);
    assert_eq!(
        (application.word_start, application.word_end),
        (0, input.len())
    );
    assert_eq!(application.word_start, filename.word_start);
    assert_eq!(application.word_end, filename.word_end);
    assert_eq!(application.word, b"dirmat");
    assert_eq!(filename.word, input);
}

#[test]
fn filename_directory_rewrite_preserves_spelling_and_discovered_kind() {
    struct RewriteDirectory {
        physical: Vec<u8>,
        lookups: Vec<Vec<u8>>,
        stat_paths: Vec<Vec<u8>>,
    }

    impl Hooks for RewriteDirectory {
        fn rewrite_filename_directory(
            &mut self,
            directory: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.lookups.push(directory.to_vec());
            Some(self.physical.clone())
        }

        fn rewrite_filename_stat_path(
            &mut self,
            path: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.stat_paths.push(path.to_vec());
            None
        }
    }

    let root = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let physical = root.path().join({
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(b"physical-\xff")
    });
    #[cfg(not(unix))]
    let physical = root.path().join("physical");
    std::fs::create_dir_all(physical.join("report-dir")).unwrap();

    let spellings = if cfg!(windows) {
        &["@virtual/", "@virtual\\"][..]
    } else {
        &["@virtual/"]
    };
    for typed_dir in spellings {
        let mut hooks = RewriteDirectory {
            physical: physical.as_os_str().as_encoded_bytes().to_vec(),
            lookups: Vec::new(),
            stat_paths: Vec::new(),
        };
        let word = format!("{typed_dir}report-d");
        let candidate = format!("{typed_dir}report-dir");
        // Single quotes keep a native Windows backslash a literal path
        // separator instead of a shell escape in this host-driven fixture.
        let input = format!("'{word}");
        let completion = if cfg!(windows) && candidate.contains('\\') {
            format!("'{candidate}'/")
        } else {
            format!("'{candidate}/")
        };
        assert_eq!(
            complete_line(input.as_bytes(), &mut hooks),
            ReadlineResult::Line(completion.into_bytes())
        );

        let keys = format!("{input}\x0f\r");
        let stats = "\nset mark-directories off\nset visible-stats on";
        let (_, listing) = run_filename_rewrite(
            keys.as_bytes(),
            &format!("possible-completions{stats}"),
            &mut hooks,
        );
        assert_eq!(listing, "report-dir/\r\n");
        let (_, exported) = run_filename_rewrite(
            keys.as_bytes(),
            &format!("export-completions{stats}"),
            &mut hooks,
        );
        assert_eq!(
            exported,
            format!("1\n{word}\n0:{}\n{candidate}/\n", input.len())
        );
        let lookup = if cfg!(windows) {
            typed_dir
        } else {
            &typed_dir[..typed_dir.len() - 1]
        };
        assert_eq!(hooks.lookups, [lookup.as_bytes(); 3]);
        assert!(!hooks.stat_paths.is_empty());
        assert!(
            hooks
                .stat_paths
                .iter()
                .all(|path| path == candidate.as_bytes())
        );
    }
}

#[test]
fn filename_directory_rewrite_changes_only_output_spelling() {
    struct DisplayDirectory {
        original: Vec<u8>,
        output: Vec<u8>,
        stat_paths: Vec<Vec<u8>>,
        stat_alternate: Option<Vec<u8>>,
    }

    impl Hooks for DisplayDirectory {
        fn rewrite_filename_display_directory(
            &mut self,
            directory: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(directory, self.original);
            Some(self.output.clone())
        }

        fn rewrite_filename_stat_path(
            &mut self,
            path: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.stat_paths.push(path.to_vec());
            self.stat_alternate.clone()
        }
    }

    let root = tempfile::tempdir().unwrap();
    let physical = root.path().join("physical dir");
    let missing = root.path().join("missing");
    std::fs::create_dir_all(physical.join("report-dir")).unwrap();
    std::fs::create_dir(physical.join("other-dir")).unwrap();
    assert!(!missing.exists());

    let separator = std::path::MAIN_SEPARATOR;
    let original = format!("{}{separator}", physical.display());
    let word = format!("{original}report-d");
    let input = format!("'{word}");
    let keys = format!("{input}\x0f\r");
    for output in [
        format!("{}{separator}", missing.display()).into_bytes(),
        Vec::new(),
        #[cfg(unix)]
        [
            root.path().as_os_str().as_encoded_bytes(),
            b"/missing-\xff/",
        ]
        .concat(),
    ] {
        let candidate = [output.as_slice(), b"report-dir"].concat();
        let removed_prefix = output.is_empty();
        let mut hooks = DisplayDirectory {
            original: original.as_bytes().to_vec(),
            output,
            stat_paths: Vec::new(),
            stat_alternate: None,
        };
        let run = |command, hooks: &mut DisplayDirectory| {
            let (accepted, text) = run_filename_rewrite(
                keys.as_bytes(),
                &format!("{command}\nset mark-directories off\nset visible-stats on"),
                hooks,
            );
            assert_eq!(accepted, ReadlineResult::Line(input.as_bytes().to_vec()));
            text
        };
        assert_eq!(run("possible-completions", &mut hooks), "report-dir/\r\n");
        let exported = |suffix| {
            // MemoryTerminal renders raw output bytes lossily; the hook sees them intact.
            let spelling = String::from_utf8_lossy(&candidate);
            format!("1\n{word}\n0:{}\n{spelling}{suffix}\n", input.len())
        };
        assert_eq!(run("export-completions", &mut hooks), exported("/"));
        assert_eq!(hooks.stat_paths, [candidate.as_slice(); 2]);

        // Overriding classification must not substitute the alternate spelling.
        hooks.stat_alternate = Some(missing.as_os_str().as_encoded_bytes().to_vec());
        assert_eq!(run("export-completions", &mut hooks), exported(""));

        if removed_prefix {
            hooks.stat_alternate = None;
            assert_eq!(
                completion_line(input.as_bytes(), "menu-complete", &mut hooks),
                ReadlineResult::Line(b"'report-dir/".to_vec())
            );
        }
    }
}

#[test]
fn filename_directory_rewrite_respects_builtin_fallback() {
    #[derive(Default)]
    struct RewriteDirectory {
        alternate: Option<Vec<u8>>,
        display: Option<Vec<u8>>,
        displays: usize,
        response: Option<CompletionResponse>,
        lookups: usize,
        prefixes: usize,
    }

    impl Hooks for RewriteDirectory {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.response.clone()
        }

        fn rewrite_filename_directory(
            &mut self,
            _: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.lookups += 1;
            self.alternate.clone()
        }

        fn rewrite_filename_display_directory(
            &mut self,
            _: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.displays += 1;
            self.display.clone()
        }

        fn rewrite_filename_prefix(
            &mut self,
            _: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.prefixes += 1;
            None
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("report-dir")).unwrap();
    let dir = root.path().to_str().unwrap().replace('\\', "/");
    let word = format!("{dir}/report-d");
    let keys = format!("'{word}\x0f\r");
    let export = |hooks: &mut RewriteDirectory| {
        run_filename_rewrite(keys.as_bytes(), "export-completions", hooks).1
    };
    let (_, default) = run_filename_rewrite(keys.as_bytes(), "export-completions", &mut ());
    assert!(
        default.ends_with(&format!("\n{dir}/report-dir/\n")),
        "{default:?}"
    );

    let mut hooks = RewriteDirectory {
        response: Some(CompletionResponse {
            options: CompletionOptions {
                dirnames: true,
                ..Default::default()
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(export(&mut hooks), default);
    assert_eq!(hooks.displays, 1);
    assert_eq!((hooks.lookups, hooks.prefixes), (1, 1));

    hooks.alternate = Some(
        root.path()
            .join("missing")
            .as_os_str()
            .as_encoded_bytes()
            .to_vec(),
    );
    assert!(export(&mut hooks).starts_with("0\n"));
    assert_eq!((hooks.lookups, hooks.prefixes, hooks.displays), (2, 1, 2));

    hooks.alternate = None;
    let displayed = format!("{dir}/missing/");
    hooks.display = Some(displayed.as_bytes().to_vec());
    std::fs::write(root.path().join("report-data"), b"").unwrap();
    let output = export(&mut hooks);
    assert!(output.starts_with("1\n"), "{output:?}");
    assert!(
        output.ends_with(&format!("\n{displayed}report-dir/\n")),
        "{output:?}"
    );
    assert_eq!((hooks.lookups, hooks.prefixes, hooks.displays), (3, 2, 3));

    hooks.response.as_mut().unwrap().candidates =
        vec![CompletionCandidate::plain(b"provided".to_vec())];
    assert!(export(&mut hooks).ends_with("\nprovided\n"));
    assert_eq!((hooks.lookups, hooks.prefixes, hooks.displays), (3, 2, 3));
}

#[cfg(unix)]
#[test]
fn filename_entry_rewrite_matches_and_inserts_aliases_with_original_metadata() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    struct Rewrite<'a>(&'a str);

    impl Hooks for Rewrite<'_> {
        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            _: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            let suffix = word.strip_prefix(b"@/")?;
            Some([self.0.as_bytes(), suffix].concat())
        }

        fn rewrite_filename_prefix(
            &mut self,
            prefix: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            (prefix == b"typed").then(|| b"alias-".to_vec())
        }

        fn rewrite_filename_entry(
            &mut self,
            name: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            let alias: &[u8] = match name {
                b".raw-\xff" => b"alias-run-\xfe",
                b"raw-dir" => b"alias-dir",
                b"raw-file" => b".alias-hidden",
                b"." => b"current",
                _ => return None,
            };
            Some(alias.to_vec())
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join(OsStr::from_bytes(b".raw-\xff"));
    std::fs::write(&executable, "").unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::create_dir(directory.path().join("raw-dir")).unwrap();
    std::fs::write(directory.path().join("raw-file"), "").unwrap();
    let parent = format!("{}/", directory.path().display());
    let mut hooks = Rewrite(&parent);

    // Both typed-side rewrites compose with entry rewriting. Export retains
    // the typed directory spelling and the original file metadata.
    let export = "export-completions\nset match-hidden-files off\nset visible-stats on";
    let (_, listing) = run_filename_rewrite(b"@/typed\x0f\r", export, &mut hooks);
    assert_eq!(
        listing,
        "3\n@/typed\n0:7\n@/alias-\n@/alias-dir\n@/alias-run-�\n"
    );

    // Hidden-file policy sees the rewritten names even with an empty prefix.
    let keys = format!("{parent}\x0f\r");
    let (_, listing) = run_filename_rewrite(keys.as_bytes(), export, &mut hooks);
    assert_eq!(
        listing,
        format!(
            "4\n{parent}\n0:{}\n{parent}\n{parent}alias-dir\n{parent}alias-run-�\n{parent}current\n",
            parent.len()
        )
    );
    let keys = format!("{parent}.alias\x0f\r");
    let (_, listing) = run_filename_rewrite(keys.as_bytes(), export, &mut hooks);
    assert!(
        listing.ends_with(&format!("{parent}.alias-hidden\n")),
        "{listing:?}"
    );

    let keys = format!("{parent}alias-d\x0f\r");
    let (_, listing) = run_filename_rewrite(
        keys.as_bytes(),
        "possible-filename-completions\nset colored-stats on\nset mark-directories on",
        &mut hooks,
    );
    assert!(
        listing.contains("malias-dir\x1b[0m") && !listing.contains("malias-dir\x1b[0m/"),
        "{listing:?}"
    );

    for (prefix, tail) in [
        (b"alias-d", b"alias-dir ".as_slice()),
        (b"alias-r", b"alias-run-\xfe "),
    ] {
        assert_eq!(
            complete_line(&[parent.as_bytes(), prefix].concat(), &mut hooks),
            ReadlineResult::Line([parent.as_bytes(), tail].concat())
        );
    }
}

fn assert_filename_collision(hooks: &mut impl Hooks, root: &std::path::Path, tail: &str) {
    let parent = root.to_str().unwrap().replace('\\', "/");
    let word = format!("{parent}/ali");
    let keys = format!("{word}\x0f\r");
    let suffix = if tail.ends_with('/') { "" } else { " " };
    assert_eq!(
        complete_line(word.as_bytes(), hooks),
        ReadlineResult::Line(format!("{parent}/{tail}{suffix}").into_bytes())
    );
    let (_, listing) = run_filename_rewrite(
        keys.as_bytes(),
        "possible-completions\nset mark-directories on",
        hooks,
    );
    assert_eq!(listing, format!("{tail}\r\n"));
    let (_, exported) = run_filename_rewrite(
        keys.as_bytes(),
        "export-completions\nset mark-directories on",
        hooks,
    );
    assert_eq!(
        exported,
        format!("1\n{word}\n0:{}\n{parent}/{tail}\n", word.len())
    );
}

#[test]
fn filename_entry_rewrite_collision_keeps_the_first_regular_file() {
    struct RewriteDot;
    impl Hooks for RewriteDot {
        fn rewrite_filename_entry(
            &mut self,
            name: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            (name == b".").then(|| b"alias".to_vec())
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("alias"), b"").unwrap();
    assert_filename_collision(&mut RewriteDot, root.path(), "alias");
}

#[test]
fn filename_entry_rewrite_collision_tracks_filtered_and_duplicate_rows() {
    #[derive(Default)]
    struct RewriteFile {
        preserve_duplicates: bool,
        remove_directory: bool,
        file_first: Option<bool>,
    }
    impl Hooks for RewriteFile {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                options: CompletionOptions {
                    default: true,
                    preserve_duplicates: self.preserve_duplicates,
                    ..Default::default()
                },
                ..Default::default()
            })
        }

        fn rewrite_filename_entry(
            &mut self,
            name: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            if matches!(name, b"alias" | b"raw-file") {
                self.file_first.get_or_insert(name == b"raw-file");
            }
            (name == b"raw-file").then(|| b"alias".to_vec())
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            // Put the unchanged directory first regardless of read_dir order.
            assert_eq!(candidates.len(), 2);
            if self.file_first.take().unwrap() {
                candidates.swap(0, 1);
            }
            if self.remove_directory {
                candidates.remove(0);
            }
            // Markers must come from metadata, not the generated display text.
            for row in candidates {
                row.set_display(None);
            }
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("alias")).unwrap();
    std::fs::write(root.path().join("raw-file"), b"").unwrap();
    let mut hooks = RewriteFile::default();
    assert_filename_collision(&mut hooks, root.path(), "alias/");
    hooks.remove_directory = true;
    assert_filename_collision(&mut hooks, root.path(), "alias/");

    hooks.remove_directory = false;
    hooks.preserve_duplicates = true;
    let parent = root.path().to_str().unwrap().replace('\\', "/");
    let word = format!("{parent}/ali");
    let alias = format!("{parent}/alias");
    let (_, exported) = run_filename_rewrite(
        format!("{word}\x0f\r").as_bytes(),
        "export-completions\nset mark-directories on",
        &mut hooks,
    );
    assert_eq!(
        exported,
        format!(
            "3\n{word}\n0:{}\n{alias}/\n{alias}/\n{alias}/\n",
            word.len()
        )
    );
    let (_, listing) = run_filename_rewrite(
        format!("{word}\x0f\r").as_bytes(),
        "possible-completions\nset mark-directories on",
        &mut hooks,
    );
    assert_eq!(listing, "alias/  alias/\r\n");
    let accepted = completion_line(
        format!("{word}\x0f").as_bytes(),
        "menu-complete",
        &mut hooks,
    );
    assert_eq!(
        accepted,
        ReadlineResult::Line(format!("{alias}/").into_bytes())
    );
}

#[test]
fn filename_entry_rewrite_hook_created_rows_fall_back_to_spelling_stats() {
    struct Hook {
        mode: u8,
        file_first: Option<bool>,
    }
    impl Hooks for Hook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                options: CompletionOptions {
                    default: true,
                    preserve_duplicates: true,
                    ..Default::default()
                },
                ..Default::default()
            })
        }

        fn rewrite_filename_entry(
            &mut self,
            name: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            if matches!(name, b"alias" | b"raw-file") {
                self.file_first.get_or_insert(name == b"raw-file");
            }
            (name == b"raw-file").then(|| b"alias".to_vec())
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            // Put the unchanged directory first regardless of read_dir order.
            assert_eq!(candidates.len(), 2);
            if self.file_first.take().unwrap() {
                candidates.swap(0, 1);
            }
            let alias_bytes = candidates[0].replacement.clone();
            match self.mode {
                // A fresh push with the same spelling must not inherit the
                // rewritten file's metadata.
                0 => candidates.push(CompletionCandidate::plain(alias_bytes)),
                // Removing the rewritten row frees its buffer; a new row with
                // the same bytes must still fall back even if the allocator
                // reuses the address. The spare capacity distinguishes them.
                1 => {
                    candidates.remove(1);
                    candidates.push(CompletionCandidate::plain(alias_bytes));
                }
                // Replacing the buffer with an identical spelling is a new
                // row, not a move, so it falls back to spelling stats.
                2 => candidates[1].set_replacement(alias_bytes),
                _ => unreachable!(),
            }
            // Markers must come from metadata, not the generated display text.
            for row in candidates {
                row.set_display(None);
            }
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("alias")).unwrap();
    std::fs::write(root.path().join("raw-file"), b"").unwrap();
    let parent = root.path().to_str().unwrap().replace('\\', "/");
    let word = format!("{parent}/ali");
    let alias = format!("{parent}/alias");
    for (mode, expected) in [
        (
            0,
            format!(
                "4\n{word}\n0:{}\n{alias}/\n{alias}/\n{alias}/\n{alias}/\n",
                word.len()
            ),
        ),
        (
            1,
            format!(
                "3\n{word}\n0:{}\n{alias}/\n{alias}/\n{alias}/\n",
                word.len()
            ),
        ),
        (
            2,
            format!(
                "3\n{word}\n0:{}\n{alias}/\n{alias}/\n{alias}/\n",
                word.len()
            ),
        ),
    ] {
        let mut hooks = Hook {
            mode,
            file_first: None,
        };
        let (_, exported) = run_filename_rewrite(
            format!("{word}\x0f\r").as_bytes(),
            "export-completions\nset mark-directories on",
            &mut hooks,
        );
        assert_eq!(exported, expected, "mode {mode}");
    }
}

#[derive(Default)]
struct FilenameLookupRewrite {
    application_word: Option<Vec<u8>>,
    rewritten_word: Option<Vec<u8>>,
    complete_response: Option<CompletionResponse>,
    default_response: Option<CompletionResponse>,
    seen: Vec<Vec<u8>>,
    seen_quote_characters: Vec<Option<char>>,
    context: Option<CompletionContext>,
}

impl Hooks for FilenameLookupRewrite {
    fn rewrite_completion_word(
        &mut self,
        _: &CompletionContext,
        _: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        self.application_word.clone()
    }

    fn complete(
        &mut self,
        request: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        self.context = Some(request.context);
        self.complete_response.clone()
    }

    fn default_complete(
        &mut self,
        _: &CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        self.default_response.clone()
    }

    fn rewrite_filename_lookup_word(
        &mut self,
        word: &[u8],
        quote_character: Option<char>,
        _: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        self.seen.push(word.to_vec());
        self.seen_quote_characters.push(quote_character);
        self.rewritten_word.clone()
    }
}

#[test]
fn filename_lookup_word_rewrite_preserves_source_and_quote_context() {
    let directory = tempfile::tempdir().unwrap();
    for name in ["real-one", "real-two"] {
        std::fs::write(directory.path().join(name), "").unwrap();
    }
    std::fs::create_dir(directory.path().join("real-folder")).unwrap();
    let lookup = directory
        .path()
        .join("real-")
        .to_string_lossy()
        .as_bytes()
        .to_vec();

    let mut hooks = FilenameLookupRewrite {
        application_word: Some(b"app:typed-name".to_vec()),
        rewritten_word: Some(lookup),
        ..Default::default()
    };
    let (accepted, listing) =
        run_filename_rewrite(b"'@/typed-name\x0f\r", "export-completions", &mut hooks);
    assert_eq!(accepted, ReadlineResult::Line(b"'@/typed-name".to_vec()));
    assert_eq!(hooks.seen, [b"@/typed-name".to_vec()]);
    assert_eq!(hooks.seen_quote_characters, [Some('\'')]);
    let context = hooks.context.expect("programmable completion context");
    assert_eq!(context.line, b"'@/typed-name");
    assert_eq!(context.word, b"app:typed-name");
    assert_eq!(context.word_start, 0);
    assert_eq!(context.word_end, 13);
    assert_eq!(context.quote_character, Some('\''));
    assert!(context.found_quote);
    assert_eq!(
        listing,
        "4\n@/typed-name\n0:13\n@/real-\n@/real-folder/\n@/real-one\n@/real-two\n"
    );

    let mut hooks = FilenameLookupRewrite {
        rewritten_word: Some(
            directory
                .path()
                .join("real-")
                .to_string_lossy()
                .as_bytes()
                .to_vec(),
        ),
        ..Default::default()
    };
    let (accepted, _) =
        run_filename_rewrite(b"\"@/typed-name\x0f\r", "export-completions", &mut hooks);
    assert_eq!(accepted, ReadlineResult::Line(b"\"@/typed-name".to_vec()));
    assert_eq!(hooks.seen_quote_characters, [Some('\"')]);

    let mut hooks = FilenameLookupRewrite {
        rewritten_word: Some(
            directory
                .path()
                .join("real-")
                .to_string_lossy()
                .as_bytes()
                .to_vec(),
        ),
        complete_response: Some(CompletionResponse {
            options: CompletionOptions {
                dirnames: true,
                ..Default::default()
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    let (accepted, listing) =
        run_filename_rewrite(b"@/typed-name\x0f\r", "export-completions", &mut hooks);
    assert_eq!(accepted, ReadlineResult::Line(b"@/typed-name".to_vec()));
    assert_eq!(hooks.seen, [b"@/typed-name".to_vec()]);
    assert_eq!(hooks.seen_quote_characters, [None]);
    assert!(listing.contains("@/real-folder/\n"));
    assert!(!listing.contains("@/real-one"));

    let default_directory = tempfile::tempdir().unwrap();
    for name in ["plain-one", "plain-two"] {
        std::fs::write(default_directory.path().join(name), "").unwrap();
    }
    let default_word = default_directory
        .path()
        .to_string_lossy()
        .replace('\\', "/");
    let default_word = format!("{default_word}/plain");
    let input = format!("'{default_word}\x0f\r");
    let mut hooks = FilenameLookupRewrite::default();
    let (accepted, listing) =
        run_filename_rewrite(input.as_bytes(), "export-completions", &mut hooks);
    assert_eq!(
        accepted,
        ReadlineResult::Line(input.as_bytes()[..input.len() - 2].to_vec())
    );
    assert_eq!(hooks.seen, [default_word.as_bytes().to_vec()]);
    assert!(listing.contains(&format!(
        "{default_word}-\n{default_word}-one\n{default_word}-two\n"
    )));

    let mut hooks = FilenameLookupRewrite {
        rewritten_word: Some(
            directory
                .path()
                .join("real-")
                .to_string_lossy()
                .as_bytes()
                .to_vec(),
        ),
        ..Default::default()
    };
    let (accepted, _) =
        run_filename_rewrite(b"@/typed-name\x0f\t\r", "export-completions", &mut hooks);
    assert_eq!(accepted, ReadlineResult::Line(b"@/real-".to_vec()));
    assert_eq!(
        hooks.seen,
        [b"@/typed-name".to_vec(), b"@/typed-name".to_vec()]
    );
}

#[cfg(unix)]
#[test]
fn rewritten_directory_alias_keeps_metadata_for_insertion_listing_and_export() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct AliasLookup {
        root: Vec<u8>,
        replacement: Option<Vec<u8>>,
    }

    impl Hooks for AliasLookup {
        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            _quote_character: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            let suffix = word.strip_prefix(b"@/")?;
            let mut path = self.root.clone();
            path.push(b'/');
            path.extend_from_slice(suffix);
            Some(path)
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            if let Some(replacement) = &self.replacement {
                for candidate in candidates {
                    candidate.set_replacement(replacement.clone());
                    candidate.set_display(None);
                }
            }
        }
    }

    fn run(
        input: &[u8],
        command: &str,
        variables: &str,
        hooks: &mut AliasLookup,
    ) -> (ReadlineResult, String) {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(input.to_vec())]);
        let config = Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        };
        let mut editor = Editor::new(config, terminal, History::new());
        editor
            .load_inputrc_str(&format!("{variables}\n\"\\C-o\": {command}"))
            .unwrap();
        let result = editor.read_line(Prompt::new("probe> "), hooks).unwrap();
        (result, editor.terminal().out.clone())
    }

    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("child"), "").unwrap();
    symlink(&folder, directory.path().join("link")).unwrap();
    let mut hooks = AliasLookup {
        root: directory.path().as_os_str().as_bytes().to_vec(),
        replacement: None,
    };

    let (accepted, _) = run(
        b"@/fol\x0f\x0f\r",
        "complete",
        "set mark-directories on",
        &mut hooks,
    );
    assert_eq!(accepted, ReadlineResult::Line(b"@/folder/child ".to_vec()));

    for (mark_symlinked, expected) in [("on", b"@/link/".as_slice()), ("off", b"@/link")] {
        let (accepted, _) = run(
            b"@/li\x0f\r",
            "complete",
            &format!("set mark-directories on\nset mark-symlinked-directories {mark_symlinked}"),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(expected.to_vec()));
    }

    for command in ["possible-completions", "export-completions"] {
        let (accepted, output) = run(
            b"@/fol\x0f\r",
            command,
            "set mark-directories off\nset visible-stats on",
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"@/fol".to_vec()));
        assert!(output.contains("folder/"), "{command}: {output:?}");
    }

    let executable = directory.path().join("filtered-executable");
    std::fs::write(&executable, "").unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    hooks.replacement = Some(executable.as_os_str().as_bytes().to_vec());
    let (_, output) = run(
        b"@/fol\x0f\r",
        "export-completions",
        "set mark-directories off\nset visible-stats on",
        &mut hooks,
    );
    assert!(output.contains("filtered-executable*"), "{output:?}");
}

#[test]
fn filename_lookup_edits_stop_matching_and_export() {
    struct Provider(Option<CompletionOptions>);
    impl Hooks for Provider {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0.take().map(|options| CompletionResponse {
                options,
                ..Default::default()
            })
        }
        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            _: Option<char>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(word, b"mat");
            assert_eq!(editor.snapshot().line, b"mat");
            editor.insert_text(b"ch");
            Some(b"stale".to_vec())
        }
        fn rewrite_filename_directory(
            &mut self,
            _: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            panic!("stale filesystem lookup")
        }
        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            _: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            panic!("stale filter")
        }
    }
    for (command, options) in [
        ("complete-filename", None),
        ("glob-complete-word", None),
        (
            "export-completions",
            Some(CompletionOptions {
                dirnames: true,
                ..Default::default()
            }),
        ),
        (
            "complete",
            Some(CompletionOptions {
                plusdirs: true,
                ..Default::default()
            }),
        ),
    ] {
        assert_eq!(
            completion_line(b"mat", command, &mut Provider(options)),
            ReadlineResult::Line(b"match".to_vec()),
            "{command}"
        );
    }
}

#[test]
fn filename_lookup_configuration_applies_before_matching_even_for_glob_fallback() {
    struct Provider {
        path: Vec<u8>,
        declined: bool,
    }
    impl Hooks for Provider {
        fn dequote_completion_word(
            &mut self,
            _: &CompletionContext,
            _: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            Some(b"semantic".to_vec())
        }
        fn glob_expand(
            &mut self,
            pattern: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            assert_eq!(pattern, b"alias/ma");
            self.declined = true;
            None
        }
        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            quote: Option<char>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            if self.declined {
                assert_eq!(word, b"alias/ma");
                assert_eq!(quote, None);
            } else {
                assert_eq!(word, b"semantic");
                assert_eq!(quote, Some('"'));
            }
            editor.ring_bell();
            editor
                .bind_api()
                .apply_line("set completion-ignore-case on")
                .unwrap();
            Some(self.path.clone())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Match"), "").unwrap();
    for command in ["complete", "glob-complete-word"] {
        let mut hooks = Provider {
            path: dir.path().join("ma").to_string_lossy().as_bytes().to_vec(),
            declined: false,
        };
        assert_eq!(
            completion_line(b"\"alias/ma", command, &mut hooks),
            ReadlineResult::Line(b"\"alias/Match\" ".to_vec()),
            "{command}"
        );
        assert_eq!(hooks.declined, command == "glob-complete-word");
    }
}

#[test]
fn filename_lookup_word_rewrite_runs_only_for_builtin_fallbacks() {
    let app_candidate = CompletionCandidate::plain(b"from-app".to_vec());
    for (complete_response, default_response) in [
        (
            Some(CompletionResponse {
                candidates: vec![app_candidate.clone()],
                ..Default::default()
            }),
            None,
        ),
        (
            Some(CompletionResponse {
                options: CompletionOptions {
                    bashdefault: true,
                    ..Default::default()
                },
                ..Default::default()
            }),
            Some(CompletionResponse {
                candidates: vec![app_candidate.clone()],
                ..Default::default()
            }),
        ),
        (
            Some(CompletionResponse {
                candidates: vec![app_candidate],
                options: CompletionOptions {
                    plusdirs: true,
                    ..Default::default()
                },
                ..Default::default()
            }),
            None,
        ),
    ] {
        let mut hooks = FilenameLookupRewrite {
            rewritten_word: Some(b"rewritten".to_vec()),
            complete_response,
            default_response,
            ..Default::default()
        };
        run_filename_rewrite(b"typed-name\x0f\r", "export-completions", &mut hooks);
        assert!(
            hooks.seen.is_empty(),
            "application candidates must not be rewritten"
        );
    }

    let mut hooks = FilenameLookupRewrite {
        rewritten_word: Some(b"rewritten".to_vec()),
        ..Default::default()
    };
    run_filename_rewrite(b"typed-name\x0f\r", "export-completions", &mut hooks);
    assert_eq!(hooks.seen, [b"typed-name".to_vec()]);
}
