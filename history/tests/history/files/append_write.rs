use super::super::*;

#[test]
fn reads_writes_appends_and_truncates_history_files() {
    let (dir, path) = tmp_history_path();

    let mut h = History::new();
    h.push("one");
    h.push("two");
    h.write_file(&path).unwrap();

    let mut loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["one", "two"]
    );

    loaded.push("three");
    loaded.append_new_to_file(&path).unwrap();
    History::truncate_file(&path, 2).unwrap();

    let truncated = History::read_file(&path).unwrap();
    assert_eq!(
        truncated
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["two", "three"]
    );

    let appended_last = dir.path().join("append-last");
    loaded.append_last_to_file(&appended_last, 2).unwrap();
    assert_eq!(fs::read_to_string(appended_last).unwrap(), "two\nthree\n");
}

#[test]
fn append_new_without_pending_entries_does_not_create_a_file() {
    let (_dir, path) = tmp_history_path();

    History::new().append_new_to_file(&path).unwrap();

    assert!(!path.exists());
}

#[test]
fn append_new_keeps_pending_entries_after_range_import() {
    let (_dir, path) = tmp_history_path();
    fs::write(&path, "initial\n").unwrap();

    let mut local = History::read_file(&path).unwrap();
    local.push("local");

    let mut peer = History::new();
    peer.push("peer");
    peer.append_file(&path, 0).unwrap();
    local.load_file_range(&path, 1, None, None).unwrap();
    local.push("after-import");

    assert_eq!(
        local
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["initial", "local", "peer", "after-import"]
    );
    local.append_new_to_file(&path).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "initial\npeer\nlocal\nafter-import\n"
    );

    local.append_new_to_file(&path).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "initial\npeer\nlocal\nafter-import\n"
    );
}

#[test]
fn append_new_excludes_joined_imports_across_edits_and_reverts() {
    let (_dir, path) = tmp_history_path();
    for (edit, revert, expected) in [
        (None, false, "local"),
        (Some("edited\npeer"), false, "edited"),
        (Some("local\npeer EDIT"), true, "local"),
    ] {
        fs::write(&path, "initial\npeer\n").unwrap();
        let mut local = History::new();
        local.push("local");
        local
            .load_file_range_with_multiline(&path, 1, None, None, HistoryMultiline::Joined)
            .unwrap();
        let original = local.get(0).unwrap().line_bytes.clone();
        assert_eq!(original, b"local\npeer");
        if let Some(line) = edit {
            assert!(local.set_line_bytes(0, line.as_bytes().to_vec()));
            if revert {
                assert!(local.restore_line_and_undo(0, original, vec![], false));
            }
        }
        local.append_new_to_file(&path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("initial\npeer\n{expected}\n")
        );
    }
}

#[test]
fn append_new_after_stifling_writes_only_retained_local_entries() {
    let (_dir, path) = tmp_history_path();
    fs::write(&path, "initial\n").unwrap();

    let mut history = History::read_file(&path).unwrap();
    history.stifle(2);
    history.push("evicted");
    history.push("kept");
    history.push("last");
    history.append_new_to_file(&path).unwrap();

    assert_eq!(fs::read_to_string(&path).unwrap(), "initial\nkept\nlast\n");
}

#[test]
fn append_new_writes_current_bytes_for_an_edited_pending_entry() {
    let (_dir, path) = tmp_history_path();
    fs::write(&path, "initial\n").unwrap();

    let mut history = History::read_file(&path).unwrap();
    history.push("local");
    assert!(history.set_line_bytes(1, b"edited".to_vec()));
    history.append_new_to_file(&path).unwrap();

    assert_eq!(fs::read_to_string(&path).unwrap(), "initial\nedited\n");
}

#[cfg(any(unix, windows))]
#[test]
fn concurrent_history_appends_keep_whole_batches_intact() {
    use std::sync::Barrier;
    use std::thread;

    const WRITERS: usize = 4;
    const RECORDS: usize = 256;
    let dir = tempfile::tempdir().unwrap();
    for timestamps in [false, true] {
        let path = dir
            .path()
            .join(if timestamps { "timestamped" } else { "plain" });
        let start = Barrier::new(WRITERS);
        let expected = thread::scope(|scope| {
            let mut expected = Vec::new();
            for writer in 0..WRITERS {
                let (history, batch) = history_append_batch(writer, RECORDS, timestamps);
                expected.push(batch);
                let (start, path) = (&start, &path);
                scope.spawn(move || {
                    start.wait();
                    history
                        .append_file_with_options(path, 0, append_options(timestamps))
                        .unwrap();
                });
            }
            expected
        });
        assert_whole_history_batches(&path, expected, timestamps);
    }
}

