use super::*;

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
fn append_new_does_not_repeat_joined_import_merged_after_local_push() {
    let (_dir, path) = tmp_history_path();
    fs::write(&path, "initial\n").unwrap();

    let mut local = History::new();
    local
        .load_file_with_multiline(&path, None, HistoryMultiline::Joined)
        .unwrap();
    local.push("local");

    let mut peer = History::new();
    peer.push("peer");
    peer.append_file(&path, 0).unwrap();
    local
        .load_file_range_with_multiline(&path, 1, None, None, HistoryMultiline::Joined)
        .unwrap();

    assert_eq!(
        local
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["initial", "local\npeer"]
    );
    local.append_new_to_file(&path).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "initial\npeer\nlocal\n");
}

#[test]
fn append_new_after_editing_joined_import_does_not_repeat_its_suffix() {
    let (_dir, path) = tmp_history_path();
    fs::write(&path, "initial\n").unwrap();

    let mut local = History::new();
    local
        .load_file_with_multiline(&path, None, HistoryMultiline::Joined)
        .unwrap();
    local.push("local");

    let mut peer = History::new();
    peer.push("peer");
    peer.append_file(&path, 0).unwrap();
    local
        .load_file_range_with_multiline(&path, 1, None, None, HistoryMultiline::Joined)
        .unwrap();
    assert!(local.set_line_bytes(1, b"local edited\npeer".to_vec()));

    local.append_new_to_file(&path).unwrap();

    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "initial\npeer\nlocal edited\n"
    );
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

    const TEST: &str =
        "files::concurrent_history_appends_keep_whole_batches_intact_across_processes";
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
    let mut inputs = vec![vec![b'\n'; 20_000], vec![0xff; 40_000]];
    // Put LF and CRLF boundaries on either side of the 64 KiB scan buffer,
    // including a CRLF split across buffers; retain a long non-text tail too.
    for prefix_len in (64 * 1024 - 2)..=(64 * 1024 + 2) {
        let mut input = vec![b'x'; prefix_len];
        input.extend_from_slice(b"\r\n#1700000000\r\n\ncommand\r\n");
        input.extend(vec![0xff; 40_000]);
        input.extend_from_slice(b"\0unterminated\r");
        inputs.push(input);
    }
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
    assert_eq!(mode(&append_only), 0o600);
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
fn history_files_join_timestamp_delimited_multiline_and_preserve_blanks() {
    let (dir, path) = tmp_history_path();
    fs::write(
        &path,
        "#1700000000\nline one\n\nline two\n#1700000001\nnext\n",
    )
    .unwrap();

    // The exact Readline 8.3-p6 fixture in
    // `.github/scripts/history-multiline-blank.sh` uses these same bytes.
    // This assertion covers the Sushline side of that joined-entry comparison.
    // Explicit PerLine is one entry per physical line: the first line
    // after a timestamp record carries the timestamp, the lines after it
    // carry none, and a blank line carries no entry. The default read now
    // joins this timestamped fixture same-read (GNU s2).
    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000000" as &[u8]), "line one".to_string()),
            (None, "line two".to_string()),
            (Some(b"#1700000001" as &[u8]), "next".to_string()),
        ]
    );

    // The joined grouping makes the physical lines of a timestamp block one
    // entry and keeps the blank line inside it.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (
                Some(b"#1700000000" as &[u8]),
                "line one\n\nline two".to_string()
            ),
            (Some(b"#1700000001" as &[u8]), "next".to_string()),
        ]
    );

    // Round-trip preserves the delimited byte layout.
    let reread = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(reread.entries().len(), 2);
    assert_eq!(reread.entries()[0].line_bytes, b"line one\n\nline two");

    // Default per-line grouping drops blanks in plain files.
    fs::write(&path, "line one\n\nline two\nnext\n").unwrap();
    let plain = History::read_file(&path).unwrap();
    assert_eq!(
        plain
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec![
            "line one".to_string(),
            "line two".to_string(),
            "next".to_string()
        ]
    );
    // Joined grouping preserves the selected plain physical lines.
    let plain_joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        plain_joined
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["line one\n\nline two\nnext".to_string()]
    );
}

#[test]
fn history_files_group_physical_lines_by_multiline_policy() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#123\none\ntwo\n#456\nthree\nfour\n").unwrap();

    // Explicit PerLine keeps one entry per physical line, GNU's default
    // `history_multiline_entries` mode: the first line of a timestamp block
    // carries the timestamp, the lines after it carry none. The default
    // `read_file` now joins this timestamped fixture same-read (GNU s2), so
    // PerLine coverage uses the explicit policy here.
    let per_line = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        per_line
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#123" as &[u8]), "one".to_string()),
            (None, "two".to_string()),
            (Some(b"#456" as &[u8]), "three".to_string()),
            (None, "four".to_string()),
        ]
    );

    // The joined grouping is GNU's `history_multiline_entries` mode 1: one
    // entry per timestamp block.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#123" as &[u8]), "one\ntwo".to_string()),
            (Some(b"#456" as &[u8]), "three\nfour".to_string()),
        ]
    );
}

#[test]
fn joined_file_import_stifles_timestamped_blocks_like_pinned_gnu() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n").unwrap();

    let mut history = History::new();
    history.stifle(1);
    history
        .load_file_with_multiline(&path, None, HistoryMultiline::Joined)
        .unwrap();

    assert!(history.is_stifled());
    assert_eq!(history.max_entries(), Some(1));
    assert_eq!(history.entries().len(), 1);
    assert_eq!(history.entries()[0].line_bytes, b"B0\nB1");
}

#[test]
fn range_bounds_count_blank_lines_in_both_modes() {
    let dir = tempfile::tempdir().unwrap();
    for (name, contents, per_line, joined) in [
        (
            "timestamped",
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
            vec!["A0", "A1"],
            vec!["A0\n\nA1"],
        ),
        (
            "plain",
            "A0\n\nA1\nB0\nB1\n",
            vec!["A0", "A1"],
            vec!["A0\n\nA1"],
        ),
        (
            "joined",
            "C0\nC1\nC2\nC3\n",
            vec!["C0", "C1", "C2"],
            vec!["C0\nC1\nC2"],
        ),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        let lines = |multiline| {
            History::read_file_range_with_multiline(&path, 0, Some(3), multiline)
                .unwrap()
                .entries()
                .iter()
                .map(|entry| entry.line().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(lines(HistoryMultiline::PerLine), per_line, "{name}");
        assert_eq!(lines(HistoryMultiline::Joined), joined, "{name}");
    }

    // A range holding only a blank physical line has no per-line entry.
    let path = dir.path().join("timestamped");
    let blank_only =
        History::read_file_range_with_multiline(&path, 1, Some(1), HistoryMultiline::PerLine)
            .unwrap();
    assert!(blank_only.entries().is_empty());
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
fn default_loads_detect_timestamped_format_and_continue_joined_plain_loads() {
    // Pinned GNU s2/s2b: a fresh default load of the timestamped fixture
    // joins same-read (2 entries), and a following default plain load with
    // the flag set appends to the resident last entry instead of adding one.
    let dir = tempfile::tempdir().unwrap();
    let stamped = dir.path().join("stamped");
    let plain = dir.path().join("plain");
    fs::write(
        &stamped,
        b"#1700000000\ncmd1\n#1700000001\ncmd2 line1\ncmd2 line2\n",
    )
    .unwrap();
    fs::write(&plain, b"a\nb\n").unwrap();

    // (a) Fresh default load of the stamped fixture with wt=1 joins.
    let mut history = History::new();
    history.set_write_timestamps(true);
    assert_eq!(history.multiline_entries(), 0);
    history.load_file(&stamped, None).unwrap();
    assert_eq!(history.multiline_entries(), 1);
    assert_eq!(history.len(), 2);
    assert_eq!(history.entries()[0].line_bytes, b"cmd1");
    assert_eq!(
        history.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    assert_eq!(history.entries()[1].line_bytes, b"cmd2 line1\ncmd2 line2");
    assert_eq!(
        history.entries()[1].timestamp.as_deref(),
        Some(b"#1700000001" as &[u8])
    );

    // (b) A default plain load with Joined grouping continues the last entry.
    history.load_file(&plain, None).unwrap();
    assert_eq!(history.multiline_entries(), 1);
    assert_eq!(history.len(), 2);
    assert_eq!(history.entries()[0].line_bytes, b"cmd1");
    assert_eq!(
        history.entries()[1].line_bytes,
        b"cmd2 line1\ncmd2 line2\na\nb"
    );
    assert_eq!(
        history.entries()[1].timestamp.as_deref(),
        Some(b"#1700000001" as &[u8])
    );

    // (c) Explicit PerLine with wt=0 never flips: stamped lines stay
    // separate and the flag stays 0, so a following default plain load stays
    // PerLine.
    let mut per_line = History::new();
    per_line
        .load_file_with_options(&stamped, None, per_line_opts())
        .unwrap();
    assert_eq!(per_line.multiline_entries(), 0);
    assert_eq!(per_line.len(), 3);
    assert_eq!(per_line.entries()[0].line_bytes, b"cmd1");
    assert_eq!(per_line.entries()[1].line_bytes, b"cmd2 line1");
    assert_eq!(per_line.entries()[2].line_bytes, b"cmd2 line2");
    per_line.load_file(&plain, None).unwrap();
    assert_eq!(per_line.multiline_entries(), 0);
    assert_eq!(per_line.len(), 5);
    assert_eq!(per_line.entries()[3].line_bytes, b"a");
    assert_eq!(per_line.entries()[4].line_bytes, b"b");

    // (c2) Explicit Joined stamped load with wt=1 flips the flag and joins.
    let mut joined_stamped = History::new();
    joined_stamped
        .load_file_with_options(&stamped, None, joined_opts())
        .unwrap();
    assert_eq!(joined_stamped.multiline_entries(), 1);
    assert_eq!(joined_stamped.len(), 2);
    assert_eq!(joined_stamped.entries()[0].line_bytes, b"cmd1");
    assert_eq!(
        joined_stamped.entries()[1].line_bytes,
        b"cmd2 line1\ncmd2 line2"
    );

    // (d) Joined load of a plain file into an empty history stays one entry.
    let mut joined_empty = History::new();
    joined_empty
        .load_file_with_multiline(&plain, None, HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(joined_empty.len(), 1);
    assert_eq!(joined_empty.entries()[0].line_bytes, b"a\nb");
    assert_eq!(joined_empty.entries()[0].timestamp, None);
}

#[test]
fn explicit_per_line_skips_flip_while_joined_flips() {
    // Leading-only transition: stamped-only and leading-stamped files flip
    // when wt=1, late markers never flip, and wt=0 never flips.
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"#123\n").unwrap();
    // Stamped-only flips via an explicit wt=1 range read (peek at file line 1).
    let mut history = History::read_file_range_with_options(
        &path,
        0,
        None,
        HistoryReadOptions {
            write_timestamps: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(history.is_empty());
    assert_eq!(history.multiline_entries(), 1);
    fs::write(&path, b"#123\none\ntwo\n").unwrap();
    // Explicit PerLine with wt=0 never flips.
    history
        .load_file_with_options(&path, Some(2), per_line_opts())
        .unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history.multiline_entries(), 1);
    // Default stamped load with stored wt=1 flips and joins same-read.
    history.set_write_timestamps(true);
    history.load_file(&path, Some(1)).unwrap();
    assert_eq!(history.entries()[0].line_bytes, b"one\ntwo");
    assert_eq!(history.multiline_entries(), 2);
    // Explicit Joined stamped load with wt=1 flips from a fresh history.
    let mut joined = History::new();
    joined
        .load_file_with_options(&path, None, joined_opts())
        .unwrap();
    assert_eq!(joined.multiline_entries(), 1);
    assert_eq!(joined.entries().len(), 1);
    assert_eq!(joined.entries()[0].line_bytes, b"one\ntwo");
}

#[test]
fn leading_transition_probe_matrix_auditor() {
    // (a) Explicit `!` wt-on Joined read of a late-stamped file stays joined
    // without flipping: the late `!123` record never triggers the transition.
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"x\nz\n!123\ny\nw\n").unwrap();
    let late = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            multiline: HistoryMultiline::Joined,
            timestamp_marker: Some(b'!'),
            write_timestamps: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(late.multiline_entries(), 0);
    assert_eq!(late.len(), 2);
    assert_eq!(late.entries()[0].line_bytes, b"x\nz");
    assert_eq!(late.entries()[1].line_bytes, b"y\nw");
    assert_eq!(
        late.entries()[1].timestamp.as_deref(),
        Some(b"!123" as &[u8])
    );

    // (b) Default with stored wt=1 and ml=-1 on a leading-stamped file flips
    // to 0 and splits per physical line (ml_after == 0 => PerLine).
    fs::write(&path, b"#123\nx\ny\n").unwrap();
    let mut negative = History::new();
    negative.set_write_timestamps(true);
    negative.set_multiline_entries(-1);
    negative.load_file(&path, None).unwrap();
    assert_eq!(negative.multiline_entries(), 0);
    assert_eq!(negative.len(), 2);
    assert_eq!(negative.entries()[0].line_bytes, b"x");
    assert_eq!(
        negative.entries()[0].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );
    assert_eq!(negative.entries()[1].line_bytes, b"y");

    // (c) Default with stored wt=0 and ml=1 on a leading-stamped file stays
    // joined without flipping.
    let mut resident = History::new();
    resident.set_multiline_entries(1);
    resident.load_file(&path, None).unwrap();
    assert_eq!(resident.multiline_entries(), 1);
    assert_eq!(resident.len(), 1);
    assert_eq!(resident.entries()[0].line_bytes, b"x\ny");
    assert_eq!(
        resident.entries()[0].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );
}

#[test]
fn leading_transition_forces_flip_without_forcing_grouping() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"#123\nx\ny\n").unwrap();

    // Explicit PerLine with wt=1 on a leading-stamped file flips yet splits.
    let per_line = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            multiline: HistoryMultiline::PerLine,
            write_timestamps: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(per_line.multiline_entries(), 1);
    assert_eq!(per_line.len(), 2);
    assert_eq!(per_line.entries()[0].line_bytes, b"x");
    assert_eq!(per_line.entries()[1].line_bytes, b"y");

    // Range-from>0 still peeks at file line 1: the suffix starting past the
    // marker flips a default wt=1 load and joins that same read.
    let mut ranged = History::new();
    ranged.set_write_timestamps(true);
    ranged.load_file_range(&path, 1, Some(9), None).unwrap();
    assert_eq!(ranged.multiline_entries(), 1);
    assert_eq!(ranged.len(), 1);
    assert_eq!(ranged.entries()[0].line_bytes, b"y");

    // Stamped-only flips with no entries imported.
    fs::write(&path, b"#123\n").unwrap();
    let mut stamped_only = History::new();
    stamped_only.set_write_timestamps(true);
    stamped_only.load_file(&path, None).unwrap();
    assert!(stamped_only.is_empty());
    assert_eq!(stamped_only.multiline_entries(), 1);

    // wt=0 explicit Joined never flips, even on a leading-stamped file.
    fs::write(&path, b"#123\nx\ny\n").unwrap();
    let wt0 = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            multiline: HistoryMultiline::Joined,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(wt0.multiline_entries(), 0);
    assert_eq!(wt0.len(), 1);
    assert_eq!(wt0.entries()[0].line_bytes, b"x\ny");

    // Recognizer: leading `#` does not count for `Some(b'!')` (pinned s8b),
    // while leading `!` counts only for `!`.
    fs::write(&path, b"#123\nx\ny\n").unwrap();
    let hash_under_bang =
        History::read_file_with_options(&path, timestamped_opts(b'!', true)).unwrap();
    assert_eq!(hash_under_bang.multiline_entries(), 0);
    fs::write(&path, b"!123\nx\ny\n").unwrap();
    let bang_under_bang =
        History::read_file_with_options(&path, timestamped_opts(b'!', true)).unwrap();
    assert_eq!(bang_under_bang.multiline_entries(), 1);

    // Leading `#` counts even with stored comment 0; generated stamps stay
    // stored-only there (no generated trailing stamp).
    fs::write(&path, b"#123\nx\ny\n").unwrap();
    let mut zero = History::new();
    zero.set_comment_char(0);
    zero.set_write_timestamps(true);
    zero.set_multiline_entries(-1);
    zero.load_file(&path, None).unwrap();
    assert_eq!(zero.multiline_entries(), 0);
    assert_eq!(zero.len(), 2);
    assert_eq!(zero.entries()[1].timestamp, None);
}

#[test]
fn multiline_setting_controls_plain_loads_without_detecting_late_hashes() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"one\n#123\ntwo\n").unwrap();
    let mut history = History::read_file(&path).unwrap();
    assert_eq!(history.multiline_entries(), 0);
    history.clear();
    history.set_multiline_entries(1);
    history.load_file_range(&path, 0, None, None).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history.entries()[0].line_bytes, b"one\n#123\ntwo");
    assert_eq!(history.multiline_entries(), 1);
    history.clear();
    history.set_multiline_entries(0);
    history.load_file(&path, None).unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history.multiline_entries(), 0);
}

