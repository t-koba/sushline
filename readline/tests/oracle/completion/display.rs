//! Visible filename display, coloring, and stat-marker completion cases.

use super::*;

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_visible_filename_stats_for_tested_types() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    // Bash 5.3 PTY runtime evidence (record e5a1d1fc120e49798bd7529883774a92):
    // with possible-filename-completions, mark-directories off, and
    // colored-stats off, visible-stats marks only these tested fixture types.
    let cwd = tempfile::tempdir().expect("temp cwd");
    fs::create_dir(cwd.path().join("alpha-dir")).expect("mkdir directory fixture");
    fs::write(cwd.path().join("alpha-file"), "").expect("write regular-file fixture");
    let executable = cwd.path().join("alpha-exec");
    fs::write(&executable, "").expect("write executable fixture");
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))
        .expect("chmod executable fixture");
    symlink(cwd.path().join("alpha-file"), cwd.path().join("alpha-link"))
        .expect("symlink to regular-file fixture");
    fs::write(cwd.path().join("alpha-extra"), "").expect("write regular-file fixture");

    let keys = b"al\x0f\r";
    let env = [("LS_COLORS", "")];
    let binding = r#""\C-o": possible-filename-completions
set completion-query-items 999
set mark-directories off
set colored-stats off"#;
    let prompt = format!("{READY_PROMPT}al");

    for (visible_stats, should_mark) in [(None, false), (Some("off"), false), (Some("on"), true)] {
        let inputrc = visible_stats.map_or_else(
            || binding.to_string(),
            |value| format!("{binding}\nset visible-stats {value}"),
        );
        let bash =
            run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, &env, cwd.path());
        let sushline =
            run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, &env, cwd.path());

        let expected_row: Vec<String> = if should_mark {
            [
                "alpha-dir/",
                "alpha-exec*",
                "alpha-extra",
                "alpha-file",
                "alpha-link@",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect()
        } else {
            [
                "alpha-dir",
                "alpha-exec",
                "alpha-extra",
                "alpha-file",
                "alpha-link",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect()
        };
        let expected_rows = vec![expected_row];
        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            assert_eq!(
                visible_completion_listing_tokens(output, &prompt, 80),
                expected_rows,
                "complete visible-stat listing for {implementation}, visible-stats={visible_stats:?}: {output:?}"
            );
            for (name, marker) in [
                ("alpha-dir", Some('/')),
                ("alpha-exec", Some('*')),
                ("alpha-link", Some('@')),
                ("alpha-extra", None),
                ("alpha-file", None),
            ] {
                assert!(
                    output.contains(name),
                    "missing candidate {name:?}, implementation={implementation}, visible-stats={visible_stats:?}\n{output}"
                );
                for possible_marker in ['/', '*', '@'] {
                    let rendered = format!("{name}{possible_marker}");
                    assert_eq!(
                        output.contains(&rendered),
                        should_mark && marker == Some(possible_marker),
                        "unexpected marker state for {rendered:?}, implementation={implementation}, visible-stats={visible_stats:?}\n{output}"
                    );
                }
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_colored_filename_stats_for_tested_types() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn run_pair(keys: &[u8], inputrc: &str, ls_colors: Option<&str>) -> (String, String) {
        if let Some(ls_colors) = ls_colors {
            let env = [("LS_COLORS", ls_colors)];
            (
                run_bash_readline_with_inputrc_file_and_env(keys, inputrc, &env),
                run_sushline_harness_with_inputrc_and_env(keys, inputrc, &env),
            )
        } else {
            (
                run_bash_readline_with_inputrc_file_and_env_removing(
                    keys,
                    inputrc,
                    &[],
                    &["LS_COLORS"],
                ),
                run_sushline_harness_with_inputrc_and_env_removing(
                    keys,
                    inputrc,
                    &[],
                    &["LS_COLORS"],
                ),
            )
        }
    }

    fn assert_color(output: &str, name: &str, code: &str, suffix: &str) {
        let expected = format!("\x1b[{code}m{name}\x1b[0m{suffix}");
        assert!(
            output.contains(&expected),
            "missing {expected:?} in {output:?}"
        );
    }

    fn assert_colored_executable_marker(output: &str, code: &str) {
        let colored_name = format!("\x1b[{code}malpha-exec\x1b[0m");
        let start = output
            .find(&colored_name)
            .unwrap_or_else(|| panic!("missing {colored_name:?} in {output:?}"));
        let after_reset = &output[start + colored_name.len()..];
        let after_terminal_clear = after_reset.strip_prefix("\x1b[K").unwrap_or(after_reset);
        assert!(
            after_terminal_clear.starts_with('*'),
            "executable marker must follow the filename SGR reset, outside colored text: {output:?}"
        );
    }

    fn assert_directory_color(output: &str, code: &str) {
        let colored_name = format!("\x1b[{code}malpha-dir\x1b[0m");
        let start = output
            .find(&colored_name)
            .unwrap_or_else(|| panic!("missing {colored_name:?} in {output:?}"));
        let after_reset = &output[start + colored_name.len()..];
        let after_terminal_clear = after_reset.strip_prefix("\x1b[K").unwrap_or(after_reset);
        assert!(
            after_terminal_clear.starts_with('/'),
            "directory slash must follow the filename reset, outside SGR text: {output:?}"
        );
        assert!(
            !output.contains(&format!("\x1b[{code}malpha-dir/\x1b[0m")),
            "directory slash must not be colored: {output:?}"
        );
    }

    fn assert_plain(output: &str, name: &str) {
        assert!(output.contains(name), "missing {name:?} in {output:?}");
        for code in ["31", "32", "35", "36", "01;32", "01;34", "01;36"] {
            assert!(
                !output.contains(&format!("\x1b[{code}m{name}\x1b[0m")),
                "unexpected {code:?} style on {name:?}: {output:?}"
            );
        }
    }

    fn assert_fallbacks(output: &str) {
        assert_directory_color(output, "01;34");
        assert_color(output, "alpha-exec", "01;32", "");
        assert_color(output, "alpha-link", "01;36", "");
        assert_plain(output, "alpha-file");
    }

    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir(dir.path().join("alpha-dir")).expect("mkdir fixture");
    fs::write(dir.path().join("alpha-file"), "").expect("write fixture");
    let executable = dir.path().join("alpha-exec");
    fs::write(&executable, "").expect("write executable fixture");
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))
        .expect("chmod executable fixture");
    symlink(dir.path().join("alpha-file"), dir.path().join("alpha-link")).expect("symlink fixture");
    fs::write(dir.path().join("alpha-extra"), "").expect("write regular-file fixture");

    let typed = format!("{}/al\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/al", dir.path().display());
    let expected_listing_rows = |visible_stats: bool| {
        let executable = if visible_stats {
            "alpha-exec*"
        } else {
            "alpha-exec"
        };
        let link = if visible_stats {
            "alpha-link@"
        } else {
            "alpha-link"
        };
        vec![vec![
            "alpha-dir/".to_owned(),
            executable.to_owned(),
            "alpha-extra".to_owned(),
            "alpha-file".to_owned(),
            link.to_owned(),
        ]]
    };
    let assert_listing_rows = |output: &str, context: &str, visible_stats: bool| {
        assert_eq!(
            visible_completion_listing_tokens(output, &listing_prompt, 80),
            expected_listing_rows(visible_stats),
            "complete colored-stat listing for {context}: {output:?}"
        );
    };
    let binding = "\"\\C-o\": possible-filename-completions\nset completion-query-items 999";
    let enabled = format!("{binding}\nset colored-stats on");
    let explicit = "di=35:fi=31:ex=32:ln=36";

    let (bash, sushline) = run_pair(typed.as_bytes(), &enabled, Some(explicit));
    assert_listing_rows(&bash, "Bash", false);
    assert_listing_rows(&sushline, "Sushline", false);
    for output in [&bash, &sushline] {
        assert_directory_color(output, "35");
        assert_color(output, "alpha-file", "31", "");
        assert_color(output, "alpha-exec", "32", "");
        assert_color(output, "alpha-link", "36", "");
    }

    // Bash 5.3 PTY runtime evidence for this regular-file case only: the
    // common prefix is highlighted before the remaining filename keeps fi=31.
    let prefix_dir = tempfile::tempdir().expect("tempdir");
    for name in ["alpha-one", "alpha-two", "alpha-three"] {
        fs::write(prefix_dir.path().join(name), "").expect("write prefix fixture");
    }
    let prefix_typed = format!("{}/al\x0f\r", prefix_dir.path().display());
    let prefix_inputrc = "\"\\C-o\": possible-filename-completions\nset completion-query-items 999\nset colored-stats on\nset colored-completion-prefix on";
    let prefix_env = [("LS_COLORS", "fi=31")];
    let bash = run_bash_readline_with_inputrc_file_and_env(
        prefix_typed.as_bytes(),
        prefix_inputrc,
        &prefix_env,
    );
    let sushline = run_sushline_harness_with_inputrc_and_env(
        prefix_typed.as_bytes(),
        prefix_inputrc,
        &prefix_env,
    );
    let prefix_prompt = format!("{READY_PROMPT}{}/al", prefix_dir.path().display());
    let expected_prefix_rows = vec![vec![
        "alpha-one".to_owned(),
        "alpha-three".to_owned(),
        "alpha-two".to_owned(),
    ]];
    assert_eq!(
        visible_completion_listing_tokens(&bash, &prefix_prompt, 80),
        expected_prefix_rows,
        "complete colored-prefix listing for Bash: {bash:?}"
    );
    assert_eq!(
        visible_completion_listing_tokens(&sushline, &prefix_prompt, 80),
        expected_prefix_rows,
        "complete colored-prefix listing for Sushline: {sushline:?}"
    );
    for output in [&bash, &sushline] {
        assert!(
            output.contains("\x1b[01;35malpha-\x1b[0m"),
            "missing highlighted full shared prefix in {output:?}"
        );
        for suffix in ["one", "three", "two"] {
            assert!(
                output.contains(&format!("\x1b[31m{suffix}\x1b[0m")),
                "file type color must remain on suffix {suffix:?}: {output:?}"
            );
        }
    }
    assert!(
        !sushline.contains("\x1b[31malpha-"),
        "file style must not override prefix highlight: {sushline:?}"
    );

    // Runtime-only Bash 5.3 oracle for this exact regular-file duplicate: the
    // final fi assignment wins; no other duplicate token is covered here.
    let duplicate_colors = "fi=31:fi=32";
    let (bash, sushline) = run_pair(typed.as_bytes(), &enabled, Some(duplicate_colors));
    assert_listing_rows(&bash, "Bash", false);
    assert_listing_rows(&sushline, "Sushline", false);
    for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
        assert_color(output, "alpha-file", "32", "");
        assert!(
            !output.contains("\x1b[31malpha-file\x1b[0m"),
            "earlier fi assignment unexpectedly won ({implementation}): {output:?}"
        );
    }

    // Runtime-only Bash 5.3 oracle for a symlink to this regular-file fixture:
    // ln=target takes the target's tested fi style, without emitting `target`.
    let (bash, sushline) = run_pair(typed.as_bytes(), &enabled, Some("ln=target:fi=31"));
    assert_listing_rows(&bash, "Bash", false);
    assert_listing_rows(&sushline, "Sushline", false);
    for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
        assert_color(output, "alpha-link", "31", "");
        assert!(
            !output.contains("\x1b[targetm"),
            "LS_COLORS target token leaked into SGR ({implementation}): {output:?}"
        );
    }

    let colored_and_visible = format!("{binding}\nset colored-stats on\nset visible-stats on");
    let (bash, sushline) = run_pair(typed.as_bytes(), &colored_and_visible, Some(explicit));
    assert_listing_rows(&bash, "Bash", true);
    assert_listing_rows(&sushline, "Sushline", true);
    for output in [&bash, &sushline] {
        assert_colored_executable_marker(output, "32");
    }

    // colored-stats defaults off. Explicit off has the same behavior even
    // when LS_COLORS supplies styles for every tested kind.
    for inputrc in [
        binding.to_string(),
        format!("{binding}\nset colored-stats off"),
    ] {
        let (bash, sushline) = run_pair(typed.as_bytes(), &inputrc, Some(explicit));
        assert_listing_rows(&bash, "Bash", false);
        assert_listing_rows(&sushline, "Sushline", false);
        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            for name in [
                "alpha-dir/",
                "alpha-file",
                "alpha-exec",
                "alpha-extra",
                "alpha-link",
            ] {
                assert_plain(output, name);
            }
            assert!(
                !["31", "32", "35", "36"]
                    .iter()
                    .any(|code| output.contains(&format!("\x1b[{code}m"))),
                "colored-stats off emitted candidate SGR ({implementation}): {output:?}"
            );
        }
    }

    // Bash 5.3 PTY runtime observations: absent and empty LS_COLORS use the
    // tested default styles; a missing type entry falls back independently.
    for ls_colors in [None, Some("")] {
        let (bash, sushline) = run_pair(typed.as_bytes(), &enabled, ls_colors);
        assert_listing_rows(&bash, "Bash", false);
        assert_listing_rows(&sushline, "Sushline", false);
        assert_fallbacks(&bash);
        assert_fallbacks(&sushline);
    }

    let (bash, sushline) = run_pair(typed.as_bytes(), &enabled, Some("fi=31"));
    assert_listing_rows(&bash, "Bash", false);
    assert_listing_rows(&sushline, "Sushline", false);
    for output in [&bash, &sushline] {
        assert_directory_color(output, "01;34");
        assert_color(output, "alpha-file", "31", "");
        assert_color(output, "alpha-exec", "01;32", "");
        assert_color(output, "alpha-link", "01;36", "");
    }

    let (bash, sushline) = run_pair(typed.as_bytes(), &enabled, Some("di=35"));
    assert_listing_rows(&bash, "Bash", false);
    assert_listing_rows(&sushline, "Sushline", false);
    for output in [&bash, &sushline] {
        assert_directory_color(output, "35");
        assert_plain(output, "alpha-file");
        assert_color(output, "alpha-exec", "01;32", "");
        assert_color(output, "alpha-link", "01;36", "");
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_regular_file_suffix_colors() {
    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Regular-file suffix colors were measured on Readline 8.3 p6");
        return;
    }

    let cwd = tempfile::tempdir().expect("temp cwd");
    for name in ["alpha.bell\x07", "alpha.tar.gz", "alpha.txt"] {
        fs::write(cwd.path().join(name), b"").expect("write regular-file fixture");
    }
    let keys = b"al\x0f\r";
    let inputrc = r#""\C-o": possible-filename-completions
set colored-stats on"#;
    // The later, shorter suffix wins for alpha.tar.gz; alpha.txt uses fi.
    // The caret key matches a raw BEL, which the listing still spells ^G.
    let env = [("LS_COLORS", "*.tar.gz=33:*.gz=32:*^G=33:fi=31")];
    let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(keys, inputrc, &env, cwd.path());
    let sushline =
        run_sushline_harness_with_inputrc_and_env_in_dir(keys, inputrc, &env, cwd.path());
    let listing_prompt = format!("{READY_PROMPT}al");
    for (implementation, output) in [("Bash", &bash), ("Sushline", &sushline)] {
        assert_eq!(
            visible_completion_listing_tokens(output, &listing_prompt, 80),
            [["alpha.bell^G", "alpha.tar.gz", "alpha.txt"]],
            "complete regular-file listing for {implementation}: {output:?}"
        );
        for (name, code) in [
            ("alpha.bell^G", "33"),
            ("alpha.tar.gz", "32"),
            ("alpha.txt", "31"),
        ] {
            let expected = format!("\x1b[{code}m{name}\x1b[0m");
            assert!(
                output.contains(&expected),
                "missing {expected:?} for {implementation}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(output).as_deref(),
            Some("al"),
            "accepted line for {implementation}: {output:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_colored_fifo_and_socket_stats() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::net::UnixListener;

    require_oracle_host();

    let dir = tempfile::tempdir().expect("tempdir");
    let fifo = dir.path().join("alpha-fifo");
    let fifo_c = CString::new(fifo.as_os_str().as_bytes()).expect("fifo path");
    // SAFETY: the path is a NUL-terminated temporary fixture path and the
    // mode is a valid permission mask; the FIFO is removed with the tempdir.
    assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
    let socket_path = dir.path().join("alpha-sock");
    let _listener = UnixListener::bind(&socket_path).expect("bind socket");

    let typed = format!("{}/al\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/al", dir.path().display());
    let expected_line = format!("{}/al", dir.path().display());
    let binding = "\"\\C-o\": possible-filename-completions\nset completion-query-items 999\nset colored-stats on";
    let explicit = "pi=35:so=36";

    fn assert_color(output: &str, name: &str, code: &str) {
        let expected = format!("\x1b[{code}m{name}\x1b[0m");
        assert!(
            output.contains(&expected),
            "missing {expected:?} in {output:?}"
        );
    }

    fn assert_marker_outside(output: &str, name: &str, code: &str, marker: char) {
        let colored = format!("\x1b[{code}m{name}\x1b[0m");
        let start = output
            .find(&colored)
            .unwrap_or_else(|| panic!("missing {colored:?} in {output:?}"));
        let after = &output[start + colored.len()..];
        let after_clear = after.strip_prefix("\x1b[K").unwrap_or(after);
        assert!(
            after_clear.starts_with(marker),
            "marker {marker:?} must follow the SGR reset, outside colored text: {output:?}"
        );
        assert!(
            !output.contains(&format!("\x1b[{code}m{name}{marker}\x1b[0m")),
            "marker must not be colored: {output:?}"
        );
    }

    let env = [("LS_COLORS", explicit)];
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), binding, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), binding, &env);
    let expected_rows = vec![vec!["alpha-fifo".to_owned(), "alpha-sock".to_owned()]];
    for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
        assert_eq!(
            visible_completion_listing_tokens(output, &listing_prompt, 80),
            expected_rows,
            "complete colored fifo/socket listing for {implementation}: {output:?}"
        );
        assert_color(output, "alpha-fifo", "35");
        assert_color(output, "alpha-sock", "36");
        assert_eq!(
            accepted_line(output),
            Some(expected_line.clone()),
            "accepted line for {implementation}: {output:?}"
        );
    }
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "fifo/socket accepted line differs\nBash: {bash:?}\nSushline: {sushline:?}"
    );

    let visible = format!("{binding}\nset visible-stats on");
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), &visible, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), &visible, &env);
    let expected_visible = vec![vec!["alpha-fifo|".to_owned(), "alpha-sock=".to_owned()]];
    for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
        assert_eq!(
            visible_completion_listing_tokens(output, &listing_prompt, 80),
            expected_visible,
            "visible fifo/socket listing for {implementation}: {output:?}"
        );
        assert_marker_outside(output, "alpha-fifo", "35", '|');
        assert_marker_outside(output, "alpha-sock", "36", '=');
        assert_eq!(
            accepted_line(output),
            Some(expected_line.clone()),
            "accepted line with visible-stats for {implementation}: {output:?}"
        );
    }
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "visible fifo/socket accepted line differs\nBash: {bash:?}\nSushline: {sushline:?}"
    );

    for ls_colors in [None, Some("")] {
        let (bash, sushline) = match ls_colors {
            Some(ls) => {
                let env = [("LS_COLORS", ls)];
                (
                    run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), binding, &env),
                    run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), binding, &env),
                )
            }
            None => (
                run_bash_readline_with_inputrc_file_and_env_removing(
                    typed.as_bytes(),
                    binding,
                    &[],
                    &["LS_COLORS"],
                ),
                run_sushline_harness_with_inputrc_and_env_removing(
                    typed.as_bytes(),
                    binding,
                    &[],
                    &["LS_COLORS"],
                ),
            ),
        };
        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            assert_eq!(
                visible_completion_listing_tokens(output, &listing_prompt, 80),
                expected_rows,
                "fallback fifo/socket listing for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
            assert_color(output, "alpha-fifo", "33");
            assert_color(output, "alpha-sock", "01;35");
            assert_eq!(
                accepted_line(output),
                Some(expected_line.clone()),
                "fallback accepted line for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "fallback accepted line differs, LS_COLORS={ls_colors:?}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_color_ln_target_special_files() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{FileTypeExt, symlink};
    use std::os::unix::net::UnixListener;

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Special ln=target colors were measured on Readline 8.3 p6");
        return;
    }

    let char_device = std::path::Path::new("/dev/null");
    if !fs::symlink_metadata(char_device)
        .is_ok_and(|metadata| metadata.file_type().is_char_device())
    {
        eprintln!("Skipping character-device target: /dev/null is not a character device");
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let fifo_target = dir.path().join("target-fifo");
    let fifo_c = CString::new(fifo_target.as_os_str().as_bytes()).expect("fifo path");
    // SAFETY: the path is a NUL-terminated temporary fixture path and the
    // mode is a valid permission mask; the FIFO is removed with the tempdir.
    assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
    let socket_target = dir.path().join("target-socket");
    let _listener = UnixListener::bind(&socket_target).expect("bind socket target");

    for (target, name) in [
        (char_device, "match-char"),
        (fifo_target.as_path(), "match-fifo"),
        (socket_target.as_path(), "match-socket"),
    ] {
        symlink(target, dir.path().join(name)).expect("create target symlink");
    }

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/match-", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let inputrc =
        "\"\\C-o\": possible-filename-completions\nset colored-stats on\nset visible-stats on";
    let env = [("LS_COLORS", "ln=target:pi=35:so=36:cd=33")];
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
    let expected_rows = vec![vec![
        "match-char@".to_owned(),
        "match-fifo@".to_owned(),
        "match-socket@".to_owned(),
    ]];

    for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
        assert_eq!(
            visible_completion_listing_tokens(output, &listing_prompt, 80),
            expected_rows,
            "complete ln=target special-file listing for {implementation}: {output:?}"
        );
        for (name, code) in [
            ("match-char", "33"),
            ("match-fifo", "35"),
            ("match-socket", "36"),
        ] {
            let colored = format!("\x1b[{code}m{name}\x1b[0m");
            let after = output
                .split_once(&colored)
                .unwrap_or_else(|| panic!("missing {colored:?} for {implementation}: {output:?}"))
                .1;
            assert!(
                after
                    .strip_prefix("\x1b[K")
                    .unwrap_or(after)
                    .starts_with('@'),
                "the symlink marker must follow the reset, outside colored text for {implementation}: {output:?}"
            );
            assert!(
                !output.contains(&format!("\x1b[{code}m{name}@\x1b[0m")),
                "the symlink marker must not be colored for {implementation}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(output),
            Some(expected_line.clone()),
            "accepted line for {implementation}: {output:?}"
        );
    }
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "special ln=target accepted line differs\nBash: {bash:?}\nSushline: {sushline:?}"
    );
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_color_ln_target_absent_socket_builtin() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::FileTypeExt;
    use std::os::unix::net::UnixListener;

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Absent-class ln=target colors were measured on Readline 8.3 p6");
        return;
    }

    let char_device = std::path::Path::new("/dev/null");
    if !fs::symlink_metadata(char_device)
        .is_ok_and(|metadata| metadata.file_type().is_char_device())
    {
        eprintln!("Skipping character-device target: /dev/null is not a character device");
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("target-exec"), b"").expect("write target");
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            dir.path().join("target-exec"),
            fs::Permissions::from_mode(0o755),
        )
        .expect("chmod target");
    }
    fs::write(dir.path().join("target-file"), b"").expect("write target");
    let fifo_target = dir.path().join("target-fifo");
    let fifo_c = CString::new(fifo_target.as_os_str().as_bytes()).expect("fifo path");
    // SAFETY: the path is a NUL-terminated temporary fixture path and the
    // mode is a valid permission mask; the FIFO is removed with the tempdir.
    assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
    let socket_target = dir.path().join("target-socket");
    let _listener = UnixListener::bind(&socket_target).expect("bind socket target");

    for (target, name) in [
        ("target-exec", "match-exec"),
        ("target-file", "match-file"),
        (fifo_target.to_str().expect("utf-8 fixture"), "match-fifo"),
        (socket_target.to_str().expect("utf-8 fixture"), "match-sock"),
        ("/dev/null", "match-char"),
    ] {
        std::os::unix::fs::symlink(target, dir.path().join(name)).expect("create target symlink");
    }

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/match-", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let inputrc =
        "\"\\C-o\": possible-filename-completions\nset colored-stats on\nset visible-stats on";
    let env = [("LS_COLORS", "ln=target")];
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
    let expected_rows = vec![vec![
        "match-char@".to_owned(),
        "match-exec@".to_owned(),
        "match-fifo@".to_owned(),
        "match-file@".to_owned(),
        "match-sock@".to_owned(),
    ]];

    fn assert_unstyled(output: &str, name: &str) {
        // The listing ends every row with a reset; a styled row opens an SGR
        // span immediately before the name, while an unstyled row carries no
        // SGR prefix at all.
        let needle = format!("{name}\x1b[0m");
        assert!(
            output.contains(&needle),
            "missing unstyled {name:?} row in {output:?}"
        );
        let mut rest = output;
        let mut plain = false;
        while let Some(pos) = rest.find(needle.as_str()) {
            let before = &rest[..pos];
            let styled = before.rfind('\x1b').is_some_and(|esc| {
                let tail = &before[esc..];
                tail.starts_with("\x1b[")
                    && tail[2..].strip_suffix('m').is_some_and(|params| {
                        params.chars().all(|c| c.is_ascii_digit() || c == ';')
                    })
            });
            plain |= !styled;
            rest = &rest[pos + needle.len()..];
        }
        assert!(plain, "no unstyled {name:?} row in {output:?}");
    }

    for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
        assert_eq!(
            visible_completion_listing_tokens(output, &listing_prompt, 80),
            expected_rows,
            "absent-class ln=target listing for {implementation}: {output:?}"
        );
        for (name, code) in [
            ("match-exec", "01;32"),
            ("match-fifo", "33"),
            ("match-sock", "01;35"),
            ("match-char", "01;33"),
        ] {
            assert_symlink_marker_outside(output, name, code);
        }
        assert_unstyled(output, "match-file");
        assert_eq!(
            accepted_line(output),
            Some(expected_line.clone()),
            "accepted line for {implementation}: {output:?}"
        );
    }
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "absent-class ln=target accepted line differs\nBash: {bash:?}\nSushline: {sushline:?}"
    );
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_color_ln_target_directory_symlink_stats() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Directory-target ln=target colors were measured on Readline 8.3 p6");
        return;
    }

    // Host-PTY probe17 matrix: with visible-stats on, GNU lists a symlink
    // to a directory as `name@` (never `/@`), in every LS_COLORS variant;
    // the mark-directories slash stays while `@` is off.
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir(dir.path().join("target-dir")).expect("mkdir target");
    fs::write(dir.path().join("target-exec"), b"").expect("write target");
    fs::set_permissions(
        dir.path().join("target-exec"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("chmod target");
    fs::create_dir(dir.path().join("match-dir")).expect("mkdir control");
    symlink("target-dir", dir.path().join("match-dirlink")).expect("dirlink fixture");
    symlink("target-exec", dir.path().join("match-execlink")).expect("execlink fixture");
    symlink("missing-target", dir.path().join("match-dangling")).expect("dangling fixture");

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/match-", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let inputrc = "\"\\C-o\": possible-filename-completions\nset completion-query-items 999\nset page-completions off\nset colored-stats on\nset visible-stats on";
    let expected_rows = vec![vec![
        "match-dangling@".to_owned(),
        "match-dir/".to_owned(),
        "match-dirlink@".to_owned(),
        "match-execlink@".to_owned(),
    ]];

    // Explicit link style: every symlink keeps only `@`, the plain
    // directory keeps `/`, and no `/` ever joins the `@`.
    let env = [("LS_COLORS", "ln=36")];
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
    for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
        assert_eq!(
            visible_completion_listing_tokens(output, &listing_prompt, 80),
            expected_rows,
            "directory-symlink listing for {implementation}: {output:?}"
        );
        for name in ["match-dirlink", "match-execlink", "match-dangling"] {
            assert_colored_marker_outside(output, name, "36", '@');
        }
        assert_colored_marker_outside(output, "match-dir", "01;34", '/');
        assert!(
            !output.contains("match-dirlink/"),
            "directory slash must not join the symlink marker: {output:?}"
        );
        assert_eq!(
            accepted_line(output),
            Some(expected_line.clone()),
            "accepted line for {implementation}: {output:?}"
        );
    }
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "directory-symlink accepted line differs\nBash: {bash:?}\nSushline: {sushline:?}"
    );

    // Target style: directory and executable targets use their classes, the
    // dangling link keeps the literal `target` span, and every symlink still
    // keeps only `@`. The literal `target` SGR is not valid terminal
    // styling, so the screen reader cannot recover that token: check
    // raw-output spans instead of the exact token rows for this map.
    let env = [("LS_COLORS", "ln=target")];
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
    for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
        assert_colored_marker_outside(output, "match-dirlink", "01;34", '@');
        assert_colored_marker_outside(output, "match-execlink", "01;32", '@');
        assert_colored_marker_outside(output, "match-dir", "01;34", '/');
        assert!(
            !output.contains("match-dirlink/"),
            "directory slash must not join the symlink marker: {output:?}"
        );
        assert_colored_marker_outside(output, "match-dangling", "target", '@');
        assert_eq!(
            accepted_line(output),
            Some(expected_line.clone()),
            "target-style accepted line for {implementation}: {output:?}"
        );
    }
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "target-style accepted line differs\nBash: {bash:?}\nSushline: {sushline:?}"
    );
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_colored_orphan_symlink_stats() {
    use std::os::unix::fs::symlink;

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Orphan symlink colors were measured on Readline 8.3 p6");
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("match-file"), b"").expect("write fixture");
    symlink("match-file", dir.path().join("match-link")).expect("link fixture");
    symlink("missing-target", dir.path().join("match-orphan")).expect("orphan fixture");

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/match-", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let inputrc =
        "\"\\C-o\": possible-filename-completions\nset colored-stats on\nset visible-stats on";
    let expected_rows = vec![vec![
        "match-file".to_owned(),
        "match-link@".to_owned(),
        "match-orphan@".to_owned(),
    ]];

    // (LS_COLORS, orphan SGR, link SGR, file SGR or None for unstyled).
    let cases: [(Option<&str>, &str, &str, Option<&str>); 7] = [
        (Some("ln=36:or=31:fi=34"), "31", "36", Some("34")),
        (Some("ln=36:fi=34"), "36", "36", Some("34")),
        (Some("ln=36:or=:fi=34"), "", "36", Some("34")),
        (Some("ln=36:or=0:fi=34"), "0", "36", Some("34")),
        (Some("ln=target:or=31:fi=34"), "31", "34", Some("34")),
        (Some("ln=target:fi=34"), "target", "34", Some("34")),
        (Some("or=31:fi=34"), "31", "01;36", Some("34")),
    ];
    for (ls_colors, orphan_code, link_code, file_code) in cases {
        let ls_colors = ls_colors.expect("explicit map");
        let env = [("LS_COLORS", ls_colors)];
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
        // The literal `target` SGR is not valid terminal styling, so the
        // screen reader cannot recover its visible token; check raw-output
        // parity for that map instead of the exact token rows.
        if orphan_code == "target" {
            assert_eq!(
                visible_completion_listing_tokens(&sushline, &listing_prompt, 80),
                visible_completion_listing_tokens(&bash, &listing_prompt, 80),
                "orphan listing parity, LS_COLORS={ls_colors:?}: {bash:?} vs {sushline:?}"
            );
        }
        for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
            if orphan_code != "target" {
                assert_eq!(
                    visible_completion_listing_tokens(output, &listing_prompt, 80),
                    expected_rows,
                    "complete orphan listing for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
                );
            }
            assert_symlink_marker_outside(output, "match-orphan", orphan_code);
            assert_symlink_marker_outside(output, "match-link", link_code);
            let file_colored = format!(
                "\x1b[{}mmatch-file\x1b[0m",
                file_code.expect("explicit file style")
            );
            assert!(
                output.contains(&file_colored),
                "missing {file_colored:?} for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
            assert_eq!(
                accepted_line(output),
                Some(expected_line.clone()),
                "accepted line for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "orphan accepted line differs, LS_COLORS={ls_colors:?}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }

    let bash = run_bash_readline_with_inputrc_file_and_env_removing(
        typed.as_bytes(),
        inputrc,
        &[],
        &["LS_COLORS"],
    );
    let sushline = run_sushline_harness_with_inputrc_and_env_removing(
        typed.as_bytes(),
        inputrc,
        &[],
        &["LS_COLORS"],
    );
    for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
        assert_eq!(
            visible_completion_listing_tokens(output, &listing_prompt, 80),
            expected_rows,
            "fallback orphan listing for {implementation}: {output:?}"
        );
        assert_symlink_marker_outside(output, "match-orphan", "01;36");
        assert_symlink_marker_outside(output, "match-link", "01;36");
        assert!(
            !output.contains("\x1b[34mmatch-file"),
            "regular file must stay unstyled for {implementation}: {output:?}"
        );
        assert_eq!(
            accepted_line(output),
            Some(expected_line.clone()),
            "fallback accepted line for {implementation}: {output:?}"
        );
    }
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "fallback orphan accepted line differs\nBash: {bash:?}\nSushline: {sushline:?}"
    );
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_colored_unresolvable_symlink_stats() {
    use std::os::unix::fs::symlink;

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Unresolvable symlink colors were measured on Readline 8.3 p6");
        return;
    }

    // GNU treats any `stat` failure behind a symlink as an orphan: a
    // self-loop (ELOOP) and a link through a regular file (ENOTDIR) take the
    // same `or` path as a dangling link. (EACCES stays a unit-test and probe
    // case: no oracle case chmods a fixture, so a privileged local host
    // would resolve that link and diverge.)
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("match-file"), b"").expect("write fixture");
    symlink("match-file", dir.path().join("match-link")).expect("link fixture");
    symlink("missing-target", dir.path().join("match-orphan")).expect("orphan fixture");
    symlink("match-loop", dir.path().join("match-loop")).expect("loop fixture");
    fs::write(dir.path().join("hostfile"), b"").expect("write host file");
    symlink("hostfile/inner", dir.path().join("match-notdir")).expect("notdir fixture");

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/match-", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let inputrc =
        "\"\\C-o\": possible-filename-completions\nset colored-stats on\nset visible-stats on";
    let expected_rows = vec![vec![
        "match-file".to_owned(),
        "match-link@".to_owned(),
        "match-loop@".to_owned(),
        "match-notdir@".to_owned(),
        "match-orphan@".to_owned(),
    ]];

    // (LS_COLORS, orphan SGR, link SGR, file SGR or None for unstyled).
    let cases: [(Option<&str>, &str, &str, Option<&str>); 3] = [
        (Some("ln=36:or=31:fi=34"), "31", "36", Some("34")),
        (Some("ln=target:or=31:fi=34"), "31", "34", Some("34")),
        (Some("ln=target:fi=34"), "target", "34", Some("34")),
    ];
    for (ls_colors, orphan_code, link_code, file_code) in cases {
        let ls_colors = ls_colors.expect("explicit map");
        let env = [("LS_COLORS", ls_colors)];
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
        // The literal `target` SGR is not valid terminal styling: the screen
        // reader cannot recover visible tokens from it, and the two
        // implementations wrap its columns differently. This map therefore
        // pins the raw orphan spans per name below (plus the accepted line)
        // instead of token rows.
        for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
            if orphan_code != "target" {
                assert_eq!(
                    visible_completion_listing_tokens(output, &listing_prompt, 80),
                    expected_rows,
                    "complete unresolvable listing for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
                );
            }
            for name in ["match-orphan", "match-loop", "match-notdir"] {
                assert_symlink_marker_outside(output, name, orphan_code);
            }
            assert_symlink_marker_outside(output, "match-link", link_code);
            let file_colored = format!(
                "\x1b[{}mmatch-file\x1b[0m",
                file_code.expect("explicit file style")
            );
            assert!(
                output.contains(&file_colored),
                "missing {file_colored:?} for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
            assert_eq!(
                accepted_line(output),
                Some(expected_line.clone()),
                "accepted line for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "unresolvable accepted line differs, LS_COLORS={ls_colors:?}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_colored_non_utf8_filename_stats() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("non-UTF8 filename colors were measured on Readline 8.3 p6");
        return;
    }

    let dir = tempfile::tempdir().expect("temp completion directory");
    for name in [b"match-\xff".as_slice(), b"match-plain".as_slice()] {
        fs::write(dir.path().join(OsString::from_vec(name.to_vec())), b"")
            .expect("write raw-byte fixture");
    }

    let inputrc = "\"\\C-o\": possible-filename-completions\nset colored-stats on\nset visible-stats on\nset completion-query-items 999\nset page-completions off";
    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let expected = [
        b"\x1b[34mmatch-".as_slice(),
        b"\xff".as_slice(),
        b"\x1b[0m".as_slice(),
    ]
    .concat();
    let (bash, sushline) = run_raw_filename_completion_pair(
        typed.as_bytes(),
        inputrc,
        &[("LC_ALL", "C"), ("LS_COLORS", "fi=34")],
        dir.path(),
        false,
    );
    for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
        assert!(
            output
                .windows(expected.len())
                .any(|window| window == expected),
            "colored raw-byte listing missing for {implementation}: {output:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_colored_ex_su_sg_fallthrough_stats() {
    use std::os::unix::fs::PermissionsExt;

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("ex/su/sg fallthrough colors were measured on Readline 8.3 p6");
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    for (name, mode) in [
        ("match.txt", 0o644),
        ("match-zzz", 0o644),
        ("match-exec.txt", 0o755),
        ("match-su.txt", 0o4755),
        ("match-sg.txt", 0o2755),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, b"").expect("write fixture");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod fixture");
    }

    let typed = format!("{}/match\x0f\r", dir.path().display());
    let expected_line = format!("{}/match", dir.path().display());
    let inputrc =
        "\"\\C-o\": possible-filename-completions\nset colored-stats on\nset visible-stats on";

    fn assert_colored(output: &str, name: &str, code: &str) {
        let expected = format!("\x1b[{code}m{name}\x1b[0m");
        assert!(
            output.contains(&expected),
            "missing {expected:?} in {output:?}"
        );
    }

    // (LS_COLORS, name, expected code or None for uncolored, marker or None).
    let cases: [(&str, &str, Option<&str>, Option<char>); 8] = [
        (
            "ex=:*.txt=32:fi=34",
            "match-exec.txt",
            Some("32"),
            Some('*'),
        ),
        ("ex=:fi=34", "match-exec.txt", Some("34"), Some('*')),
        ("ex=", "match-exec.txt", None, Some('*')),
        (
            "ex=0:*.txt=33:fi=34",
            "match-exec.txt",
            Some("33"),
            Some('*'),
        ),
        (
            "ex=000:*.txt=33:fi=34",
            "match-exec.txt",
            Some("000"),
            Some('*'),
        ),
        (
            "su=:ex=:*.txt=32:fi=34",
            "match-su.txt",
            Some("32"),
            Some('*'),
        ),
        (
            "sg=:ex=:*.txt=32:fi=34",
            "match-sg.txt",
            Some("32"),
            Some('*'),
        ),
        ("*.txt=:fi=34", "match.txt", Some(""), None),
    ];
    for (ls_colors, name, code, marker) in cases {
        let env = [("LS_COLORS", ls_colors)];
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
        for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
            match (code, marker) {
                (Some(code), Some(marker)) => {
                    assert_colored_marker_outside(output, name, code, marker)
                }
                (Some(code), None) => assert_colored(output, name, code),
                (None, _) => assert_no_sgr_span(output, name),
            }
            assert_eq!(
                accepted_line(output),
                Some(expected_line.clone()),
                "accepted line for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "accepted line differs, LS_COLORS={ls_colors:?}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_colored_ln_target_ex_fallthrough_stats() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("ln=target ex fallthrough colors were measured on Readline 8.3 p6");
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    for (name, mode) in [
        ("match-exec2.txt", 0o755),
        ("match-su.txt", 0o4755),
        ("match-sg.txt", 0o2755),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, b"").expect("write fixture");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod fixture");
    }
    symlink("match-exec2.txt", dir.path().join("match-lex.txt")).expect("link fixture");
    symlink("match-su.txt", dir.path().join("match-lsu.txt")).expect("link fixture");
    symlink("match-sg.txt", dir.path().join("match-lsg.txt")).expect("link fixture");

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let inputrc =
        "\"\\C-o\": possible-filename-completions\nset colored-stats on\nset visible-stats on";

    // (LS_COLORS, link name, expected code or None for uncolored).
    let cases: [(&str, &str, Option<&str>); 7] = [
        ("ln=target:ex=:*.txt=33:fi=34", "match-lex.txt", Some("33")),
        ("ln=target:ex=:fi=34", "match-lex.txt", Some("34")),
        ("ln=target:ex=", "match-lex.txt", None),
        ("ln=target:ex=0", "match-lex.txt", None),
        ("ln=target:ex=0:*.txt=33:fi=34", "match-lex.txt", Some("33")),
        (
            "ln=target:su=:ex=:*.txt=33:fi=34",
            "match-lsu.txt",
            Some("33"),
        ),
        (
            "ln=target:sg=:ex=:*.txt=33:fi=34",
            "match-lsg.txt",
            Some("33"),
        ),
    ];
    for (ls_colors, name, code) in cases {
        let env = [("LS_COLORS", ls_colors)];
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
        for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
            match code {
                Some(code) => assert_symlink_marker_outside(output, name, code),
                None => assert_no_sgr_span(output, name),
            }
            assert_eq!(
                accepted_line(output),
                Some(expected_line.clone()),
                "accepted line for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "accepted line differs, LS_COLORS={ls_colors:?}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }

    // An inactive sg with an absent ex keeps the built-in ex style.
    let env = [("LS_COLORS", "ln=target:sg=:*.txt=33:fi=34")];
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
    for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
        assert_symlink_marker_outside(output, "match-lsg.txt", "01;32");
        assert_eq!(
            accepted_line(output),
            Some(expected_line.clone()),
            "accepted line for {implementation}, sg-inactive map: {output:?}"
        );
    }
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "accepted line differs, sg-inactive map\nBash: {bash:?}\nSushline: {sushline:?}"
    );
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_malformed_ls_colors_disables_coloring() {
    use std::os::unix::fs::PermissionsExt;

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("malformed LS_COLORS behavior was measured on Readline 8.3 p6");
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("match-file"), b"").expect("write fixture");
    let executable = dir.path().join("match-exec");
    fs::write(&executable, b"").expect("write executable fixture");
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))
        .expect("chmod executable fixture");

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let inputrc =
        "\"\\C-o\": possible-filename-completions\nset colored-stats on\nset visible-stats on";

    let malformed = [
        ".txt=32:fi=34",
        "f=32:fi=34",
        "fi34:*.txt=32",
        "*.txt=32:badentry",
        r"f\:i=34:fi=35",
        r"ab\=cd=32:fi=34",
        "readline-colored-completion-prefix=35:fi=34",
        ".txt=32",
    ];
    for ls_colors in malformed {
        let env = [("LS_COLORS", ls_colors)];
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
        for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
            assert_no_sgr_span(output, "match-file");
            assert_no_sgr_span(output, "match-exec");
            assert_eq!(
                accepted_line(output),
                Some(expected_line.clone()),
                "accepted line for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "accepted line differs, LS_COLORS={ls_colors:?}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }

    // Valid controls prove the harness colors with well-formed specs.
    let env = [("LS_COLORS", "fi=34")];
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
    for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
        assert!(
            output.contains("\x1b[34mmatch-file\x1b[0m"),
            "missing fi style for {implementation}: {output:?}"
        );
        assert!(
            output.contains("\x1b[01;32mmatch-exec\x1b[0m"),
            "missing ex fallback for {implementation}: {output:?}"
        );
        assert_eq!(
            accepted_line(output),
            Some(expected_line.clone()),
            "accepted line for {implementation}, valid control: {output:?}"
        );
    }
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "accepted line differs, valid control\nBash: {bash:?}\nSushline: {sushline:?}"
    );
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_ls_color_value_escapes() {
    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("LS_COLORS value escapes were measured on Readline 8.3 p6");
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("match-file"), b"").expect("write fixture");
    fs::create_dir(dir.path().join("match-dir")).expect("mkdir fixture");

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/match-", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let inputrc =
        "\"\\C-o\": possible-filename-completions\nset colored-stats on\nset visible-stats on";
    // (LS_COLORS, directory SGR, file SGR or None when the file stays unstyled).
    // BEL/ESC bytes inside SGR params pass through the screen emulator
    // unreliably, so those cases compare raw SGR spans and listing parity
    // instead of exact token rows, like the literal-`target` map does.
    let cases: [(&str, &str, Option<&str>); 8] = [
        ("di=3\\a1", "3\x071", None),
        ("di=\\x33", "3", None),
        ("*file=3\\a1", "01;34", Some("3\x071")),
        ("di=\\xC3\\xA9", "\u{e9}", None),
        ("di=3^G1", "3\x071", None),
        ("di=3\\_1", "3 1", None),
        ("di=3^?1", "3\x7f?1", None),
        ("di=3^01", "3", None),
    ];
    for (ls_colors, dir_code, file_code) in cases {
        let env = [("LS_COLORS", ls_colors)];
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
        for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
            let colored_dir = format!("\x1b[{dir_code}mmatch-dir\x1b[0m");
            assert!(
                output.contains(&colored_dir),
                "missing {colored_dir:?} for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
            match file_code {
                Some(code) => {
                    let colored_file = format!("\x1b[{code}mmatch-file\x1b[0m");
                    assert!(
                        output.contains(&colored_file),
                        "missing {colored_file:?} for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
                    );
                }
                None => {
                    assert!(
                        output.contains("match-file\x1b[0m"),
                        "regular file must stay unstyled for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
                    );
                }
            }
            assert_eq!(
                accepted_line(output),
                Some(expected_line.clone()),
                "accepted line for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
        }
        assert_eq!(
            visible_completion_listing_tokens(&sushline, &listing_prompt, 80),
            visible_completion_listing_tokens(&bash, &listing_prompt, 80),
            "listing parity, LS_COLORS={ls_colors:?}:\nBash: {bash:?}\nSushline: {sushline:?}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "accepted line differs, LS_COLORS={ls_colors:?}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }

    // A plain SGR value keeps exact screen rows on both implementations.
    let env = [("LS_COLORS", "di=\\x33:fi=34")];
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
    for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
        assert_eq!(
            visible_completion_listing_tokens(output, &listing_prompt, 80),
            vec![vec!["match-dir/".to_owned(), "match-file".to_owned()]],
            "complete value-escape listing for {implementation}: {output:?}"
        );
        assert!(
            output.contains("\x1b[3mmatch-dir\x1b[0m"),
            "missing hex-decoded dir color for {implementation}: {output:?}"
        );
        assert!(
            output.contains("\x1b[34mmatch-file\x1b[0m"),
            "missing file color for {implementation}: {output:?}"
        );
        assert_eq!(
            accepted_line(output),
            Some(expected_line.clone()),
            "accepted line for {implementation}: {output:?}"
        );
    }
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "value-escape accepted line differs\nBash: {bash:?}\nSushline: {sushline:?}"
    );

    // Isolated high byte: a single `\\xE9` escape decodes to one raw byte
    // that both terminals emit verbatim inside the directory SGR. `\\xE9`
    // followed by `1` would greedily consume the `1` (value `0x91`), so the
    // map keeps exactly one escape in `di` with `fi=34` alongside it.
    {
        let ls_colors = "di=\\xE9:fi=34";
        let env = [("LS_COLORS", ls_colors)];
        let bash_run = run_bash_readline_with_inputrc_file_and_env_in_dir_diagnostic(
            typed.as_bytes(),
            inputrc,
            &env,
            std::path::Path::new("/"),
        );
        let sushline_run = run_sushline_harness_with_inputrc_and_env_in_dir_diagnostic(
            typed.as_bytes(),
            inputrc,
            &env,
            std::path::Path::new("/"),
        );
        let needle: Vec<u8> = [
            b"\x1b[".as_slice(),
            &[0xe9],
            b"m".as_slice(),
            b"match-dir".as_slice(),
        ]
        .concat();
        for (run, implementation) in [(&bash_run, "Bash"), (&sushline_run, "Sushline")] {
            assert!(
                run.transcript
                    .windows(needle.len())
                    .any(|window| window == needle.as_slice()),
                "missing raw isolated-byte dir color for {implementation}, LS_COLORS={ls_colors:?}: {:?}",
                String::from_utf8_lossy(&run.transcript),
            );
        }
        let bash = String::from_utf8_lossy(&bash_run.transcript).into_owned();
        let sushline = String::from_utf8_lossy(&sushline_run.transcript).into_owned();
        assert_eq!(
            visible_completion_listing_tokens(&sushline, &listing_prompt, 80),
            visible_completion_listing_tokens(&bash, &listing_prompt, 80),
            "isolated-byte listing parity, LS_COLORS={ls_colors:?}:\nBash: {bash:?}\nSushline: {sushline:?}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "isolated-byte accepted line differs, LS_COLORS={ls_colors:?}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_display_colored_character_device_stats() {
    use std::os::unix::fs::FileTypeExt;

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Character-device stats were measured on Readline 8.3 p6");
        return;
    }
    if !fs::symlink_metadata("/dev/null")
        .is_ok_and(|metadata| metadata.file_type().is_char_device())
    {
        eprintln!("Skipping character-device fixture: /dev/null is not a character device");
        return;
    }

    let typed = b"/dev/nul\x0f\r";
    let listing_prompt = format!("{READY_PROMPT}/dev/nul");
    let inputrc =
        "\"\\C-o\": possible-filename-completions\nset colored-stats on\nset visible-stats on";
    for (ls_colors, code) in [
        (Some("cd=36"), "36"),
        // The escaped colon belongs to the suffix key, not an LS_COLORS entry boundary.
        (Some(r"cd=36:*foo\:cd=35"), "36"),
        (Some("cd="), ""),
        (Some(""), "01;33"),
        (None, "01;33"),
    ] {
        let env = ls_colors.map(|value| [("LS_COLORS", value)]);
        let (env, remove) = match &env {
            Some(env) => (env.as_slice(), &[][..]),
            None => (&[][..], &["LS_COLORS"][..]),
        };
        let bash =
            run_bash_readline_with_inputrc_file_and_env_removing(typed, inputrc, env, remove);
        let sushline =
            run_sushline_harness_with_inputrc_and_env_removing(typed, inputrc, env, remove);
        let colored_name = format!("\x1b[{code}mnull\x1b[0m");
        for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
            assert_eq!(
                visible_completion_listing_rows(output, &listing_prompt, 80),
                ["null%"],
                "character-device listing for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
            let after = output
                .split_once(&colored_name)
                .unwrap_or_else(|| {
                    panic!("missing {colored_name:?} for {implementation}: {output:?}")
                })
                .1;
            assert!(
                after
                    .strip_prefix("\x1b[K")
                    .unwrap_or(after)
                    .starts_with('%'),
                "marker must be outside the color span for {implementation}: {output:?}"
            );
            assert_eq!(
                accepted_line(output).as_deref(),
                Some("/dev/nul"),
                "accepted line for {implementation}, LS_COLORS={ls_colors:?}: {output:?}"
            );
        }
    }
}