#[cfg(any(unix, windows))]
#[test]
fn concurrent_history_appends_keep_whole_batches_intact_across_processes() {
    use std::env;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    const TEST: &str = "files::append_write::concurrent_history_appends_keep_whole_batches_intact_across_processes";
    const CHILD_DIR: &str = "SUSHLINE_TEST_APPEND_CHILD_DIR";
    const WRITERS: usize = 4;
    const RECORDS: usize = 2048;
    const TIMEOUT: Duration = Duration::from_secs(15);

    // Reap every spawned child, including on timeout, failed spawn, or assertion failure.
    struct AppendChild(Child);
    impl Drop for AppendChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn wait_until(
        deadline: Instant,
        what: impl std::fmt::Display,
        mut ready: impl FnMut() -> bool,
    ) {
        while !ready() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    // Re-enter only this test in each subprocess; signal readiness after building the batch.
    if let Some(dir) = env::var_os(CHILD_DIR) {
        let dir = PathBuf::from(dir);
        let writer = env::var("SUSHLINE_TEST_APPEND_WRITER")
            .unwrap()
            .parse()
            .unwrap();
        let timestamps = env::var("SUSHLINE_TEST_APPEND_TIMESTAMPS").unwrap() == "1";
        let (history, _) = history_append_batch(writer, RECORDS, timestamps);
        let release = dir.join("release");
        fs::write(dir.join(format!("ready-{writer}")), []).unwrap();
        wait_until(Instant::now() + TIMEOUT, "append release", || {
            release.try_exists().unwrap()
        });
        history
            .append_file_with_options(dir.join("history"), 0, append_options(timestamps))
            .unwrap();
        return;
    }

    let exe = env::current_exe().unwrap();
    for timestamps in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let mut children: Vec<_> = (0..WRITERS)
            .map(|writer| {
                AppendChild(
                    Command::new(&exe)
                        .args(["--exact", TEST, "--nocapture"])
                        .env(CHILD_DIR, path)
                        .env("SUSHLINE_TEST_APPEND_WRITER", writer.to_string())
                        .env(
                            "SUSHLINE_TEST_APPEND_TIMESTAMPS",
                            if timestamps { "1" } else { "0" },
                        )
                        .stdout(Stdio::null())
                        .spawn()
                        .unwrap(),
                )
            })
            .collect();
        let ready_deadline = Instant::now() + TIMEOUT;
        for (writer, child) in children.iter_mut().enumerate() {
            let ready = path.join(format!("ready-{writer}"));
            wait_until(
                ready_deadline,
                format_args!("writer {writer} readiness"),
                || {
                    assert!(
                        child.0.try_wait().unwrap().is_none(),
                        "writer {writer} exited before release"
                    );
                    ready.try_exists().unwrap()
                },
            );
        }
        fs::write(path.join("release"), []).unwrap();

        let exit_deadline = Instant::now() + TIMEOUT;
        for (writer, child) in children.iter_mut().enumerate() {
            wait_until(exit_deadline, format_args!("writer {writer} exit"), || {
                let Some(status) = child.0.try_wait().unwrap() else {
                    return false;
                };
                assert!(status.success(), "writer {writer} failed: {status}");
                true
            });
        }
        let expected = (0..WRITERS)
            .map(|writer| history_append_batch(writer, RECORDS, timestamps).1)
            .collect();
        assert_whole_history_batches(&path.join("history"), expected, timestamps);
    }
}

#[test]
fn truncate_file_preserves_noop_bytes_and_truncates_when_needed() {
    let (dir, path) = tmp_history_path();
    let cases: &[(&[u8], usize, &[u8])] = &[
        (b"", 0, b""),
        (b"unterminated", 0, b""),
        (b"unterminated", 1, b"unterminated"),
        (b"unterminated", usize::MAX, b"unterminated"),
        (b"A\nB\nC", usize::MAX, b"A\nB\nC"),
        (b"A\n\nB\n", 10, b"A\n\nB\n"),
        (b"A\n\nB\n", 1, b"B\n"),
        (b"A\nB", 10, b"A\nB"),
        (b"A\nB", 1, b"A\nB"),
        (b"A\nB", 0, b""),
        (b"A\nB\nC", 1, b"B\nC"),
        (b"A\nB\nC", 2, b"A\nB\nC"),
    ];

    for &(input, max_len, expected) in cases {
        fs::write(&path, input).unwrap();
        History::truncate_file(&path, max_len).unwrap();
        let output = fs::read(&path).unwrap();
        assert_eq!(
            output.as_slice(),
            expected,
            "fixture {input:?}, max_len {max_len}"
        );
    }
}