#[test]
fn load_file_variants_take_the_multiline_policy() {
    // Default loads with wt=1 join leading-stamped files same-read (GNU s2);
    // wt=0 stays PerLine (GNU s3).
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#123\none\ntwo\n").unwrap();

    let mut loaded = History::new();
    loaded.set_write_timestamps(true);
    loaded.load_file(&path, None).unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert_eq!(loaded.entries()[0].line_bytes, b"one\ntwo");
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );

    let mut joined = History::new();
    joined
        .load_file_with_multiline(&path, None, HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(joined.entries().len(), 1);
    assert_eq!(joined.entries()[0].line_bytes, b"one\ntwo");

    let mut ranged = History::new();
    ranged
        .load_file_range_with_multiline(&path, 1, Some(2), None, HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(ranged.entries().len(), 1);
    assert_eq!(ranged.entries()[0].line_bytes, b"two");
}

#[test]
fn joined_timestamped_import_with_one_entry_cap_keeps_last_group() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n").unwrap();

    // Pinned GNU History 8.3 primary/replica retain this exact second group.
    let mut loaded = History::new();
    loaded
        .load_file_with_multiline(&path, Some(1), HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert_eq!(loaded.entries()[0].line_bytes, b"B0\nB1");
}

#[test]
fn plain_joined_full_file_import_matches_pinned_eof_fixtures() {
    let (dir, path) = tmp_history_path();

    // Pinned GNU History 8.3 primary/replica agree on both exact EOF fixtures.
    for (input, expected) in [
        (b"A\nB\nunterminated".as_slice(), b"A\nB".as_slice()),
        (
            b"A\nB\nunterminated\n".as_slice(),
            b"A\nB\nunterminated".as_slice(),
        ),
    ] {
        fs::write(&path, input).unwrap();
        let loaded = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
        assert_eq!(loaded.entries().len(), 1);
        assert_eq!(loaded.entries()[0].line_bytes, expected);
    }
}

#[test]
fn plain_joined_loads_selected_physical_lines_and_handles_empty_ranges() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"\nA\n\nB\n\nunterminated").unwrap();

    let mut loaded = History::new();
    loaded
        .load_file_with_multiline(&path, None, HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert_eq!(loaded.entries()[0].line_bytes, b"\nA\n\nB\n");
    assert_eq!(loaded.entries()[0].timestamp, None);

    let mut ranged = History::new();
    ranged
        .load_file_range_with_multiline(&path, 2, Some(5), None, HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(ranged.entries().len(), 1);
    assert_eq!(ranged.entries()[0].line_bytes, b"\nB\n");
    assert!(
        History::read_file_range_with_multiline(&path, 5, None, HistoryMultiline::Joined)
            .unwrap()
            .entries()
            .is_empty()
    );
    fs::write(&path, b"").unwrap();
    assert!(
        History::read_file_with_multiline(&path, HistoryMultiline::Joined)
            .unwrap()
            .entries()
            .is_empty()
    );
}

#[test]
fn history_files_preserve_non_utf8_bytes() {
    let (dir, path) = tmp_history_path();
    let mut h = History::new();
    h.push_bytes(vec![b'a', 0xff, b'\n', b'b']);
    h.write_file(&path).unwrap();

    let loaded = History::read_file(&path).unwrap();
    assert_eq!(loaded.entries()[0].line_bytes, vec![b'a', 0xff]);
    assert_eq!(
        fs::read(&path).unwrap(),
        vec![b'a', 0xff, b'\n', b'b', b'\n']
    );
}

#[test]
fn timestamp_marker_plain_first_records_group() {
    // Table over the marker byte for `custom_timestamp_...` (`!`) and
    // `explicit_hash_...` (`#`): guarded GNU 8.3-p6 plain-first fixtures.
    let cases: &[(&str, u8, &[u8], &[u8])] = &[
        ("bang", b'!', b"!1700000000", b"bang-later"),
        ("hash", b'#', b"#1700000000", b"hash-later"),
    ];
    for (n, marker, stamp, later) in cases.iter().copied() {
        let options = timestamped_opts(marker, false);
        let (dir, path) = tmp_history_path();
        let file = [b"plain-first\n".as_slice(), stamp, b"\n", later, b"\n"].concat();
        fs::write(&path, &file).unwrap();
        let before = current_unix_seconds_for_marker_tests();
        let full = History::read_file_with_options(&path, options).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(full.multiline_entries(), 0, "{n}");
        assert_eq!(full.entries().len(), 2, "{n}");
        assert_eq!(full.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = full.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        assert_eq!(full.entries()[1].line_bytes, later, "{n}");
        let ts = full.entries()[1].timestamp.as_deref();
        assert_eq!(ts, Some(stamp), "{n}");
        let before = current_unix_seconds_for_marker_tests();
        let all = History::read_file_range_with_options(&path, 0, None, options).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(all.entries().len(), 2, "{n}");
        assert_eq!(all.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = all.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let ts = all.entries()[1].timestamp.as_deref();
        assert_eq!(ts, Some(stamp), "{n}");
        let before = current_unix_seconds_for_marker_tests();
        let first = History::read_file_range_with_options(&path, 0, Some(1), options).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(first.entries().len(), 1, "{n}");
        assert_eq!(first.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = first.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let second = History::read_file_range_with_options(&path, 1, None, options).unwrap();
        assert_eq!(second.entries().len(), 1, "{n}");
        assert_eq!(second.entries()[0].line_bytes, later, "{n}");
        let ts = second.entries()[0].timestamp.as_deref();
        assert_eq!(ts, Some(stamp), "{n}");
        let before = current_unix_seconds_for_marker_tests();
        let mut capped = History::new();
        capped
            .load_file_with_options(&path, Some(2), options)
            .unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(capped.entries().len(), 2, "{n}");
        assert_eq!(capped.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = capped.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let ts = capped.entries()[1].timestamp.as_deref();
        assert_eq!(ts, Some(stamp), "{n}");
        let mut last = History::new();
        last.load_file_with_options(&path, Some(1), options)
            .unwrap();
        assert!(
            last.entries().iter().eq(full.entries().iter().skip(1)),
            "{n}"
        );
        let mut crange = History::new();
        crange
            .load_file_range_with_options(&path, 1, None, Some(1), options)
            .unwrap();
        assert!(
            crange.entries().iter().eq(full.entries().iter().skip(1)),
            "{n}"
        );
        let before = current_unix_seconds_for_marker_tests();
        let mut cfirst = History::new();
        cfirst
            .load_file_range_with_options(&path, 0, Some(1), Some(1), options)
            .unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(cfirst.entries().len(), 1, "{n}");
        assert_eq!(cfirst.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = cfirst.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let joined = HistoryReadOptions {
            multiline: HistoryMultiline::Joined,
            ..options
        };
        let before = current_unix_seconds_for_marker_tests();
        let joined_full = History::read_file_with_options(&path, joined).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(joined_full.entries().len(), 2, "{n}");
        assert_eq!(joined_full.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = joined_full.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        assert_eq!(joined_full.entries()[1].line_bytes, later, "{n}");
        let ts = joined_full.entries()[1].timestamp.as_deref();
        assert_eq!(ts, Some(stamp), "{n}");
    }
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"plain-first\n#1700000000\nhash-later\n").unwrap();
    for options in [
        HistoryReadOptions::default(),
        HistoryReadOptions {
            timestamp_marker: Some(0),
            ..Default::default()
        },
    ] {
        let control = History::read_file_with_options(&path, options).unwrap();
        assert_eq!(control.entries().len(), 3);
        assert_eq!(control.entries()[0].line_bytes, b"plain-first");
        assert_eq!(control.entries()[1].line_bytes, b"#1700000000");
        assert_eq!(control.entries()[2].line_bytes, b"hash-later");
        assert!(
            control
                .entries()
                .iter()
                .all(|entry| entry.timestamp.is_none())
        );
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
fn file_version_matches_the_pinned_gnu_constant() {
    // Pinned GNU History 8.3-p6 reports `history_file_version == 1` before
    // any read and after plain, timestamped, and range reads, timestamped
    // writes, and clears (see
    // `.github/scripts/readline-history-file-version.py`); the value never
    // derives from file contents. Sushline records the same value per
    // `History` on every successful read or load.
    // Reserved: remaining scenarios share the same value; only these two are asserted.
    let dir = tempfile::tempdir().unwrap();
    let stamped = dir.path().join("stamped");
    fs::write(&stamped, b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n").unwrap();

    assert_eq!(History::new().file_version(), 1);
    let history = History::read_file(&stamped).unwrap();
    assert_eq!(history.file_version(), 1);
}

#[test]
fn history_files_preserve_embedded_nul_bytes() {
    // The pinned GNU History 8.3 direct-library fixtures truncate each tested
    // command at its first NUL, skip a leading-NUL command, and read later
    // lines. The default Rust reader preserves the raw file bytes.
    let (dir, path) = tmp_history_path();

    std::fs::write(&path, b"one\0two\nthree\n").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line_bytes.clone())
            .collect::<Vec<_>>(),
        vec![b"one\0two".to_vec(), b"three".to_vec()]
    );

    std::fs::write(&path, b"\0hidden\nnext\n").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line_bytes.clone())
            .collect::<Vec<_>>(),
        vec![b"\0hidden".to_vec(), b"next".to_vec()]
    );

    std::fs::write(&path, b"#123\nalpha\0tail\nbeta\n#456\nlast\n").unwrap();
    // Explicit PerLine: the default read now joins this timestamped fixture
    // same-read (GNU s2).
    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(loaded.entries().len(), 3);
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );
    assert_eq!(loaded.entries()[0].line_bytes, b"alpha\0tail");
    assert_eq!(loaded.entries()[1].timestamp.as_deref(), None);
    assert_eq!(loaded.entries()[1].line_bytes, b"beta");
    assert_eq!(
        loaded.entries()[2].timestamp.as_deref(),
        Some(b"#456" as &[u8])
    );
    assert_eq!(loaded.entries()[2].line_bytes, b"last");

    // The joined grouping keeps the physical lines of the block together.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(joined.entries().len(), 2);
    assert_eq!(
        joined.entries()[0].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );
    assert_eq!(joined.entries()[0].line_bytes, b"alpha\0tail\nbeta");
    assert_eq!(
        joined.entries()[1].timestamp.as_deref(),
        Some(b"#456" as &[u8])
    );
    assert_eq!(joined.entries()[1].line_bytes, b"last");

    // Retain timestamp metadata while exposing the pinned GNU 8.3 text view;
    // command-line NUL bytes remain covered separately above. Explicit
    // PerLine: the default now joins this timestamped fixture (GNU s2).
    std::fs::write(&path, b"#1700000000\0suffix\nalpha\nbeta\n").unwrap();
    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(loaded.entries().len(), 2);
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000\0suffix" as &[u8])
    );
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_text().as_deref(),
        Some("#1700000000")
    );
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_bytes(),
        Some(b"#1700000000" as &[u8])
    );
    assert_eq!(loaded.entries()[0].timestamp_seconds(), Some(1_700_000_000));
    assert_eq!(loaded.entries()[0].line_bytes, b"alpha");
    assert_eq!(loaded.entries()[1].timestamp.as_deref(), None);
    assert_eq!(loaded.entries()[1].line_bytes, b"beta");

    loaded
        .write_file_with_options(&path, write_options(true))
        .unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"#1700000000\0suffix\nalpha\nbeta\n"
    );
    // Explicit PerLine to match `loaded`; the default now joins (GNU s2).
    let roundtrip = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(roundtrip.entries().len(), 2);
    assert_eq!(
        roundtrip.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000\0suffix" as &[u8])
    );
    assert_eq!(roundtrip.entries()[0].line_bytes, b"alpha");
    assert_eq!(roundtrip.entries()[1].timestamp.as_deref(), None);
    assert_eq!(roundtrip.entries()[1].line_bytes, b"beta");
}

