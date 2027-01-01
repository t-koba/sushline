use super::super::*;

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