#[test]
fn truncate_file_streams_across_buffers_with_exact_suffixes() {
    let (dir, path) = tmp_history_path();
    let scan_buffer = 64 * 1024;
    let mut tail = vec![0xff; 40_000];
    tail.extend_from_slice(b"\0unterminated\r");
    tail.resize(scan_buffer - 1, 0x80);
    let mut boundary_input = b"discarded\nline one\nline two\npayload\r\n".to_vec();
    boundary_input.extend_from_slice(&tail);
    // The reverse scan's final chunk starts at the LF; its CR is the last
    // byte of the preceding chunk. Varying the prefix would not move this
    // boundary because the scan is anchored at EOF.
    let boundary = boundary_input.len() - scan_buffer;
    assert_eq!(&boundary_input[boundary - 1..boundary + 1], b"\r\n");
    let inputs = vec![vec![b'\n'; 20_000], vec![0xff; 40_000], boundary_input];
    for input in inputs {
        let lf_count = input.iter().filter(|&&byte| byte == b'\n').count();
        for limit in [0, 1, 2, 3, lf_count, lf_count + 1, usize::MAX] {
            // The original in-memory definition is the oracle, independent
            // of scan buffer sizes or the length of the unterminated tail.
            let start = if limit == 0 {
                input.len()
            } else if lf_count <= limit {
                0
            } else {
                input
                    .iter()
                    .enumerate()
                    .filter(|&(_, byte)| *byte == b'\n')
                    .nth(lf_count - limit - 1)
                    .unwrap()
                    .0
                    + 1
            };
            fs::write(&path, &input).unwrap();
            History::truncate_file(&path, limit).unwrap();
            assert_eq!(fs::read(&path).unwrap(), input[start..], "limit {limit}");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }
}

#[test]
fn truncate_file_scans_back_across_multiple_buffers_with_unterminated_tail() {
    let (dir, path) = tmp_history_path();
    let scan_buffer = 64 * 1024;
    let prefix = b"discarded\n";
    let tail = b"unterminated";
    let retained_len = 2 * scan_buffer;
    let retained_line_len = retained_len - tail.len() - 1;
    let mut input = Vec::with_capacity(prefix.len() + retained_len);
    input.extend_from_slice(prefix);
    input.extend(vec![b'r'; retained_line_len]);
    input.push(b'\n');
    input.extend_from_slice(tail);

    assert_eq!(input.len(), prefix.len() + retained_len);
    // The discarded LF is one byte before the suffix start; the retained
    // suffix spans two reverse-read chunks and ends in an unfinished tail.
    assert_eq!(input.len() - 2 * scan_buffer, prefix.len());
    fs::write(&path, &input).unwrap();
    History::truncate_file(&path, 1).unwrap();
    assert_eq!(fs::read(&path).unwrap(), &input[prefix.len()..]);
}

#[test]
fn truncate_crlf_history_preserves_measured_gnu_bytes() {
    // Truncation is raw-byte based, unlike CRLF-normalizing history imports.
    let cases: &[(&[u8], &[&[u8]])] = &[
        (
            b"A0\r\nA1\r\nB0\r\n",
            &[b"", b"B0\r\n", b"A1\r\nB0\r\n", b"A0\r\nA1\r\nB0\r\n"],
        ),
        (
            b"#1700000000\r\nA0\r\nA1\r\n#1700000001\r\nB0\r\nB1\r\n",
            &[
                b"",
                b"B1\r\n",
                b"B0\r\nB1\r\n",
                b"#1700000001\r\nB0\r\nB1\r\n",
                b"A1\r\n#1700000001\r\nB0\r\nB1\r\n",
                b"A0\r\nA1\r\n#1700000001\r\nB0\r\nB1\r\n",
                b"#1700000000\r\nA0\r\nA1\r\n#1700000001\r\nB0\r\nB1\r\n",
            ],
        ),
    ];
    let (dir, path) = tmp_history_path();
    for &(input, expected_by_limit) in cases {
        for (limit, &expected) in expected_by_limit.iter().enumerate() {
            fs::write(&path, input).unwrap();
            History::truncate_file(&path, limit).unwrap();
            assert_eq!(
                fs::read(&path).unwrap(),
                expected,
                "fixture {input:?}, limit {limit}"
            );
        }
    }
}

#[test]
fn appends_to_unterminated_history_file_tails() {
    // GNU History 8.3 append_history counts the last N entries; these APIs
    // select the same suffix by its starting index.
    type Fixture = (&'static [u8], bool, [&'static [u8]; 3]);
    let fixtures: &[Fixture] = &[
        (
            b"old-tail",
            false,
            [b"old-tail", b"old-tailnew2\n", b"old-tailnew1\nnew2\n"],
        ),
        (
            b"#1700000000\nold-tail",
            true,
            [
                b"#1700000000\nold-tail",
                b"#1700000000\nold-tail#1700000002\nnew2\n",
                b"#1700000000\nold-tail#1700000001\nnew1\n#1700000002\nnew2\n",
            ],
        ),
    ];
    let (dir, path) = tmp_history_path();
    let mut history = History::new();
    history.push("new1");
    history.add_time("#1700000001");
    history.push("new2");
    history.add_time("#1700000002");
    for &(source, timestamps, expected) in fixtures {
        for (count, bytes) in expected.iter().enumerate() {
            fs::write(&path, source).unwrap();
            if timestamps {
                history
                    .append_file_with_options(&path, 2 - count, append_options(true))
                    .unwrap();
            } else {
                history.append_file(&path, 2 - count).unwrap();
            }
            assert_eq!(
                fs::read(&path).unwrap(),
                *bytes,
                "timestamps={timestamps} count={count}"
            );
        }
    }

    // A count larger than the available entries selects them all and does not
    // separate the first appended line from the unterminated tail.
    fs::write(&path, b"old-tail").unwrap();
    let mut oversized = History::new();
    oversized.push("new1");
    oversized.push("new2");
    oversized.append_last_to_file(&path, 3).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"old-tailnew1\nnew2\n");
}

#[test]
fn failed_full_write_cleans_up_sibling_tmp() {
    let (dir, path) = tmp_history_path();
    fs::create_dir(&path).unwrap();

    let mut h = History::new();
    h.push("one");
    assert!(h.write_file(&path).is_err());
    assert!(
        !dir.path().join("history.tmp").exists(),
        "failed write must not leak sibling tmp"
    );
    assert!(
        fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .all(|entry| {
                !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("history.tmp.")
            }),
        "failed write must not leak unique sibling tmp"
    );
}

#[test]
fn append_file_missing_path_policy_with_or_without_entries() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::new();
    history.push("alpha");
    assert!(HistoryAppendOptions::default().create_missing);
    let options = HistoryAppendOptions {
        create_missing: false,
        sync_data: false,
        ..Default::default()
    };
    for (from, expected) in [(0, &b"alpha\n"[..]), (1, &b""[..])] {
        let path = dir.path().join(format!("history-{from}"));
        // These selections correspond to GNU's pinned count-1/count-0 cases.
        let error = history
            .append_file_with_options(&path, from, options)
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!path.exists());
        let error = history
            .append_file_with_options(&path, from, append_options_with(options, true))
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!path.exists());
        let error = history
            .append_last_to_file_with_options(&path, 1 - from, options)
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!path.exists());

        history.append_file(&path, from).unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected);
        history
            .append_file_with_options(&path, from, options)
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected.repeat(2));
    }
}

#[test]
fn append_file_sync_data_option_defaults_off_and_writes_through() {
    assert!(!HistoryAppendOptions::default().sync_data);
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::new();
    history.push("alpha");
    history.push("beta");
    let default_path = dir.path().join("default");
    history.append_file(&default_path, 0).unwrap();
    assert_eq!(fs::read(&default_path).unwrap(), b"alpha\nbeta\n");
    let synced_path = dir.path().join("synced");
    let options = HistoryAppendOptions {
        create_missing: true,
        sync_data: true,
        ..Default::default()
    };
    history
        .append_file_with_options(&synced_path, 0, options)
        .unwrap();
    assert_eq!(fs::read(&synced_path).unwrap(), b"alpha\nbeta\n");
    history
        .append_file_with_options(&synced_path, 1, append_options_with(options, false))
        .unwrap();
    assert_eq!(fs::read(&synced_path).unwrap(), b"alpha\nbeta\nbeta\n");
}