#[test]
fn timestamp_marker_option_applies_to_full_range_and_capped_loads() {
    let (dir, path) = tmp_history_path();
    let custom = HistoryReadOptions {
        timestamp_marker: Some(b'!'),
        ..Default::default()
    };
    let assert_custom = |history: &History| {
        assert_eq!(history.entries().len(), 1);
        assert_eq!(history.entries()[0].line_bytes, b"bang-entry");
        assert_eq!(
            history.entries()[0].timestamp.as_deref(),
            Some(b"!1700000000" as &[u8])
        );
    };

    fs::write(&path, b"!1700000000\nbang-entry\n").unwrap();
    let full = History::read_file_with_options(&path, custom).unwrap();
    assert_custom(&full);
    assert_eq!(full.entries()[0].timestamp_seconds(), None);
    assert_eq!(full.entries()[0].gnu_timestamp_seconds(b'!'), 1_700_000_000);
    let range = History::read_file_range_with_options(&path, 0, None, custom).unwrap();
    assert_custom(&range);
    let mut capped = History::new();
    capped
        .load_file_with_options(&path, Some(1), custom)
        .unwrap();
    assert_custom(&capped);
    let mut capped_range = History::new();
    capped_range
        .load_file_range_with_options(&path, 0, None, Some(1), custom)
        .unwrap();
    assert_custom(&capped_range);

    fs::write(&path, b"!1700000000\nbang-one\nbang-two\n").unwrap();
    let joined = HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        timestamp_marker: Some(b'!'),
        ..Default::default()
    };
    let mut joined_capped = History::new();
    joined_capped
        .load_file_with_options(&path, Some(1), joined)
        .unwrap();
    assert_eq!(joined_capped.entries().len(), 1);
    assert_eq!(joined_capped.entries()[0].line_bytes, b"bang-one\nbang-two");
    assert_eq!(
        joined_capped.entries()[0].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );

    fs::write(&path, b"#1700000000\nhash-entry\n").unwrap();
    let default = History::read_file_with_options(&path, HistoryReadOptions::default()).unwrap();
    assert_eq!(default.entries().len(), 1);
    assert_eq!(default.entries()[0].line_bytes, b"hash-entry");
    assert_eq!(
        default.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    let zero_marker = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            timestamp_marker: Some(0),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(zero_marker.entries(), default.entries());
    // Without an explicit `!` record, both commands carry a generated
    // `<marker><current Unix seconds>` timestamp for the custom marker.
    let before = current_unix_seconds_for_marker_tests();
    let mismatched = History::read_file_with_options(&path, custom).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(mismatched.entries().len(), 2);
    assert_eq!(mismatched.entries()[0].line_bytes, b"#1700000000");
    assert_generated_marker_timestamp(
        mismatched.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
    assert_eq!(mismatched.entries()[1].line_bytes, b"hash-entry");
    assert_generated_marker_timestamp(
        mismatched.entries()[1].timestamp.as_deref(),
        b'!',
        before,
        after,
    );

    let joined_mismatched = HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        ..custom
    };
    let before = current_unix_seconds_for_marker_tests();
    let joined = History::read_file_with_options(&path, joined_mismatched).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(joined.entries().len(), 1);
    assert_eq!(joined.entries()[0].line_bytes, b"#1700000000\nhash-entry");
    assert_generated_marker_timestamp(
        joined.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );

    // Explicit `Some(b'#')` keeps the explicit `#1700000000` record here;
    // unmarked commands under an explicitly selected marker instead carry a
    // generated timestamp (see the explicit-`#` plain-first fixture test).
    let explicit_hash = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            timestamp_marker: Some(b'#'),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(explicit_hash.entries().len(), 1);
    assert_eq!(explicit_hash.entries()[0].line_bytes, b"hash-entry");
    assert_eq!(
        explicit_hash.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
}

#[test]
fn explicit_nul_truncation_matches_pinned_full_file_fixtures() {
    let (dir, path) = tmp_history_path();
    let options = HistoryReadOptions {
        nul_policy: HistoryNulPolicy::TruncateAtNul,
        ..Default::default()
    };
    assert_eq!(
        HistoryReadOptions::default().multiline,
        HistoryMultiline::PerLine
    );
    assert_eq!(
        HistoryReadOptions::default().nul_policy,
        HistoryNulPolicy::Preserve
    );
    // Pinned GNU History 8.3 full-file command and timestamp NUL fixtures.
    type ExpectedEntry<'a> = (&'a [u8], Option<&'a [u8]>);
    let fixtures: &[(&[u8], &[ExpectedEntry<'_>])] = &[
        (
            b"one\0hidden\nnext\0tail\nfinal\n",
            &[(b"one", None), (b"next", None), (b"final", None)],
        ),
        (b"\0hidden\nnext\n", &[(b"next", None)]),
        (
            b"#123\nalpha\0tail\nbeta\n#456\nlast\n",
            &[
                (b"alpha", Some(b"#123" as &[u8])),
                (b"beta", None),
                (b"last", Some(b"#456" as &[u8])),
            ],
        ),
        (
            b"#1700000000\0suffix\nalpha\nbeta\n",
            &[(b"alpha", Some(b"#1700000000" as &[u8])), (b"beta", None)],
        ),
    ];
    for &(bytes, expected) in fixtures {
        fs::write(&path, bytes).unwrap();
        let loaded = History::read_file_with_options(&path, options).unwrap();
        assert_eq!(loaded.entries().len(), expected.len());
        for (entry, &(line, timestamp)) in loaded.entries().iter().zip(expected) {
            assert_eq!(entry.line_bytes, line);
            assert_eq!(entry.timestamp.as_deref(), timestamp);
        }
        // Fresh defaults carry wt=false, so the default Preserve read stays
        // PerLine even for leading-stamped fixtures (GNU s3); it matches
        // explicit PerLine there.
        let preserved = History::read_file(&path).unwrap();
        let expected_preserved =
            History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
        assert_eq!(preserved.entries(), expected_preserved.entries());
        // Writing remains independent: stored command and timestamp NUL bytes
        // from a preserving read are emitted unchanged.
        preserved
            .write_file_with_options(&path, write_options(true))
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    // Additional product cases, not GNU fixture claims: truncation precedes
    // recognition and decoding, but does not make #\0digits a timestamp.
    fs::write(&path, b"#\x00123\n#456\nraw\xff\0tail\nignored\0tail").unwrap();
    let loaded = History::read_file_with_options(&path, options).unwrap();
    assert_eq!(loaded.entries()[0].line_bytes, b"#");
    assert_eq!(loaded.entries()[1].line_bytes, b"#456");
    assert_eq!(loaded.entries()[2].line_bytes, b"raw\xff");
    assert_eq!(loaded.entries().len(), 3); // unterminated fragment still ignored
    assert!(
        loaded
            .entries()
            .iter()
            .all(|entry| entry.timestamp.is_none())
    );
    fs::write(&path, b"#1\0\xff\nalpha\n").unwrap();
    let loaded = History::read_file_with_options(&path, options).unwrap();
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#1" as &[u8])
    );
    let preserved = History::read_file(&path).unwrap();
    assert_eq!(
        preserved.entries()[0].timestamp.as_deref(),
        Some(b"#1\0\xff" as &[u8])
    );
}

#[test]
fn pinned_gnu_history_8_3_nul_eof_fixture_matches_sushline_policies() {
    let (dir, path) = tmp_history_path();
    let preserve_options = HistoryReadOptions {
        multiline: HistoryMultiline::PerLine,
        nul_policy: HistoryNulPolicy::Preserve,
        ..Default::default()
    };
    let truncate_options = HistoryReadOptions {
        nul_policy: HistoryNulPolicy::TruncateAtNul,
        ..preserve_options
    };
    // The workflow asserts GNU 8.3's result in history-full-nul-eof.expected:
    // it ignores the unfinished fragment and truncates the final-LF command
    // at NUL. Default Preserve keeps that suffix; TruncateAtNul matches it.
    struct Fixture {
        bytes: &'static [u8],
        preserved: &'static [&'static [u8]],
        truncated: &'static [&'static [u8]],
    }
    let fixtures = [
        Fixture {
            bytes: b"one\nignored\0tail",
            preserved: &[b"one"],
            truncated: &[b"one"],
        },
        Fixture {
            bytes: b"one\nignored\0tail\n",
            preserved: &[b"one", b"ignored\0tail"],
            truncated: &[b"one", b"ignored"],
        },
    ];
    for fixture in fixtures {
        fs::write(&path, fixture.bytes).unwrap();
        let preserved = History::read_file_with_options(&path, preserve_options).unwrap();
        assert_eq!(
            preserved
                .entries()
                .iter()
                .map(|entry| entry.line_bytes.as_slice())
                .collect::<Vec<_>>(),
            fixture.preserved
        );
        assert_eq!(
            History::read_file(&path).unwrap().entries(),
            preserved.entries()
        );
        let truncated = History::read_file_with_options(&path, truncate_options).unwrap();
        assert_eq!(
            truncated
                .entries()
                .iter()
                .map(|entry| entry.line_bytes.as_slice())
                .collect::<Vec<_>>(),
            fixture.truncated
        );
    }
}

#[test]
fn joined_nul_eof_inputs_match_both_sushline_policies() {
    let (dir, path) = tmp_history_path();
    let preserve_options = HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        nul_policy: HistoryNulPolicy::Preserve,
        ..Default::default()
    };
    let truncate_options = HistoryReadOptions {
        nul_policy: HistoryNulPolicy::TruncateAtNul,
        ..preserve_options
    };
    // Product-side expectations for the exact byte sequences sent to the
    // pinned GNU probe; this test does not assert a GNU result.
    struct Fixture {
        bytes: &'static [u8],
        preserved: &'static [&'static [u8]],
        truncated: &'static [&'static [u8]],
    }
    let fixtures = [
        Fixture {
            bytes: b"one\nignored\0tail",
            preserved: &[b"one"],
            truncated: &[b"one"],
        },
        Fixture {
            bytes: b"one\nignored\0tail\n",
            preserved: &[b"one\nignored\0tail"],
            truncated: &[b"one\nignored"],
        },
    ];
    for fixture in fixtures {
        fs::write(&path, fixture.bytes).unwrap();
        let preserved_history = History::read_file_with_options(&path, preserve_options).unwrap();
        assert_eq!(
            preserved_history
                .entries()
                .iter()
                .map(|entry| entry.line_bytes.as_slice())
                .collect::<Vec<_>>(),
            fixture.preserved
        );
        let truncated_history = History::read_file_with_options(&path, truncate_options).unwrap();
        assert_eq!(
            truncated_history
                .entries()
                .iter()
                .map(|entry| entry.line_bytes.as_slice())
                .collect::<Vec<_>>(),
            fixture.truncated
        );
    }
}