#[test]
fn append_new_missing_path_failure_preserves_pending_entries_and_timestamp_selection() {
    let (dir, path) = tmp_history_path();
    let options = HistoryAppendOptions {
        create_missing: false,
        sync_data: false,
        ..Default::default()
    };
    let mut history = History::new();
    history.push("alpha");
    history.add_time("#123");
    for write_timestamps in [false, true] {
        let error = history
            .append_new_to_file_with_options(&path, append_options_with(options, write_timestamps))
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!path.exists());
    }
    let error = history
        .append_new_to_file_with_options(&path, options)
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(!path.exists());
    fs::write(&path, b"old\n").unwrap();
    history
        .append_new_to_file_with_options(&path, append_options_with(options, true))
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"old\n#123\nalpha\n");
    history
        .append_new_to_file_with_options(&path, options)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"old\n#123\nalpha\n");
    history.push("beta");
    history
        .append_new_to_file_with_options(&path, options)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"old\n#123\nalpha\nbeta\n");
}

#[test]
#[cfg(unix)]
fn append_file_options_preserve_existing_wider_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::new();
    history.push("new");
    for (name, options) in [
        ("default", HistoryAppendOptions::default()),
        (
            "existing-only",
            HistoryAppendOptions {
                create_missing: false,
                sync_data: false,
                ..Default::default()
            },
        ),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, b"old\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        history.append_file_with_options(&path, 0, options).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"old\nnew\n");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o644
        );
    }
}

#[test]
#[cfg(unix)]
fn append_file_follows_relative_symlink_to_existing_target() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("history-target");
    let link = dir.path().join("history-link");
    fs::write(&target, b"old\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    symlink("history-target", &link).unwrap();

    let mut history = History::new();
    history.push("new");
    history.append_file(&link, 0).unwrap();

    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_link(&link).unwrap(),
        std::path::Path::new("history-target")
    );
    assert_eq!(fs::read(&target).unwrap(), b"old\nnew\n");
    assert_eq!(fs::read(&link).unwrap(), b"old\nnew\n");
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o644
    );
}

#[test]
#[cfg(unix)]
fn history_file_writes_use_owner_only_mode() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;

    // A missing destination is created owner-only by full write and append.
    let (dir, path) = tmp_history_path();
    let mut h = History::new();
    h.push("two");
    h.write_file(&path).unwrap();
    assert_eq!(mode(&path), 0o600);
    assert_eq!(fs::read_to_string(&path).unwrap(), "two\n");
    let append_only = dir.path().join("append-only");
    let mut a = History::new();
    a.push("appended secret");
    a.append_file(&append_only, 0).unwrap();
    // Compare against the same creation mode under the caller's umask.
    use std::os::unix::fs::OpenOptionsExt;
    let control = dir.path().join("control");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&control)
        .unwrap();
    assert_eq!(mode(&append_only), mode(&control));
    assert!(
        fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .all(|entry| {
                !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("history.tmp.")
            }),
        "successful write must not leak sibling tmp"
    );

    // An existing owner-only mode stays owner-only through write and truncate.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let mut rewritten = History::new();
    rewritten.push("two");
    rewritten.write_file(&path).unwrap();
    assert_eq!(mode(&path), 0o600);
    assert_eq!(fs::read_to_string(&path).unwrap(), "two\n");
    History::truncate_file(&path, 1).unwrap();
    assert_eq!(mode(&path), 0o600);

    // A wider pre-existing mode is reset to owner-only by a rewrite.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    rewritten.write_file(&path).unwrap();
    assert_eq!(
        mode(&path),
        0o600,
        "full write resets wider pre-existing mode to owner-only 0600 (pinned GNU 8.3 fixture)"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "two\n");

    // Truncation keeps the mode for a no-op and rewrites owner-only.
    for (limit, expected, expected_mode) in [(2, &b"A\nB\n"[..], 0o644), (1, &b"B\n"[..], 0o600)] {
        fs::write(&path, b"A\nB\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        History::truncate_file(&path, limit).unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert_eq!(mode(&path), expected_mode);
    }
}

#[test]
fn load_file_limits_entries_and_append_new_skips_imported_entries() {
    let (dir, path) = tmp_history_path();

    let mut initial = History::new();
    initial.push("one");
    initial.push("two");
    initial.push("three");
    initial.write_file(&path).unwrap();

    let mut loaded = History::new();
    loaded.load_file(&path, Some(2)).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["two", "three"]
    );

    loaded.push("four");
    loaded.append_new_to_file(&path).unwrap();
    let appended = History::read_file(&path).unwrap();
    assert_eq!(
        appended
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["one", "two", "three", "four"]
    );
}

#[test]
fn history_files_write_readline_compatible_raw_multiline_entries() {
    let (dir, path) = tmp_history_path();
    let mut h = History::new();
    h.push("printf 'one\ntwo'");
    h.write_file(&path).unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"printf 'one\ntwo'\n");
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["printf 'one", "two'"]
    );
}

#[test]
fn plain_save_and_load_round_trip_follows_write_timestamps() {
    // Table over the History policy. Pinned GNU semantics: with the policy on,
    // a plain save or append emits the stored timestamp records and a later
    // default load keeps timestamp-delimited multiline grouping (s2). With it
    // off, the file is plain and the load splits per physical line (s3).
    // Per-call `Some(...)` overrides are covered by the explicit-options tests.
    let (dir, path) = tmp_history_path();
    for (name, setting) in [("on", true), ("off", false)] {
        fs::write(&path, b"#123\none\ntwo\n#456\nthree\n").unwrap();
        let mut history = History::new();
        history.set_write_timestamps(setting);
        history.load_file(&path, None).unwrap();

        let saved = dir.path().join(format!("{name}-saved"));
        let appended = dir.path().join(format!("{name}-appended"));
        history.write_file(&saved).unwrap();
        history.append_file(&appended, 0).unwrap();
        let expected: &[u8] = if setting {
            b"#123\none\ntwo\n#456\nthree\n"
        } else {
            b"one\ntwo\nthree\n"
        };
        assert_eq!(fs::read(&saved).unwrap(), expected, "{name}: write");
        assert_eq!(fs::read(&appended).unwrap(), expected, "{name}: append");

        let mut reloaded = History::new();
        reloaded.set_write_timestamps(setting);
        reloaded.load_file(&saved, None).unwrap();
        let lines: Vec<Vec<u8>> = reloaded
            .entries()
            .iter()
            .map(|entry| entry.line_bytes.clone())
            .collect();
        let expected_lines: Vec<Vec<u8>> = if setting {
            vec![b"one\ntwo".to_vec(), b"three".to_vec()]
        } else {
            vec![b"one".to_vec(), b"two".to_vec(), b"three".to_vec()]
        };
        assert_eq!(lines, expected_lines, "{name}: reload");
        assert_eq!(
            reloaded.multiline_entries(),
            if setting { 1 } else { 0 },
            "{name}: counter"
        );
        if setting {
            assert_eq!(
                reloaded.entries()[0].timestamp.as_deref(),
                Some(b"#123" as &[u8]),
                "{name}: first stamp"
            );
            assert_eq!(
                reloaded.entries()[1].timestamp.as_deref(),
                Some(b"#456" as &[u8]),
                "{name}: second stamp"
            );
        } else {
            assert!(
                reloaded
                    .entries()
                    .iter()
                    .all(|entry| entry.timestamp.is_none()),
                "{name}: stamps stripped"
            );
        }
    }
}

#[test]
fn custom_marker_timestamp_records_survive_enabled_writes() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("history");
    let output = dir.path().join("written");
    let options = HistoryReadOptions {
        timestamp_marker: Some(b'!'),
        ..Default::default()
    };
    fs::write(&input, b"plain-first\n!1700000000\nbang-later\n").unwrap();

    let before = current_unix_seconds_for_marker_tests();
    let history = History::read_file_with_options(&input, options).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(history.entries().len(), 2);
    assert_eq!(history.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(
        history.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
    assert_eq!(history.entries()[1].line_bytes, b"bang-later");
    assert_eq!(
        history.entries()[1].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );

    history
        .write_file_with_options(&output, write_options(false))
        .unwrap();
    assert_eq!(fs::read(&output).unwrap(), b"plain-first\nbang-later\n");

    history
        .write_file_with_options(&output, write_options(true))
        .unwrap();
    let mut expected = Vec::new();
    expected.extend_from_slice(history.entries()[0].timestamp.as_deref().unwrap());
    expected.extend_from_slice(b"\nplain-first\n!1700000000\nbang-later\n");
    assert_eq!(fs::read(&output).unwrap(), expected);
}

#[test]
fn custom_marker_assigns_generated_timestamps_to_plain_commands() {
    // Table over the marker byte for plain-only files: `!` and `#` assign
    // `<marker><current Unix seconds>`; the implicit default leaves none.
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"plain-one\nplain-two\n").unwrap();
    for (n, marker) in [("bang", b'!'), ("hash", b'#')] {
        let options = timestamped_opts(marker, false);
        let before = current_unix_seconds_for_marker_tests();
        let full = History::read_file_with_options(&path, options).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(full.entries().len(), 2, "{n}");
        assert_eq!(full.entries()[0].line_bytes, b"plain-one", "{n}");
        assert_eq!(full.entries()[1].line_bytes, b"plain-two", "{n}");
        for entry in full.entries() {
            let ts = entry.timestamp.as_deref();
            assert_generated_marker_timestamp(ts, marker, before, after);
        }
        let before = current_unix_seconds_for_marker_tests();
        let range = History::read_file_range_with_options(&path, 0, Some(1), options).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(range.entries().len(), 1, "{n}");
        assert_eq!(range.entries()[0].line_bytes, b"plain-one", "{n}");
        let ts = range.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let before = current_unix_seconds_for_marker_tests();
        let mut capped = History::new();
        capped
            .load_file_with_options(&path, Some(1), options)
            .unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(capped.entries().len(), 1, "{n}");
        assert_eq!(capped.entries()[0].line_bytes, b"plain-two", "{n}");
        let ts = capped.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let before = current_unix_seconds_for_marker_tests();
        let mut crange = History::new();
        crange
            .load_file_range_with_options(&path, 0, Some(1), Some(1), options)
            .unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(crange.entries().len(), 1, "{n}");
        assert_eq!(crange.entries()[0].line_bytes, b"plain-one", "{n}");
        let ts = crange.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let joined = HistoryReadOptions {
            multiline: HistoryMultiline::Joined,
            ..options
        };
        let before = current_unix_seconds_for_marker_tests();
        let joined_full = History::read_file_with_options(&path, joined).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(joined_full.entries().len(), 1, "{n}");
        assert_eq!(
            joined_full.entries()[0].line_bytes,
            b"plain-one\nplain-two",
            "{n}"
        );
        let ts = joined_full.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
    }
    let default = History::read_file(&path).unwrap();
    assert!(
        default
            .entries()
            .iter()
            .all(|entry| entry.timestamp.is_none())
    );
}