#[test]
fn nul_policies_apply_to_range_capped_and_joined_reads() {
    let (dir, path) = tmp_history_path();
    fs::write(
        &path,
        b"#1\0suffix\nalpha\0tail\n\0hidden\nbeta\0tail\n#2\nlast\0tail\n",
    )
    .unwrap();
    for nul_policy in [HistoryNulPolicy::Preserve, HistoryNulPolicy::TruncateAtNul] {
        for multiline in [HistoryMultiline::PerLine, HistoryMultiline::Joined] {
            let options = HistoryReadOptions {
                multiline,
                nul_policy,
                ..Default::default()
            };
            let full = History::read_file_with_options(&path, options).unwrap();
            if nul_policy == HistoryNulPolicy::TruncateAtNul {
                let expected: &[&[u8]] = match multiline {
                    HistoryMultiline::PerLine => &[b"alpha", b"beta", b"last"],
                    HistoryMultiline::Joined => &[b"alpha\n\nbeta", b"last"],
                };
                assert_eq!(
                    full.entries()
                        .iter()
                        .map(|entry| entry.line_bytes.as_slice())
                        .collect::<Vec<_>>(),
                    expected
                );
            }
            let mut uncapped = History::new();
            uncapped
                .load_file_with_options(&path, None, options)
                .unwrap();
            assert_eq!(uncapped.entries(), full.entries());
            for cap in [0, 1, 2, 10] {
                let mut capped = History::new();
                capped
                    .load_file_with_options(&path, Some(cap), options)
                    .unwrap();
                assert!(
                    capped
                        .entries()
                        .iter()
                        .eq(full.entries().iter().skip(full.len().saturating_sub(cap)))
                );
            }
            let range = History::read_file_range_with_options(&path, 0, Some(2), options).unwrap();
            let expected: &[&[u8]] = match (nul_policy, multiline) {
                (HistoryNulPolicy::Preserve, HistoryMultiline::PerLine) => {
                    &[b"alpha\0tail", b"\0hidden"]
                }
                (HistoryNulPolicy::Preserve, HistoryMultiline::Joined) => {
                    &[b"alpha\0tail\n\0hidden"]
                }
                (HistoryNulPolicy::TruncateAtNul, HistoryMultiline::PerLine) => &[b"alpha"],
                (HistoryNulPolicy::TruncateAtNul, HistoryMultiline::Joined) => &[b"alpha"],
            };
            assert_eq!(
                range
                    .entries()
                    .iter()
                    .map(|entry| entry.line_bytes.as_slice())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                range.entries()[0].timestamp.as_deref(),
                Some(if nul_policy == HistoryNulPolicy::Preserve {
                    b"#1\0suffix".as_slice()
                } else {
                    b"#1".as_slice()
                })
            );
            for cap in [None, Some(0), Some(1)] {
                let mut loaded = History::new();
                loaded
                    .load_file_range_with_options(&path, 0, Some(2), cap, options)
                    .unwrap();
                let start = cap.map_or(0, |cap| range.len().saturating_sub(cap));
                assert!(
                    loaded
                        .entries()
                        .iter()
                        .eq(range.entries().iter().skip(start))
                );
            }
            if nul_policy == HistoryNulPolicy::Preserve {
                assert_eq!(
                    full.entries(),
                    History::read_file_with_multiline(&path, multiline)
                        .unwrap()
                        .entries()
                );
                assert_eq!(
                    range.entries(),
                    History::read_file_range_with_multiline(&path, 0, Some(2), multiline)
                        .unwrap()
                        .entries()
                );
            }
        }
    }
}

#[test]
fn gnu_timestamp_text_views_first_nul_or_absent_timestamp() {
    let mut entry = HistoryEntry {
        line_bytes: Vec::new(),
        timestamp: None,
        modified: false,
        undo_list: Vec::new(),
    };
    assert_eq!(entry.gnu_timestamp_text().as_deref(), None);
    assert_eq!(entry.gnu_timestamp_bytes(), None);
    entry.timestamp = Some(b"#123".to_vec());
    assert_eq!(entry.gnu_timestamp_bytes(), Some(b"#123" as &[u8]));
    assert_eq!(entry.gnu_timestamp_text().as_deref(), Some("#123"));
    entry.timestamp = Some(b"#123\0suffix\0more".to_vec());
    assert_eq!(entry.gnu_timestamp_bytes(), Some(b"#123" as &[u8]));
    assert_eq!(entry.gnu_timestamp_text().as_deref(), Some("#123"));
}

#[test]
fn history_entry_timestamp_seconds_parse_decimal_prefixes_and_overflow() {
    let cases = [
        ("#0", Some(0)),
        ("#1700000000", Some(1_700_000_000)),
        ("#+17", Some(17)),
        ("# -17tail", Some(-17)),
        ("# \t+17tail", Some(17)),
        // The C library's number conversion counts the vertical tab as
        // whitespace, so a record whose text carries one after the marker
        // still carries a time.
        ("#\u{b}1700000000", Some(1_700_000_000)),
        ("#\u{b}-17", Some(-17)),
        ("#17tail", Some(17)),
        ("#9223372036854775807", Some(i64::MAX)),
        ("#-9223372036854775808", Some(i64::MIN)),
        ("#9223372036854775808", None),
        ("#-9223372036854775809", None),
        ("#18446744073709551616", None),
        ("#", None),
        ("#+", None),
        ("#not-a-number", None),
        ("1700000000", None),
    ];

    for (timestamp, expected) in cases {
        let entry = HistoryEntry {
            line_bytes: Vec::new(),
            timestamp: Some(timestamp.as_bytes().to_vec()),
            modified: false,
            undo_list: Vec::new(),
        };
        assert_eq!(
            entry.timestamp_seconds(),
            expected,
            "timestamp {timestamp:?}"
        );
    }

    let entry_without_timestamp = HistoryEntry {
        line_bytes: Vec::new(),
        timestamp: None,
        modified: false,
        undo_list: Vec::new(),
    };
    assert_eq!(entry_without_timestamp.timestamp_seconds(), None);
}

#[test]
fn gnu_timestamp_seconds_respects_explicit_comment_marker() {
    let cases = [
        (Some(b"#1700000000" as &[u8]), b'#', 1_700_000_000),
        (Some(b"#1700000000" as &[u8]), b'!', 0),
        (Some(b"#1700000000" as &[u8]), 0, 0),
        (Some(b"! -17tail" as &[u8]), b'!', -17),
        (Some(b"#\x0b1700000000" as &[u8]), b'#', 1_700_000_000),
        (Some(b"#9223372036854775808" as &[u8]), b'#', 0),
        (Some(b"#1700000000\0suffix" as &[u8]), b'#', 1_700_000_000),
        (None, b'#', 0),
    ];

    for (timestamp, comment_char, expected) in cases {
        let entry = HistoryEntry {
            line_bytes: Vec::new(),
            timestamp: timestamp.map(|bytes| bytes.to_vec()),
            modified: false,
            undo_list: Vec::new(),
        };
        assert_eq!(
            entry.gnu_timestamp_seconds(comment_char),
            expected,
            "timestamp {timestamp:?} with comment character {comment_char:?}"
        );
    }
}

#[test]
fn history_file_entries_expose_their_timestamp_seconds() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#0\nepoch\n#1700000000\nlater\n").unwrap();

    let loaded = History::read_file(&path).unwrap();
    assert_eq!(loaded.entries()[0].timestamp_seconds(), Some(0));
    assert_eq!(loaded.entries()[1].timestamp_seconds(), Some(1_700_000_000));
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
fn treats_digits_with_trailing_junk_as_timestamp() {
    // Explicit PerLine: the default read now joins this timestamped fixture
    // same-read (GNU s2).
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#1700000000abc\nfoo\n# not timestamp\n").unwrap();

    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000000abc" as &[u8]), "foo".to_string()),
            (None, "# not timestamp".to_string()),
        ]
    );

    // The joined grouping keeps the block together.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(
            Some(b"#1700000000abc" as &[u8]),
            "foo\n# not timestamp".to_string()
        ),]
    );
}

#[test]
fn recognizes_timestamp_delimiters_before_utf8_decoding() {
    // Explicit PerLine: the default read now joins this timestamped fixture
    // same-read (GNU s2).
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"#123\xff\none\ntwo\n#456\nlast\n").unwrap();

    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(loaded.entries().len(), 3);
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#123\xff" as &[u8])
    );
    assert_eq!(loaded.entries()[0].line_bytes, b"one");
    assert_eq!(loaded.entries()[1].timestamp.as_deref(), None);
    assert_eq!(loaded.entries()[1].line_bytes, b"two");
    assert_eq!(
        loaded.entries()[2].timestamp.as_deref(),
        Some(b"#456" as &[u8])
    );
    assert_eq!(loaded.entries()[2].line_bytes, b"last");

    // The joined grouping keeps the block together.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(joined.entries().len(), 2);
    assert_eq!(joined.entries()[0].line_bytes, b"one\ntwo");
    assert_eq!(
        joined.entries()[1].timestamp.as_deref(),
        Some(b"#456" as &[u8])
    );
    assert_eq!(joined.entries()[1].line_bytes, b"last");

    assert_eq!(
        loaded.entries()[0].gnu_timestamp_bytes(),
        Some(b"#123\xff" as &[u8])
    );
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_text().as_deref(),
        Some("#123\u{fffd}")
    );
    assert_eq!(loaded.entries()[0].timestamp_seconds(), Some(123));
    assert_eq!(loaded.entries()[0].gnu_timestamp_seconds(b'#'), 123);

    let output = dir.path().join("roundtrip");
    loaded
        .write_file_with_options(&output, write_options(true))
        .unwrap();
    assert_eq!(
        fs::read(&output).unwrap(),
        b"#123\xff\none\ntwo\n#456\nlast\n"
    );
    // Explicit PerLine to match `loaded` above; the default now joins (GNU s2).
    let reread = History::read_file_with_multiline(&output, HistoryMultiline::PerLine).unwrap();
    assert_eq!(reread.entries(), loaded.entries());
}

#[test]
fn preserves_non_utf8_timestamp_record_bytes_like_pinned_gnu() {
    // Pinned GNU History 8.3 patch-level-6 probe artifact
    // `b4c839b6345e47229ef0255ecf3e348e` measured this exact fixture:
    // a `#1700000000` record with a trailing `0xff` byte stamps
    // `plain-entry`. This asserts the measured read/write/reread bytes for
    // that fixture only, not general GNU equivalence for other byte values.
    let (dir, path) = tmp_history_path();
    let fixture = b"#1700000000\xff\nplain-entry\n";
    fs::write(&path, fixture).unwrap();

    let loaded = History::read_file(&path).unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert_eq!(loaded.entries()[0].line_bytes, b"plain-entry");
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000\xff" as &[u8])
    );
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_bytes(),
        Some(b"#1700000000\xff" as &[u8])
    );
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_text().as_deref(),
        Some("#1700000000\u{fffd}")
    );
    assert_eq!(loaded.entries()[0].timestamp_seconds(), Some(1_700_000_000));
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_seconds(b'#'),
        1_700_000_000
    );

    let output = dir.path().join("roundtrip");
    loaded
        .write_file_with_options(&output, write_options(true))
        .unwrap();
    assert_eq!(fs::read(&output).unwrap(), fixture);

    let reread = History::read_file(&output).unwrap();
    assert_eq!(reread.entries(), loaded.entries());
}

#[test]
fn preserves_timestamped_history_file_records() {
    let (dir, path) = tmp_history_path();
    fs::write(
        &path,
        "#1700000000\necho one\n# not timestamp\n#1700000001\nprintf two\n",
    )
    .unwrap();

    // Explicit PerLine: the default read now joins this timestamped fixture
    // same-read (GNU s2).
    let mut loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000000" as &[u8]), "echo one".to_string()),
            (None, "# not timestamp".to_string()),
            (Some(b"#1700000001" as &[u8]), "printf two".to_string()),
        ]
    );

    loaded.push("printf three");
    loaded.add_time("#1700000002");
    loaded
        .append_file_with_options(&path, 2, append_options(true))
        .unwrap();
    History::truncate_file(&path, 2).unwrap();

    let truncated = History::read_file(&path).unwrap();
    assert_eq!(
        truncated
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000002" as &[u8]), "printf three".to_string())]
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "#1700000002\nprintf three\n"
    );

    let timestamped = dir.path().join("timestamped");
    loaded
        .write_file_with_options(&timestamped, write_options(true))
        .unwrap();
    assert_eq!(
        fs::read_to_string(timestamped).unwrap(),
        "#1700000000\necho one\n# not timestamp\n#1700000001\nprintf two\n#1700000002\nprintf three\n"
    );
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn full_write_preserves_symlinked_history_path() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target-history");
        fs::write(&target, "target-v1\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        let link = dir.path().join("link-history");
        symlink("target-history", &link).unwrap();

        let mut h = History::new();
        h.push("target-v2");
        h.write_file(&link).unwrap();

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "full write must preserve symlink instead of replacing it"
        );
        assert_eq!(
            fs::read_link(&link).unwrap(),
            std::path::Path::new("target-history")
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "target-v2\n");
        assert_eq!(fs::read_to_string(&link).unwrap(), "target-v2\n");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600,
            "full rewrite through symlink keeps the target owner-only"
        );
    }
}

#[test]
#[cfg(unix)]
fn rewrite_permission_policy_only_preserves_existing_symlink_targets() {
    use history::HistoryWriteOptions;
    use std::os::unix::fs::{PermissionsExt, symlink};

    assert!(!HistoryWriteOptions::default().preserve_symlink_target_mode);
    for linked in [false, true] {
        for preserve in [false, true] {
            // Full write (with and without timestamps), emptying truncation,
            // and suffix truncation all share the replacement policy.
            for operation in 0..4 {
                let dir = tempfile::tempdir().unwrap();
                let target = dir.path().join("target");
                fs::write(&target, b"one\ntwo\n").unwrap();
                fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
                let link = dir.path().join("link");
                let path = if linked {
                    symlink("target", &link).unwrap();
                    &link
                } else {
                    &target
                };
                let options = write_options_preserving_mode(preserve);
                let expected: &[u8] = match operation {
                    0 | 1 => {
                        let mut history = History::new();
                        history.push("replacement");
                        history.add_time("#123");
                        if operation == 0 {
                            history.write_file_with_options(path, options).unwrap();
                            b"replacement\n"
                        } else {
                            history
                                .write_file_with_options(path, write_options_with(options, true))
                                .unwrap();
                            b"#123\nreplacement\n"
                        }
                    }
                    _ => {
                        History::truncate_file_with_options(path, operation - 2, options).unwrap();
                        if operation == 2 { b"" } else { b"two\n" }
                    }
                };
                assert_eq!(fs::read(&target).unwrap(), expected);
                let expected_mode = if linked && preserve { 0o644 } else { 0o600 };
                assert_eq!(
                    fs::metadata(&target).unwrap().permissions().mode() & 0o7777,
                    expected_mode
                );
                if linked {
                    assert_eq!(
                        fs::read_link(&link).unwrap(),
                        std::path::Path::new("target")
                    );
                }
                assert_eq!(
                    fs::read_dir(dir.path()).unwrap().count(),
                    if linked { 2 } else { 1 }
                );
            }
        }
    }
}