#[test]
fn timestamp_records_survive_a_write_and_read() {
    let (dir, path) = tmp_history_path();
    let mut history = History::new();
    history.push("echo one");
    assert!(history.add_time("#1700000000"));
    history
        .write_file_with_options(&path, write_options(true))
        .unwrap();

    let loaded = History::read_file(&path).unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    assert_eq!(loaded.entries()[0].line(), "echo one");

    // Raw timestamp record bytes, including non-UTF-8, round-trip verbatim.
    let fixture = b"#1700000000\xff\nplain-entry\n";
    let mut raw = History::new();
    raw.push("plain-entry");
    assert!(raw.add_time_bytes(b"#1700000000\xff".to_vec()));
    raw.write_file_with_options(&path, write_options(true))
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), fixture);
    let reread = History::read_file(&path).unwrap();
    assert_eq!(
        reread.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000\xff" as &[u8])
    );
}

#[test]
fn truncates_timestamped_history_with_measured_gnu_bytes() {
    // Exact GNU History 8.3 fixtures with history_multiline_entries=0.
    let cases: &[(&[u8], usize, &[u8])] = &[
        (
            b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n",
            10,
            b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n",
        ),
        (b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n", 1, b"B1\n"),
        (
            b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n",
            2,
            b"B0\nB1\n",
        ),
        (
            b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n",
            3,
            b"#1700000001\nB0\nB1\n",
        ),
        (
            b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n",
            4,
            b"A1\n#1700000001\nB0\nB1\n",
        ),
        (b"#1700000000\nA0\nA1\n", 1, b"A1\n"),
        (b"#1700000000\nA0\nA1\n", 2, b"A0\nA1\n"),
        (b"#1700000000\nA0\n\nB0\n", 1, b"B0\n"),
        (b"#1700000000\nA0\n\nB0\n", 2, b"\nB0\n"),
        (b"#1700000000\nA0\n#1700000001\n", 0, b""),
        (b"#1700000000\nA0\n#1700000001\n", 1, b"#1700000001\n"),
        (b"#1700000000\nA0\n#1700000001\n", 2, b"A0\n#1700000001\n"),
        (
            b"#1700000000\n#1700000001\nA0\n#1700000002\nA1\n",
            1,
            b"A1\n",
        ),
        (
            b"#1700000000\n#1700000001\nA0\n#1700000002\nA1\n",
            2,
            b"#1700000002\nA1\n",
        ),
        (b"#1700000000\nA\n#1700000001\nB", 1, b"#1700000001\nB"),
        (b"#1700000000\nA\n#1700000001\nB", 2, b"A\n#1700000001\nB"),
        (b"#1700000000\nA\n#1700000001", 1, b"A\n#1700000001"),
        (
            b"#1700000000\nA\n#1700000001",
            2,
            b"#1700000000\nA\n#1700000001",
        ),
    ];
    let (dir, path) = tmp_history_path();
    for &(input, limit, expected) in cases {
        fs::write(&path, input).unwrap();
        History::truncate_file(&path, limit).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            expected,
            "fixture {input:?}, limit {limit}"
        );
    }
}

#[test]
fn append_new_can_suppress_timestamp_writes() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#1700000000\none\n").unwrap();

    let mut loaded = History::read_file(&path).unwrap();
    loaded.push("two");
    loaded.add_time("#1700000001");
    loaded
        .append_new_to_file_with_options(&path, append_options(false))
        .unwrap();

    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "#1700000000\none\ntwo\n"
    );

    loaded.push("three");
    loaded.add_time("#1700000002");
    loaded.append_new_to_file(&path).unwrap();

    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "#1700000000\none\ntwo\nthree\n"
    );
}