#[test]
#[cfg(unix)]
fn write_permission_opt_in_keeps_missing_symlink_target_owner_only() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    let link = dir.path().join("link");
    symlink("target", &link).unwrap();
    let mut history = History::new();
    history.push("new");
    history
        .write_file_with_options(&link, write_options_preserving_mode(true))
        .unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"new\n");
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o7777,
        0o600
    );
    assert_eq!(
        fs::read_link(&link).unwrap(),
        std::path::Path::new("target")
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn write_and_truncate_preserve_relative_symlink_chains() {
    // A full write keeps both links and rewrites the target.
    {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            use std::path::PathBuf;
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("target-history");
            fs::write(&target, "target-v1\n").unwrap();
            let intermediate = dir.path().join("intermediate-history");
            symlink("target-history", &intermediate).unwrap();
            let link = dir.path().join("link-history");
            symlink("intermediate-history", &link).unwrap();

            let mut history = History::new();
            history.push("target-v2");
            history.write_file(&link).unwrap();

            assert!(
                fs::symlink_metadata(&link)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert!(
                fs::symlink_metadata(&intermediate)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(
                fs::read_link(&link).unwrap(),
                PathBuf::from("intermediate-history")
            );
            assert_eq!(
                fs::read_link(&intermediate).unwrap(),
                PathBuf::from("target-history")
            );
            assert_eq!(fs::read_to_string(target).unwrap(), "target-v2\n");
        }
    }
    // Truncation keeps the chain too.
    {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("target-history");
            fs::write(&target, "one\ntwo\nthree\n").unwrap();
            let intermediate = dir.path().join("intermediate-history");
            symlink("target-history", &intermediate).unwrap();
            let link = dir.path().join("link-history");
            symlink("intermediate-history", &link).unwrap();

            History::truncate_file(&link, 2).unwrap();

            assert!(
                fs::symlink_metadata(&link)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert!(
                fs::symlink_metadata(&intermediate)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(fs::read_to_string(target).unwrap(), "two\nthree\n");
        }
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn write_and_truncate_obey_configured_symlink_hop_limit() {
    // A full write follows the configured number of hops.
    {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("target-history");
            fs::write(&target, "old\n").unwrap();
            let intermediate = dir.path().join("intermediate-history");
            symlink("target-history", &intermediate).unwrap();
            let link = dir.path().join("link-history");
            symlink("intermediate-history", &link).unwrap();

            assert_eq!(
                HistoryWriteOptions::default().maximum_symlink_hops.get(),
                40
            );
            let mut history = History::new();
            history.push("new");
            let two_hops = write_options_with_hops(2);
            history.write_file_with_options(&link, two_hops).unwrap();
            assert_eq!(fs::read_to_string(&target).unwrap(), "new\n");

            let one_hop = write_options_with_hops(1);
            assert_eq!(
                history
                    .write_file_with_options(&link, one_hop)
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::InvalidInput
            );
            assert_eq!(fs::read_to_string(&target).unwrap(), "new\n");
            assert_eq!(
                fs::read_link(&link).unwrap(),
                std::path::Path::new("intermediate-history")
            );
            assert_eq!(
                fs::read_link(&intermediate).unwrap(),
                std::path::Path::new("target-history")
            );
        }
    }
    // Truncation follows the same hop policy.
    {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("target-history");
            fs::write(&target, "one\ntwo\nthree\n").unwrap();
            let intermediate = dir.path().join("intermediate-history");
            symlink("target-history", &intermediate).unwrap();
            let link = dir.path().join("link-history");
            symlink("intermediate-history", &link).unwrap();

            let one_hop = write_options_with_hops(1);
            assert_eq!(
                History::truncate_file_with_options(&link, 2, one_hop)
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::InvalidInput
            );
            assert_eq!(fs::read_to_string(&target).unwrap(), "one\ntwo\nthree\n");

            let two_hops = write_options_with_hops(2);
            History::truncate_file_with_options(&link, 2, two_hops).unwrap();
            assert_eq!(fs::read_to_string(&target).unwrap(), "two\nthree\n");
            assert_eq!(
                fs::read_link(&link).unwrap(),
                std::path::Path::new("intermediate-history")
            );
            assert_eq!(
                fs::read_link(&intermediate).unwrap(),
                std::path::Path::new("target-history")
            );
        }
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn truncate_file_uses_resolved_path_beyond_os_symlink_limit() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        use std::path::PathBuf;

        const LINK_COUNT: usize = 41;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target-history");
        fs::write(&target, "one\ntwo\nthree\n").unwrap();

        let mut next = PathBuf::from("target-history");
        let mut links = Vec::with_capacity(LINK_COUNT);
        for index in (0..LINK_COUNT).rev() {
            let name = PathBuf::from(format!("link-{index}"));
            let link = dir.path().join(&name);
            symlink(&next, &link).unwrap();
            links.push((link, next));
            next = name;
        }

        let options = write_options_with_hops(LINK_COUNT);
        History::truncate_file_with_options(dir.path().join("link-0"), 2, options).unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "two\nthree\n");
        for (link, expected_target) in links {
            assert_eq!(fs::read_link(link).unwrap(), expected_target);
        }
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn full_write_rejects_symlink_loops_without_replacing_links() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        use std::path::PathBuf;
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        symlink("second", &first).unwrap();
        symlink("first", &second).unwrap();

        let mut history = History::new();
        history.push("new");
        let error = history.write_file(&first).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert!(
            fs::symlink_metadata(&first)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            fs::symlink_metadata(&second)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_link(&first).unwrap(), PathBuf::from("second"));
        assert_eq!(fs::read_link(&second).unwrap(), PathBuf::from("first"));
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks and /dev/null")]
fn symlinked_special_history_discards_and_preserves_link() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("history");
        symlink("/dev/null", &link).unwrap();

        let mut h = History::new();
        h.push("hello");
        h.write_file(&link).unwrap();
        h.append_file(&link, 0).unwrap();
        assert!(
            History::truncate_file(&link, 10).is_err(),
            "truncate of a non-regular destination must error like GNU"
        );

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "special-file writes must preserve the symlink"
        );
        assert!(!dir.path().join("history.tmp").exists());
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires /dev/null and symlinks")]
fn non_regular_history_reads_error_like_gnu() {
    use std::io::ErrorKind;
    let (dir, path) = tmp_history_path();
    fs::write(&path, "one\ntwo\n").unwrap();

    // Regular positive control for all four read/load paths.
    assert_eq!(History::read_file(&path).unwrap().len(), 2);
    assert_eq!(History::read_file_range(&path, 0, None).unwrap().len(), 2);
    let mut loaded = History::new();
    loaded.load_file(&path, None).unwrap();
    assert_eq!(loaded.len(), 2);
    let mut ranged = History::new();
    ranged.load_file_range(&path, 0, None, None).unwrap();
    assert_eq!(ranged.len(), 2);

    // Non-regular reads reject like GNU (EINVAL) instead of loading as empty.
    for result in [
        History::read_file("/dev/null").map(|history| history.len()),
        History::read_file_range("/dev/null", 0, None).map(|history| history.len()),
        History::read_file_range("/dev/null", 0, Some(1)).map(|history| history.len()),
    ] {
        let err = result.expect_err("reading /dev/null must error like GNU");
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
    }
    let mut history = History::new();
    history.push("kept");
    assert_eq!(
        history
            .load_file("/dev/null", None)
            .expect_err("loading /dev/null must error")
            .kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(history.len(), 1, "failed load must keep existing entries");
    assert_eq!(
        history
            .load_file_range("/dev/null", 0, None, None)
            .expect_err("range loading /dev/null must error")
            .kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(history.len(), 1, "failed range load must keep entries");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let link = dir.path().join("link-history");
        symlink(&path, &link).unwrap();
        assert_eq!(History::read_file(&link).unwrap().len(), 2);
        assert_eq!(History::read_file_range(&link, 0, None).unwrap().len(), 2);
        let mut linked = History::new();
        linked.load_file(&link, None).unwrap();
        assert_eq!(linked.len(), 2);
        let mut linked_range = History::new();
        linked_range.load_file_range(&link, 0, None, None).unwrap();
        assert_eq!(linked_range.len(), 2);

        let null_link = dir.path().join("null-history");
        symlink("/dev/null", &null_link).unwrap();
        assert!(
            History::read_file(&null_link).is_err(),
            "reading through a symlink to a special file must error"
        );
        assert!(
            fs::symlink_metadata(&null_link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "failed read must preserve the symlink"
        );
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires /dev/null")]
fn truncate_non_regular_destination_errors() {
    assert!(
        History::truncate_file("/dev/null", 10).is_err(),
        "truncate of /dev/null must error like GNU history_truncate_file"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("history");
        symlink("/dev/null", &link).unwrap();
        assert!(
            History::truncate_file(&link, 10).is_err(),
            "truncate through a symlink to a special file must error"
        );
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "failed truncate must preserve the symlink"
        );
    }
}

#[test]
fn reads_history_file_ranges_and_controls_timestamp_writes() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#1700000000\none\n#1700000001\ntwo\nthree\n").unwrap();

    // The range bounds count physical command lines: "one", "two" and
    // "three". Explicit PerLine keeps the per-line view; the default now
    // joins timestamped ranges same-read (GNU s2).
    let ranged =
        History::read_file_range_with_multiline(&path, 1, Some(3), HistoryMultiline::PerLine)
            .unwrap();
    assert_eq!(
        ranged
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000001" as &[u8]), "two".to_string()),
            (None, "three".to_string()),
        ]
    );

    let single =
        History::read_file_range_with_multiline(&path, 1, Some(2), HistoryMultiline::PerLine)
            .unwrap();
    assert_eq!(
        single
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000001" as &[u8]), "two".to_string())]
    );

    let to_end =
        History::read_file_range_with_multiline(&path, 1, None, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        to_end
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["two".to_string(), "three".to_string()]
    );

    let reversed_range = History::read_file_range_with_options(
        &path,
        1,
        Some(0),
        HistoryReadOptions {
            range_policy: HistoryRangePolicy::Sushline,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        reversed_range
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["two".to_string(), "three".to_string()]
    );

    // The joined grouping applies to the selected lines.
    let joined =
        History::read_file_range_with_multiline(&path, 1, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000001" as &[u8]), "two\nthree".to_string())]
    );

    let no_timestamps = dir.path().join("no-timestamps");
    ranged
        .write_file_with_options(&no_timestamps, write_options(false))
        .unwrap();
    assert_eq!(fs::read_to_string(no_timestamps).unwrap(), "two\nthree\n");
}

#[test]
fn finite_ranges_preserve_carriers_and_grouping_at_crlf_boundaries() {
    let (dir, path) = tmp_history_path();
    // Blanks count toward the bound, consecutive timestamps do not, and
    // the final unterminated fragment is never a command line.
    fs::write(
        &path,
        b"#1\r\n\r\nA\r\n\r\nB\r\n#2\r\n#3\r\n\r\nC\r\n\r\nD\r\nfragment",
    )
    .unwrap();
    type Entries = &'static [(&'static str, Option<&'static [u8]>)];
    let cases: &[(usize, Option<usize>, Entries, Entries)] = &[
        (0, Some(1), &[], &[("", None)]),
        (
            0,
            Some(3),
            &[("A", Some(b"#1" as &[u8]))],
            &[("A", Some(b"#1" as &[u8]))],
        ),
        // The #1 carrier A was discarded. The block must still use
        // timestamped Joined rules: trim boundary blanks, do not inherit
        // the timestamp, and emit an empty entry only for a one-line cut.
        (2, Some(2), &[], &[("", None)]),
        (2, Some(4), &[("B", None)], &[("B", None)]),
        (
            2,
            Some(8),
            &[("B", None), ("C", Some(b"#3" as &[u8])), ("D", None)],
            &[("B", None), ("C\n\nD", Some(b"#3" as &[u8]))],
        ),
        (
            4,
            Some(6),
            &[("C", Some(b"#3" as &[u8]))],
            &[("C", Some(b"#3" as &[u8]))],
        ),
        (
            5,
            Some(7),
            &[("C", Some(b"#3" as &[u8]))],
            &[("C", Some(b"#3" as &[u8]))],
        ),
        (6, Some(6), &[], &[("", None)]),
        (
            5,
            Some(8),
            &[("C", Some(b"#3" as &[u8])), ("D", None)],
            &[("C\n\nD", Some(b"#3" as &[u8]))],
        ),
        (8, Some(9), &[], &[]),
        (7, Some(0), &[("D", None)], &[("D", None)]),
        (7, None, &[("D", None)], &[("D", None)]),
    ];
    for &(from, to, per_line, joined) in cases {
        for (mode, expected) in [
            (HistoryMultiline::PerLine, per_line),
            (HistoryMultiline::Joined, joined),
        ] {
            let history = History::read_file_range_with_multiline(&path, from, to, mode).unwrap();
            let actual: Vec<_> = history
                .entries()
                .iter()
                .map(|entry| (entry.line().into_owned(), entry.timestamp.as_deref()))
                .collect();
            let expected: Vec<_> = expected
                .iter()
                .map(|&(line, timestamp)| (line.to_owned(), timestamp))
                .collect();
            assert_eq!(actual, expected, "{from}..{to:?} {mode:?}");
        }
    }
}

#[test]
fn finite_timestamped_ranges_discard_carriers_but_not_block_grouping() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"#1\nold\n\n\nB\n\n#2\n#3\n\nC\n\n#4\nfragment").unwrap();
    type Entries = &'static [(&'static str, Option<&'static [u8]>)];
    let cases: &[(usize, usize, Entries, Entries)] = &[
        (1, 3, &[], &[]), // Multiple blanks do not make a timestamped entry.
        (1, 5, &[("B", None)], &[("B", None)]),
        (
            1,
            8,
            &[("B", None), ("C", Some(b"#3" as &[u8]))],
            &[("B", None), ("C", Some(b"#3" as &[u8]))],
        ),
        (
            5,
            8,
            &[("C", Some(b"#3" as &[u8]))],
            &[("C", Some(b"#3" as &[u8]))],
        ),
        (8, 9, &[], &[]), // Empty trailing block and unterminated fragment.
    ];
    for &(from, to, per_line, joined) in cases {
        for (mode, expected) in [
            (HistoryMultiline::PerLine, per_line),
            (HistoryMultiline::Joined, joined),
        ] {
            let history =
                History::read_file_range_with_multiline(&path, from, Some(to), mode).unwrap();
            let actual: Vec<_> = history
                .entries()
                .iter()
                .map(|entry| (entry.line().into_owned(), entry.timestamp.as_deref()))
                .collect();
            let expected: Vec<_> = expected
                .iter()
                .map(|&(line, timestamp)| (line.to_owned(), timestamp))
                .collect();
            assert_eq!(actual, expected, "{from}..{to} {mode:?}");
        }
    }
}

#[test]
fn finite_plain_joined_ranges_keep_blanks_and_later_timestamp_text() {
    let (dir, path) = tmp_history_path();
    // A blank first line selects plain format, even when the selected
    // range starts at a later timestamp-shaped command line.
    fs::write(&path, b"\r\nA\r\n#2\r\n\r\nB\r\nfragment").unwrap();
    for (from, to, expected) in [
        (1, 3, Some("A\n#2")),
        (2, 2, Some("#2")),
        (3, 4, Some("")),
        (1, 5, Some("A\n#2\n\nB")),
        (4, 9, Some("B")),
        (5, 9, None),
    ] {
        let history = History::read_file_range_with_multiline(
            &path,
            from,
            Some(to),
            HistoryMultiline::Joined,
        )
        .unwrap();
        let actual: Vec<_> = history
            .entries()
            .iter()
            .map(|entry| (entry.line().into_owned(), entry.timestamp.as_deref()))
            .collect();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|line| (line.to_owned(), None))
            .collect();
        assert_eq!(actual, expected, "{from}..{to}");
    }
}

#[test]
fn suffix_timestamped_ranges_preserve_carriers_and_grouping() {
    let (dir, path) = tmp_history_path();
    type Entries = &'static [(&'static str, Option<&'static [u8]>)];
    let cases: &[(usize, Entries, Entries)] = &[
        // Skipping only a blank leaves the first command's carrier intact.
        (
            1,
            &[
                ("old", Some(b"#1" as &[u8])),
                ("B", None),
                ("C", None),
                ("D", Some(b"#3" as &[u8])),
                ("E", None),
            ],
            &[
                ("old\n\nB\n\nC", Some(b"#1" as &[u8])),
                ("D\n\nE", Some(b"#3" as &[u8])),
            ],
        ),
        // Skipping the old carrier must not turn its block into plain grouping.
        (
            2,
            &[
                ("B", None),
                ("C", None),
                ("D", Some(b"#3" as &[u8])),
                ("E", None),
            ],
            &[("B\n\nC", None), ("D\n\nE", Some(b"#3" as &[u8]))],
        ),
        // Consecutive markers at the selected boundary replace the old carrier.
        (
            6,
            &[("D", Some(b"#3" as &[u8])), ("E", None)],
            &[("D\n\nE", Some(b"#3" as &[u8]))],
        ),
        (
            7,
            &[("D", Some(b"#3" as &[u8])), ("E", None)],
            &[("D\n\nE", Some(b"#3" as &[u8]))],
        ),
        (8, &[("E", None)], &[("E", None)]),
        (10, &[], &[]), // An open-ended blank-only block creates no entry.
        (11, &[], &[]), // EOF fragment is ignored, including beyond EOF.
        (20, &[], &[]),
        (usize::MAX, &[], &[]),
    ];
    for newline in ["\n", "\r\n"] {
        let contents = "#1\n\nold\n\nB\n\nC\n#2\n#3\n\nD\n\nE\n\n#4\nfragment";
        fs::write(&path, contents.replace('\n', newline)).unwrap();
        for &(from, per_line, joined) in cases {
            for to in [None, Some(0), Some(from - 1)] {
                for (mode, expected) in [
                    (HistoryMultiline::PerLine, per_line),
                    (HistoryMultiline::Joined, joined),
                ] {
                    let history = if to.is_none() {
                        History::read_file_range_with_multiline(&path, from, to, mode).unwrap()
                    } else {
                        History::read_file_range_with_options(
                            &path,
                            from,
                            to,
                            HistoryReadOptions {
                                multiline: mode,
                                range_policy: HistoryRangePolicy::Sushline,
                                ..Default::default()
                            },
                        )
                        .unwrap()
                    };
                    let actual: Vec<_> = history
                        .entries()
                        .iter()
                        .map(|entry| (entry.line().into_owned(), entry.timestamp.as_deref()))
                        .collect();
                    let expected: Vec<_> = expected
                        .iter()
                        .map(|&(line, timestamp)| (line.to_owned(), timestamp))
                        .collect();
                    assert_eq!(actual, expected, "{from}..{to:?} {mode:?} {newline:?}");
                }
            }
        }
    }
}

#[test]
fn suffix_plain_ranges_preserve_blanks_and_timestamp_text() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"\r\nA\r\n#2\r\n\r\nB\r\n\r\nfragment").unwrap();
    for (from, per_line, joined) in [
        (2, vec!["#2", "B"], vec!["#2\n\nB\n"]),
        (3, vec!["B"], vec!["\nB\n"]),
        (5, vec![], vec![""]),
        (6, vec![], vec![]),
        (20, vec![], vec![]),
        (usize::MAX, vec![], vec![]),
    ] {
        for to in [None, Some(0), Some(from - 1)] {
            for (mode, expected) in [
                (HistoryMultiline::PerLine, per_line.clone()),
                (HistoryMultiline::Joined, joined.clone()),
            ] {
                let history = if to.is_none() {
                    History::read_file_range_with_multiline(&path, from, to, mode).unwrap()
                } else {
                    History::read_file_range_with_options(
                        &path,
                        from,
                        to,
                        HistoryReadOptions {
                            multiline: mode,
                            range_policy: HistoryRangePolicy::Sushline,
                            ..Default::default()
                        },
                    )
                    .unwrap()
                };
                let actual: Vec<_> = history
                    .entries()
                    .iter()
                    .map(|entry| (entry.line().into_owned(), entry.timestamp.as_deref()))
                    .collect();
                let expected: Vec<_> = expected
                    .into_iter()
                    .map(|line| (line.to_owned(), None))
                    .collect();
                assert_eq!(actual, expected, "{from}..{to:?} {mode:?}");
            }
        }
    }
}