#[test]
fn comment_char_push_and_load_stamp_group() {
    // Table over the marker byte for `comment_char_getter_setter_roundtrip`,
    // `default_plain_load_uses_stored_bang_marker`, `push_with_zero_...`, and
    // `push_with_default_...`: zero stays unstamped, `#`/`!` stamp at creation.
    let mut history = History::new();
    assert_eq!(history.comment_char(), b'#', "getter-default");
    for (name, marker) in [("bang", b'!'), ("zero", 0), ("hash", b'#')] {
        history.set_comment_char(marker);
        assert_eq!(history.comment_char(), marker, "{name}");
    }
    for (n, marker) in [("zero", 0), ("hash", b'#'), ("bang", b'!')] {
        let (push_stamped, load_stamped) = (marker != 0, marker == b'!');
        let mut history = History::new();
        history.set_comment_char(marker);
        let before = current_unix_seconds_for_marker_tests();
        history.push("abc");
        let after = current_unix_seconds_for_marker_tests();
        if push_stamped {
            let ts = history.entries()[0].timestamp.as_deref();
            assert_generated_marker_timestamp(ts, marker, before, after);
        } else {
            assert!(history.entries()[0].timestamp.is_none(), "{n}");
        }
        history.set_write_timestamps(true);
        let before = current_unix_seconds_for_marker_tests();
        history.push("def");
        let after = current_unix_seconds_for_marker_tests();
        if push_stamped {
            let ts = history.entries()[1].timestamp.as_deref();
            assert_generated_marker_timestamp(ts, marker, before, after);
        } else {
            assert!(history.entries()[1].timestamp.is_none(), "{n}");
        }
        let (dir, path) = tmp_history_path();
        fs::write(&path, b"alpha\nbeta\n").unwrap();
        let mut loaded = History::new();
        loaded.set_comment_char(marker);
        let before = current_unix_seconds_for_marker_tests();
        loaded.load_file(&path, None).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(loaded.comment_char(), marker, "{n}");
        assert_eq!(loaded.entries().len(), 2, "{n}");
        assert_eq!(loaded.entries()[0].line_bytes, b"alpha", "{n}");
        assert_eq!(loaded.entries()[1].line_bytes, b"beta", "{n}");
        if load_stamped {
            for entry in loaded.entries() {
                let ts = entry.timestamp.as_deref();
                assert_generated_marker_timestamp(ts, marker, before, after);
            }
        } else {
            assert!(
                loaded.entries().iter().all(|e| e.timestamp.is_none()),
                "{n}"
            );
        }
        assert_eq!(loaded.multiline_entries(), 0, "{n}");
        if !push_stamped {
            let out = dir.path().join("out");
            history
                .write_file_with_options(&out, write_options(true))
                .unwrap();
            assert_eq!(fs::read(&out).unwrap(), b"abc\ndef\n", "{n}");
            loaded
                .write_file_with_options(&out, write_options(true))
                .unwrap();
            assert_eq!(fs::read(&out).unwrap(), b"alpha\nbeta\n", "{n}");
        }
    }

    let (_dir, path) = tmp_history_path();
    fs::write(&path, b"loaded\n").unwrap();
    let mut resident = History::new();
    resident.set_comment_char(0);
    resident.push("resident");
    resident.set_comment_char(b'!');
    assert!(resident.entries()[0].timestamp.is_none());
    let before = current_unix_seconds_for_marker_tests();
    resident.load_file(&path, None).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert!(resident.entries()[0].timestamp.is_none());
    assert_generated_marker_timestamp(
        resident.entries()[1].timestamp.as_deref(),
        b'!',
        before,
        after,
    );

    let mut capped = History::new();
    capped.stifle(2);
    capped.set_comment_char(0);
    capped.push("old resident");
    capped.push("new resident");
    capped.set_comment_char(b'!');
    let before = current_unix_seconds_for_marker_tests();
    capped.load_file(&path, None).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(capped.entries().len(), 2);
    assert_eq!(capped.entries()[0].line_bytes, b"new resident");
    assert!(capped.entries()[0].timestamp.is_none());
    assert_eq!(capped.entries()[1].line_bytes, b"loaded");
    assert_generated_marker_timestamp(
        capped.entries()[1].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
}

#[test]
fn push_stamps_entries_at_creation_and_writes_emit_stored_verbatim() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out");
    let explicit_path = dir.path().join("explicit");
    let mut history = History::new();
    history.set_comment_char(b'!');
    // The write_timestamps flag selects emission only; stamping happens at
    // creation either way (pinned GNU A3/A4).
    history.set_write_timestamps(false);
    let before = current_unix_seconds_for_marker_tests();
    history.push("alpha");
    history.push("beta");
    let after = current_unix_seconds_for_marker_tests();
    for entry in history.entries() {
        assert_generated_marker_timestamp(entry.timestamp.as_deref(), b'!', before, after);
    }
    // Pin beta's stored record to a distinct timestamp so re-emission proves
    // it is not regenerated from the current clock, without sleeping across a
    // second boundary.
    let distinct_timestamp = format!("!{}", current_unix_seconds_for_marker_tests() + 86_400);
    assert!(history.add_time(distinct_timestamp.clone()));
    assert_eq!(
        history.entries()[1].timestamp.as_deref(),
        Some(distinct_timestamp.as_bytes())
    );
    let stored: Vec<Vec<u8>> = history
        .entries()
        .iter()
        .map(|entry| entry.timestamp.clone().expect("push stamps at creation"))
        .collect();
    let mut expected = Vec::new();
    expected.extend_from_slice(&stored[0]);
    expected.push(b'\n');
    expected.extend_from_slice(b"alpha");
    expected.push(b'\n');
    expected.extend_from_slice(&stored[1]);
    expected.push(b'\n');
    expected.extend_from_slice(b"beta");
    expected.push(b'\n');
    // Timestamped writes emit the stored records verbatim; no write-time
    // record is generated for any entry.
    history
        .write_file_with_options(&path, write_options(true))
        .unwrap();
    let bytes = fs::read(&path).unwrap();
    assert_eq!(bytes, expected);
    // A repeat write re-emits byte-identical output, killing a
    // write-time-generation mutant (pinned GNU A2).
    let second = dir.path().join("second");
    history
        .write_file_with_options(&second, write_options(true))
        .unwrap();
    assert_eq!(fs::read(&second).unwrap(), bytes);
    // Timestamped write with wt=0 strips all stamps.
    let stripped = dir.path().join("stripped");
    history
        .write_file_with_options(&stripped, write_options(false))
        .unwrap();
    assert_eq!(fs::read(&stripped).unwrap(), b"alpha\nbeta\n");
    // Explicit-options writes likewise emit the stored timestamps.
    history
        .write_file_with_options(
            &explicit_path,
            write_options_with(history::HistoryWriteOptions::default(), true),
        )
        .unwrap();
    assert_eq!(fs::read(&explicit_path).unwrap(), bytes);
    // Appends reuse the stored timestamps on both paths.
    let append_path = dir.path().join("append");
    fs::write(&append_path, b"").unwrap();
    history
        .append_file_with_options(&append_path, 0, append_options(true))
        .unwrap();
    let appended = fs::read(&append_path).unwrap();
    assert_eq!(appended, bytes);
    let explicit_append = dir.path().join("explicit-append");
    fs::write(&explicit_append, b"").unwrap();
    history
        .append_file_with_options(
            &explicit_append,
            0,
            append_options_with(HistoryAppendOptions::default(), true),
        )
        .unwrap();
    assert_eq!(fs::read(&explicit_append).unwrap(), bytes);
}