#[test]
fn range_policy_matches_the_pinned_gnu_readline_8_3_p6_matrix() {
    // Exact entry projections asserted by the history range probe in ci.yml,
    // not measurements against an arbitrary installed GNU version.
    use HistoryMultiline::{Joined, PerLine};
    use HistoryRangePolicy::{GnuReadline83, Sushline};
    assert_eq!(HistoryReadOptions::default().range_policy, GnuReadline83);
    let (dir, path) = tmp_history_path();
    let check = |multiline, from, to, sushline: &[&str], gnu: &[&str]| {
        for (range_policy, expected) in [(Sushline, sushline), (GnuReadline83, gnu)] {
            let options = HistoryReadOptions {
                multiline,
                range_policy,
                ..Default::default()
            };
            let read =
                History::read_file_range_with_options(&path, from, Some(to), options).unwrap();
            let label = format!("{multiline:?} {range_policy:?} ({from},{to})");
            assert_eq!(
                read.entries().iter().map(|e| e.line()).collect::<Vec<_>>(),
                expected,
                "{label}"
            );
            if range_policy == GnuReadline83 {
                let convenience =
                    History::read_file_range_with_multiline(&path, from, Some(to), multiline)
                        .unwrap();
                assert_eq!(read.entries(), convenience.entries(), "{label}");
                // Fresh defaults carry wt=false, so default ranges stay PerLine
                // even for leading-stamped files (GNU s3); they match explicit
                // PerLine only.
                if multiline == PerLine {
                    let simple = History::read_file_range(&path, from, Some(to)).unwrap();
                    assert_eq!(read.entries(), simple.entries(), "{label}");
                }
            }
            for cap in [None, Some(1)] {
                let mut loaded = History::new();
                loaded
                    .load_file_range_with_options(&path, from, Some(to), cap, options)
                    .unwrap();
                let start = read.len().saturating_sub(cap.unwrap_or(usize::MAX));
                assert!(
                    loaded
                        .entries()
                        .iter()
                        .eq(read.entries().iter().skip(start)),
                    "{label}"
                );
                if range_policy == GnuReadline83 {
                    let mut convenience = History::new();
                    convenience
                        .load_file_range_with_multiline(&path, from, Some(to), cap, multiline)
                        .unwrap();
                    assert_eq!(loaded.entries(), convenience.entries(), "{label}");
                    // Fresh default loads carry wt=false and ml=0, so they stay
                    // PerLine; they match explicit PerLine only.
                    if multiline == PerLine {
                        let mut simple = History::new();
                        simple.load_file_range(&path, from, Some(to), cap).unwrap();
                        assert_eq!(loaded.entries(), simple.entries(), "{label}");
                    }
                }
            }
        }
    };

    fs::write(&path, "#1700000000\nA0\nA1\n#1700000001\nB0\nB1\nB2\n").unwrap();
    check(PerLine, 0, 3, &["A0", "A1", "B0"], &["A0", "A1", "B0"]);
    check(Joined, 0, 3, &["A0\nA1", "B0"], &["A0\nA1", "B0"]);
    check(PerLine, 0, 0, &["A0"], &[]);
    check(PerLine, 2, 2, &["B0"], &[]);
    check(PerLine, 2, 1, &["B0", "B1", "B2"], &[]);
    check(PerLine, 5, 9, &[], &[]);
    check(PerLine, 3, 9, &["B1", "B2"], &["B1", "B2"]);
    // Joined grouping applies to Sushline's equal-position selection too.
    let joined_equal = History::read_file_range_with_options(
        &path,
        3,
        Some(3),
        HistoryReadOptions {
            multiline: Joined,
            range_policy: Sushline,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        joined_equal
            .entries()
            .iter()
            .map(|e| e.line())
            .collect::<Vec<_>>(),
        vec!["B1"]
    );

    fs::write(&path, "C0\nC1\nC2\nC3\n").unwrap();
    check(Joined, 0, 3, &["C0\nC1\nC2"], &["C0\nC1\nC2"]);
    check(PerLine, 0, 0, &["C0"], &["C0"]);
    check(PerLine, 2, 2, &["C2"], &["C2"]);
    check(PerLine, 2, 1, &["C2", "C3"], &["C2"]);
    check(PerLine, 4, 9, &[], &[]);
    check(PerLine, 2, 9, &["C2", "C3"], &["C2", "C3"]);

    fs::write(&path, "A0\n#1700000000\nB0\n").unwrap();
    check(
        PerLine,
        0,
        3,
        &["A0", "#1700000000", "B0"],
        &["A0", "#1700000000", "B0"],
    );

    for (contents, joined_suffix, joined_from_blank) in [
        (
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
            vec!["A1", "B0\nB1"],
            vec!["A1", "B0\nB1"],
        ),
        (
            "A0\n\nA1\nB0\nB1\n",
            vec!["A1\nB0\nB1"],
            vec!["\nA1\nB0\nB1"],
        ),
    ] {
        fs::write(&path, contents).unwrap();
        for multiline in [PerLine, Joined] {
            let forward: &[&str] = if multiline == PerLine {
                &["A0", "A1"]
            } else {
                &["A0\n\nA1"]
            };
            let blank: &[&str] = if multiline == PerLine { &[] } else { &[""] };
            let suffix: &[&str] = if multiline == PerLine {
                &["A1", "B0", "B1"]
            } else {
                &joined_suffix
            };
            check(multiline, 0, 3, forward, forward);
            check(multiline, 1, 1, blank, blank);
            check(multiline, 2, 1, suffix, &["A1"]);
            let from_blank: &[&str] = if multiline == PerLine {
                suffix
            } else {
                &joined_from_blank
            };
            check(multiline, 1, 0, from_blank, blank);
            check(multiline, 1, 2, blank, blank);
        }
    }
}

#[test]
fn range_policy_does_not_change_full_file_imports_or_explicit_suffixes() {
    let (dir, path) = tmp_history_path();
    for contents in [
        "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
        "A0\n\nA1\nB0\nB1\n",
    ] {
        fs::write(&path, contents).unwrap();
        for multiline in [HistoryMultiline::PerLine, HistoryMultiline::Joined] {
            let sushline = HistoryReadOptions {
                multiline,
                range_policy: HistoryRangePolicy::Sushline,
                ..Default::default()
            };
            let gnu = HistoryReadOptions {
                multiline,
                range_policy: HistoryRangePolicy::GnuReadline83,
                ..Default::default()
            };
            assert_eq!(
                HistoryReadOptions::default().range_policy,
                HistoryRangePolicy::GnuReadline83
            );
            let full = History::read_file_with_options(&path, sushline).unwrap();
            assert_eq!(
                History::read_file_with_options(&path, gnu)
                    .unwrap()
                    .entries(),
                full.entries()
            );
            for cap in [None, Some(0), Some(1)] {
                let mut expected = History::new();
                expected.push("existing");
                let mut loaded = expected.clone();
                expected
                    .load_file_with_options(&path, cap, sushline)
                    .unwrap();
                loaded.load_file_with_options(&path, cap, gnu).unwrap();
                assert_eq!(loaded.entries(), expected.entries());
            }
            for from in [0, 1, 2, 5] {
                let expected =
                    History::read_file_range_with_options(&path, from, None, sushline).unwrap();
                let read = History::read_file_range_with_options(&path, from, None, gnu).unwrap();
                assert_eq!(read.entries(), expected.entries());
                let convenience =
                    History::read_file_range_with_multiline(&path, from, None, multiline).unwrap();
                assert_eq!(convenience.entries(), expected.entries());
            }
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
    }
}

#[test]
fn range_bounds_match_the_measured_gnu_range_call() {
    // Measured against GNU's own range call: the bounds count the file's
    // command lines and the selected lines are grouped afterwards, so a
    // range can end with a partial block. The oracle job measures the same
    // against the pinned release, and there the pinned release's own range
    // call answers and selects the same command lines.
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#1700000000\nA0\nA1\n#1700000001\nB0\nB1\nB2\n").unwrap();

    // The bounds count the command lines A0, A1 and B0: the TO bound is
    // exclusive, so B1 is outside the range. Explicit PerLine keeps the
    // per-line view; the default now joins this timestamped range (GNU s2).
    let per_line =
        History::read_file_range_with_multiline(&path, 0, Some(3), HistoryMultiline::PerLine)
            .unwrap();
    assert_eq!(
        per_line
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["A0".to_string(), "A1".to_string(), "B0".to_string()]
    );

    // The joined grouping applies to the selected lines, so the first
    // block is whole and the second one is partial.
    let joined =
        History::read_file_range_with_multiline(&path, 0, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["A0\nA1".to_string(), "B0".to_string()]
    );

    // A range that starts inside a block selects the rest of that block
    // alone, and the block that follows it as a partial one.
    let partial =
        History::read_file_range_with_multiline(&path, 1, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        partial
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["A1".to_string(), "B0".to_string()]
    );
}

#[test]
fn joined_blank_only_ranges_preserve_one_untimestamped_entry() {
    let dir = tempfile::tempdir().unwrap();
    for (name, contents) in [
        (
            "timestamped",
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
        ),
        ("plain", "A0\n\nA1\nB0\nB1\n"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        for to in [1, 2] {
            let per_line = History::read_file_range_with_multiline(
                &path,
                1,
                Some(to),
                HistoryMultiline::PerLine,
            )
            .unwrap();
            assert!(per_line.entries().is_empty(), "{name}: to={to}");
            let joined = History::read_file_range_with_multiline(
                &path,
                1,
                Some(to),
                HistoryMultiline::Joined,
            )
            .unwrap();
            assert_eq!(joined.entries().len(), 1, "{name}: to={to}");
            assert!(joined.entries()[0].line_bytes.is_empty(), "{name}: to={to}");
            assert_eq!(joined.entries()[0].timestamp, None, "{name}: to={to}");
        }
    }

    let mut loaded = History::new();
    loaded
        .load_file_range_with_multiline(
            dir.path().join("timestamped"),
            1,
            Some(2),
            None,
            HistoryMultiline::Joined,
        )
        .unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert!(loaded.entries()[0].line_bytes.is_empty());
    assert_eq!(loaded.entries()[0].timestamp, None);
}

#[test]
fn timestamped_joined_ranges_do_not_create_entries_for_multiple_blanks() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#1700000000\nA0\n\n\nA1\n").unwrap();
    let joined =
        History::read_file_range_with_multiline(&path, 1, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert!(joined.entries().is_empty());
}

#[test]
fn explicit_sushline_range_edges_at_blank_physical_lines() {
    let dir = tempfile::tempdir().unwrap();
    let lines = |path: &std::path::Path, from, to, multiline| {
        History::read_file_range_with_options(
            path,
            from,
            Some(to),
            HistoryReadOptions {
                multiline,
                range_policy: HistoryRangePolicy::Sushline,
                ..Default::default()
            },
        )
        .unwrap()
        .entries()
        .iter()
        .map(|entry| entry.line().into_owned())
        .collect::<Vec<_>>()
    };

    // Per-line selection at blank physical lines.
    for (name, contents, after_blank, from_blank_to_eof) in [
        (
            "timestamped",
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
            "A1",
            vec!["A1", "B0", "B1"],
        ),
        ("plain", "C0\n\nC1\nC2\n", "C1", vec!["C1", "C2"]),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        assert!(
            lines(&path, 1, 1, HistoryMultiline::PerLine).is_empty(),
            "{name}: equal blank-line bound"
        );
        assert_eq!(
            lines(&path, 1, 3, HistoryMultiline::PerLine),
            vec![after_blank],
            "{name}: forward from blank"
        );
        assert_eq!(
            lines(&path, 1, 0, HistoryMultiline::PerLine),
            from_blank_to_eof,
            "{name}: reversed bounds from blank"
        );
        assert_eq!(
            lines(&path, 2, 1, HistoryMultiline::PerLine),
            from_blank_to_eof,
            "{name}: reversed bounds ending at blank"
        );
        assert_eq!(
            lines(&path, 2, 2, HistoryMultiline::PerLine),
            vec![after_blank],
            "{name}: equal nonblank bound"
        );
    }

    // Joined grouping at the same edges.
    for (name, contents, reversed_to_eof) in [
        (
            "timestamped",
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
            vec!["A1", "B0\nB1"],
        ),
        ("plain", "A0\n\nA1\nB0\nB1\n", vec!["A1\nB0\nB1"]),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        let blank = vec![""];
        assert_eq!(
            lines(&path, 1, 1, HistoryMultiline::Joined),
            blank,
            "{name}: equal blank-line bound"
        );
        assert_eq!(
            lines(&path, 1, 2, HistoryMultiline::Joined),
            blank,
            "{name}: exclusive TO leaves blank only"
        );
        assert_eq!(
            lines(&path, 2, 1, HistoryMultiline::Joined),
            reversed_to_eof,
            "{name}: TO blank"
        );
        let from_blank = if name == "plain" {
            vec!["\nA1\nB0\nB1"]
        } else {
            reversed_to_eof
        };
        assert_eq!(
            lines(&path, 1, 0, HistoryMultiline::Joined),
            from_blank,
            "{name}: FROM blank"
        );
    }
}

#[test]
fn range_bounds_count_physical_command_lines() {
    // FROM/TO bounds count physical command lines, including blanks; timestamp
    // records are metadata and do not count. The fixture has three nonempty
    // commands and one blank line across two timestamped blocks.
    let (dir, path) = tmp_history_path();
    fs::write(
        &path,
        "#1700000000\nline one\n\nline two\n#1700000001\nnext\n",
    )
    .unwrap();

    // The blank is at physical line index 1, so "line two" is at range index 2.
    let second = History::read_file_range(&path, 2, Some(3)).unwrap();
    assert_eq!(
        second
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(None, "line two".to_string())]
    );

    let third = History::read_file_range(&path, 3, Some(4)).unwrap();
    assert_eq!(
        third
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000001" as &[u8]), "next".to_string())]
    );

    // Equal bounds select the command line at FROM under explicit Sushline
    // selection, and a TO below FROM leaves the range open to the end of the
    // file.
    let sushline = HistoryReadOptions {
        range_policy: HistoryRangePolicy::Sushline,
        ..Default::default()
    };
    let equal = History::read_file_range_with_options(&path, 2, Some(2), sushline).unwrap();
    assert_eq!(
        equal
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(None, "line two".to_string())]
    );

    let reversed = History::read_file_range_with_options(&path, 2, Some(1), sushline).unwrap();
    assert_eq!(
        reversed
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (None, "line two".to_string()),
            (Some(b"#1700000001" as &[u8]), "next".to_string())
        ]
    );

    // The joined grouping applies to the selected lines, so the blank inside
    // the selected physical range remains inside the grouped entry.
    let joined =
        History::read_file_range_with_multiline(&path, 0, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(
            Some(b"#1700000000" as &[u8]),
            "line one\n\nline two".to_string()
        )]
    );

    let partial =
        History::read_file_range_with_multiline(&path, 1, Some(4), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        partial
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (None, "line two".to_string()),
            (Some(b"#1700000001" as &[u8]), "next".to_string()),
        ]
    );

    // Truncation counts all physical LF-delimited lines, including timestamps.
    History::truncate_file(&path, 1).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "next\n");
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
fn late_timestamp_line_is_command_text_in_an_untimestamped_file() {
    // The pinned GNU History 8.3 full-file and range probes both read this
    // input's late timestamp-looking line as command text: the first physical
    // line selects the file format.
    let (dir, path) = tmp_history_path();
    fs::write(&path, "A0\n#1700000000\nB0\n").unwrap();

    let loaded = History::read_file(&path).unwrap();
    // Keep the full-file result available for the pinned CI comparison.
    println!("RUST_BASELINE|entry_count={}", loaded.entries().len());
    for (index, entry) in loaded.entries().iter().enumerate() {
        println!(
            "RUST_BASELINE|entry_{index}={}",
            entry.line().replace('\n', "\\n")
        );
    }
    let expected = vec![
        (None, "A0".to_string()),
        (None, "#1700000000".to_string()),
        (None, "B0".to_string()),
    ];
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        expected
    );

    let ranged = History::read_file_range(&path, 0, Some(3)).unwrap();
    assert_eq!(
        ranged
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        expected
    );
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
fn history_markers_match_only_ascii() {
    let mut history = History::new();
    history.push("echo old");
    let policy = HistoryExpansionPolicy::default();
    let expand = |markers: &str, input: &[u8]| {
        expand_history(
            input,
            &history,
            HistoryChars::parse(markers),
            &policy,
            |_| false,
        )
    };

    // The event prefix.
    for (markers, input, expected) in [
        ("!^#", "!!", "echo old"),
        ("@^#", "@@", "echo old"),
        ("ġ^#", "!!", "!!"),
        ("ġ^#", "ġġ", "ġġ"),
    ] {
        assert_eq!(
            expand(markers, input.as_bytes()).unwrap(),
            expected.as_bytes(),
            "markers {markers:?}, input {input:?}"
        );
    }
    assert!(get_history_event(b"!!", &history, HistoryChars::parse("ġ^#"), &policy).is_err());

    // The quick-substitution marker.
    for (markers, input, expected) in [
        ("!^#", "^old^new^", "echo new"),
        ("!#", "#old#new#", "echo new"),
        ("!ģ", "#old#new#", "#old#new#"),
        ("!ģ", "ģoldģnewģ", "ģoldģnewģ"),
    ] {
        assert_eq!(
            expand(markers, input.as_bytes()).unwrap(),
            expected.as_bytes(),
            "markers {markers:?}, input {input:?}"
        );
    }

    // The comment marker.
    for (markers, input, expected) in [
        ("!^#", b"# !!".as_slice(), b"# !!".as_slice()),
        ("!^ģ", b"# !!", b"# echo old"),
        // A Latin-1 character must not match the same-valued raw input byte.
        ("!^£", b"\xa3 !!", b"\xa3 echo old"),
        ("!^£", "£ !!".as_bytes(), "£ echo old".as_bytes()),
    ] {
        assert_eq!(
            expand(markers, input).unwrap(),
            expected,
            "markers {markers:?}, input {input:?}"
        );
    }
}

#[test]
fn timestamped_reads_strip_leading_blanks_and_drop_blank_only_gaps() {
    let (dir, path) = tmp_history_path();

    // Leading blank after a timestamp is stripped like Bash.
    std::fs::write(&path, "#1700000000\n\nfoo\n#1700000001\nbar\n").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000000" as &[u8]), "foo".to_string()),
            (Some(b"#1700000001" as &[u8]), "bar".to_string()),
        ]
    );
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000000" as &[u8]), "foo".to_string()),
            (Some(b"#1700000001" as &[u8]), "bar".to_string()),
        ]
    );

    // A gap of only blank lines between timestamps drops the phantom entry.
    std::fs::write(&path, "#1700000000\n\n\n#1700000001\nfoo\n").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000001" as &[u8]), "foo".to_string()),]
    );
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000001" as &[u8]), "foo".to_string()),]
    );

    // Internal and trailing blanks are still preserved by the joined grouping.
    std::fs::write(&path, "#1700000000\nline one\n\nline two\n").unwrap();
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(joined.entries()[0].line_bytes, b"line one\n\nline two");

    // Explicit PerLine drops the blank line and splits the block; the
    // default now joins it (GNU s2).
    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(loaded.entries().len(), 2);
    assert_eq!(loaded.entries()[0].line_bytes, b"line one");
    assert_eq!(loaded.entries()[1].line_bytes, b"line two");
}

#[test]
fn ignores_unterminated_trailing_fragment_like_gnu() {
    let (dir, path) = tmp_history_path();

    // Newline-terminated controls load every line.
    std::fs::write(&path, "one\ntwo\n").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["one".to_string(), "two".to_string()]
    );

    // A trailing fragment without LF is ignored; completed lines stay.
    std::fs::write(&path, "one\ntwo").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["one".to_string()]
    );

    // A single unterminated line loads nothing.
    std::fs::write(&path, "two").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert!(loaded.entries().is_empty());

    // Timestamped control keeps one entry per physical line with explicit
    // PerLine (the default now joins this fixture same-read, GNU s2).
    std::fs::write(&path, "#123\none\ntwo\n").unwrap();
    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#123" as &[u8]), "one".to_string()),
            (None, "two".to_string()),
        ]
    );

    // The joined grouping joins the multiline entry.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#123" as &[u8]), "one\ntwo".to_string()),]
    );

    // An unterminated trailing line drops out of the delimited entry.
    std::fs::write(&path, "#123\none\ntwo").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#123" as &[u8]), "one".to_string()),]
    );
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#123" as &[u8]), "one".to_string()),]
    );
}

#[test]
fn full_file_blank_line_modes_preserve_current_grouping_policy() {
    let dir = tempfile::tempdir().unwrap();
    let fixtures = [
        (
            "timestamped",
            "#1700000000\n\nA\n#1700000001\n\n\n#1700000002\nB\n\n",
            vec!["A", "B"],
            vec!["A", "B\n"],
        ),
        (
            "plain",
            "\nA\n\n\nB\n\n\nC\n\n",
            vec!["A", "B", "C"],
            vec!["\nA\n\n\nB\n\n\nC\n"],
        ),
    ];

    for (name, contents, per_line, joined) in fixtures {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        for (mode, expected) in [
            (HistoryMultiline::PerLine, per_line),
            (HistoryMultiline::Joined, joined),
        ] {
            let history = History::read_file_with_multiline(&path, mode).unwrap();
            let lines = history
                .entries()
                .iter()
                .map(|entry| entry.line().into_owned())
                .collect::<Vec<_>>();
            assert_eq!(lines, expected, "{name} {mode:?}");
        }
    }
}

#[test]
fn full_file_crlf_import_matches_measured_grouping_and_timestamps() {
    let dir = tempfile::tempdir().unwrap();
    type Fixture<'a> = (&'a str, &'a [u8], &'a [&'a [u8]], &'a [&'a [u8]]);
    let fixtures: &[Fixture<'_>] = &[
        (
            "plain",
            b"A0\r\nA1\r\nB0\r\n",
            &[b"A0", b"A1", b"B0"],
            &[b"A0\nA1\nB0"],
        ),
        (
            "timestamped",
            b"#1700000000\r\nA0\r\nA1\r\n#1700000001\r\nB0\r\nB1\r\n",
            &[b"A0", b"A1", b"B0", b"B1"],
            &[b"A0\nA1", b"B0\nB1"],
        ),
    ];
    for &(name, contents, per_line, joined) in fixtures {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        for (mode, expected) in [
            (HistoryMultiline::PerLine, per_line),
            (HistoryMultiline::Joined, joined),
        ] {
            let history = History::read_file_with_multiline(&path, mode).unwrap();
            let entries = history.entries();
            assert_eq!(
                entries
                    .iter()
                    .map(|e| e.line_bytes.as_slice())
                    .collect::<Vec<_>>(),
                expected,
                "{name} {mode:?}"
            );
            if name == "timestamped" {
                let second = if mode == HistoryMultiline::PerLine {
                    2
                } else {
                    1
                };
                assert_eq!(
                    entries[0].timestamp.as_deref(),
                    Some(b"#1700000000" as &[u8])
                );
                assert_eq!(
                    entries[second].timestamp.as_deref(),
                    Some(b"#1700000001" as &[u8])
                );
            }
        }
    }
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
fn explicit_options_reads_ignore_stored_comment_char() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, b"plain-first\n#1700000000\nhash-later\n").unwrap();
    let mut history = History::new();
    history.set_comment_char(b'!');
    // Default load with '!' treats '#' lines as content with generated '!'.
    history.load_file(&path, None).unwrap();
    assert_eq!(history.entries().len(), 3);
    assert!(history.entries().iter().all(|entry| {
        entry
            .timestamp
            .as_deref()
            .is_some_and(|stamp| stamp.first() == Some(&b'!'))
    }));
    // Explicit marker selection ignores the stored value.
    let explicit_hash = HistoryReadOptions {
        timestamp_marker: Some(b'#'),
        ..Default::default()
    };
    let before = current_unix_seconds_for_marker_tests();
    let full = History::read_file_with_options(&path, explicit_hash).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(full.entries().len(), 2);
    assert_eq!(full.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(full.entries()[0].timestamp.as_deref(), b'#', before, after);
    assert_eq!(
        full.entries()[1].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    let implicit = History::read_file_with_options(&path, HistoryReadOptions::default()).unwrap();
    assert_eq!(implicit.entries().len(), 3);
    assert!(
        implicit
            .entries()
            .iter()
            .all(|entry| entry.timestamp.is_none())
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