#[test]
fn push_then_switch_comment_char_preserves_stored_marker() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::new();
    history.set_comment_char(b'!');
    let before = current_unix_seconds_for_marker_tests();
    history.push("abc");
    let after = current_unix_seconds_for_marker_tests();
    assert_generated_marker_timestamp(
        history.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
    let stored = history.entries()[0]
        .timestamp
        .clone()
        .expect("push stamps at creation");
    // A later switch never rewrites the stored creation record: timestamped
    // writes under the new marker (or zero) still emit the original bytes
    // verbatim (pinned GNU A1).
    for next in [b'#', 0, b'!'] {
        history.set_comment_char(next);
        let path = dir.path().join(format!("out-{next}"));
        history
            .write_file_with_options(&path, write_options(true))
            .unwrap();
        let mut expected = Vec::new();
        expected.extend_from_slice(&stored);
        expected.push(b'\n');
        expected.extend_from_slice(b"abc\n");
        assert_eq!(fs::read(&path).unwrap(), expected);
    }
    // Appends preserve the stored record across the same switches.
    for next in [b'#', 0] {
        history.set_comment_char(next);
        let path = dir.path().join(format!("append-{next}"));
        fs::write(&path, b"").unwrap();
        history
            .append_file_with_options(&path, 0, append_options(true))
            .unwrap();
        let mut expected = Vec::new();
        expected.extend_from_slice(&stored);
        expected.push(b'\n');
        expected.extend_from_slice(b"abc\n");
        assert_eq!(fs::read(&path).unwrap(), expected);
    }
}

#[test]
fn comment_char_zero_disables_generated_but_detects_hash() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain");
    let stamped = dir.path().join("stamped");
    fs::write(&plain, b"alpha\nbeta\n").unwrap();
    fs::write(&stamped, b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n").unwrap();
    let mut history = History::new();
    history.set_comment_char(0);
    history.set_write_timestamps(true);
    history.load_file(&stamped, None).unwrap();
    assert_eq!(history.comment_char(), 0);
    assert_eq!(history.entries().len(), 2);
    assert_eq!(
        history.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    assert_eq!(
        history.entries()[1].timestamp.as_deref(),
        Some(b"#1700000001" as &[u8])
    );
    // Stamped reads still flip the multiline flag under cc=0.
    assert_eq!(history.multiline_entries(), 1);
    let mut plain_history = History::new();
    plain_history.set_comment_char(0);
    plain_history.load_file(&plain, None).unwrap();
    assert_eq!(plain_history.entries().len(), 2);
    assert!(
        plain_history
            .entries()
            .iter()
            .all(|entry| entry.timestamp.is_none())
    );
    assert_eq!(plain_history.multiline_entries(), 0);
    // Timestamped default writes stay stamp-free for generated records,
    // while stored records still emit verbatim.
    let plain_out = dir.path().join("plain-out");
    plain_history
        .write_file_with_options(&plain_out, write_options(true))
        .unwrap();
    assert_eq!(fs::read(&plain_out).unwrap(), b"alpha\nbeta\n");
    let stamped_out = dir.path().join("stamped-out");
    history
        .write_file_with_options(&stamped_out, write_options(true))
        .unwrap();
    assert_eq!(
        fs::read(&stamped_out).unwrap(),
        b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n"
    );
    let stripped = dir.path().join("stripped");
    history
        .write_file_with_options(&stripped, write_options(false))
        .unwrap();
    assert_eq!(fs::read(&stripped).unwrap(), b"cmd-one\ncmd-two\n");
}

#[test]
fn stored_stamps_survive_comment_char_changes() {
    let dir = tempfile::tempdir().unwrap();
    let stamped = dir.path().join("stamped");
    fs::write(&stamped, b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n").unwrap();
    let mut history = History::new();
    history.load_file(&stamped, None).unwrap();
    assert_eq!(
        history.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    let first = dir.path().join("first");
    history
        .write_file_with_options(&first, write_options(true))
        .unwrap();
    history.set_comment_char(b'!');
    let second = dir.path().join("second");
    history
        .write_file_with_options(&second, write_options(true))
        .unwrap();
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
    assert_eq!(
        fs::read(&first).unwrap(),
        b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n"
    );
    // Mismatched generated records also re-emit verbatim after a switch.
    let mut mismatched = History::new();
    mismatched.set_comment_char(b'!');
    mismatched.load_file(&stamped, None).unwrap();
    assert_eq!(mismatched.entries().len(), 4);
    let before_out = dir.path().join("mismatch-first");
    mismatched
        .write_file_with_options(&before_out, write_options(true))
        .unwrap();
    mismatched.set_comment_char(b'#');
    let after_out = dir.path().join("mismatch-second");
    mismatched
        .write_file_with_options(&after_out, write_options(true))
        .unwrap();
    assert_eq!(
        fs::read(&before_out).unwrap(),
        fs::read(&after_out).unwrap()
    );
    // wt=0 strips the four raw lines.
    let stripped = dir.path().join("mismatch-stripped");
    mismatched
        .write_file_with_options(&stripped, write_options(false))
        .unwrap();
    assert_eq!(
        fs::read(&stripped).unwrap(),
        b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n"
    );
}

#[test]
fn comment_char_survives_clear_write_and_flip() {
    let dir = tempfile::tempdir().unwrap();
    let stamped = dir.path().join("stamped");
    let out = dir.path().join("out");
    fs::write(&stamped, b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n").unwrap();
    let mut history = History::new();
    history.set_comment_char(b'!');
    history.load_file(&stamped, None).unwrap();
    assert_eq!(history.comment_char(), b'!');
    history
        .write_file_with_options(&out, write_options(true))
        .unwrap();
    assert_eq!(history.comment_char(), b'!');
    // Bang file flips the flag under '!' without resetting the character.
    let bang = dir.path().join("bang");
    fs::write(&bang, b"!1700000000\nbang-entry\n").unwrap();
    let mut bang_history = History::new();
    bang_history.set_comment_char(b'!');
    bang_history.set_write_timestamps(true);
    bang_history.load_file(&bang, None).unwrap();
    assert_eq!(bang_history.multiline_entries(), 1);
    assert_eq!(bang_history.comment_char(), b'!');
    assert_eq!(
        bang_history.entries()[0].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );
    bang_history.clear();
    assert_eq!(bang_history.comment_char(), b'!');
    assert_eq!(bang_history.multiline_entries(), 1);
    history.clear();
    assert_eq!(history.comment_char(), b'!');
}
