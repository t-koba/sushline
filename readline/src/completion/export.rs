use crate::completion::CompletionType;
use crate::completion::builtin::visible_stats_marker_bytes;
use crate::completion::display::common_prefix_bytes;
use crate::completion::filename::{
    FilenameOptions, escape_filename_control_bytes, filename_directory_completion,
};
use crate::editor::{Editor, ReadlineError};
use crate::hooks::Hooks;
use crate::state::EditorState;
use crate::terminal::TerminalIo;

impl<T> Editor<T>
where
    T: TerminalIo,
{
    pub(crate) fn export_completions(
        &mut self,
        state: &mut EditorState,
        key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        let mut edit = self.completion_edit(state, hooks);
        let response =
            self.completion_response(state, key, CompletionType::Complete, &mut edit, hooks);
        let filename_options = FilenameOptions::from_variables(&self.variables);
        let visible_stats = self.variable_is_on("visible-stats");
        let mut matches = Vec::new();
        if response.candidates.len() > 1 {
            let prefix = exported_common_prefix_bytes(
                common_prefix_bytes(&response.candidates).unwrap_or_default(),
                response.options.filenames,
                self.variables.utf8_locale(),
            );
            matches.push(exported_candidate_bytes(
                &edit.word_bytes,
                &prefix,
                response.options.filenames,
                &filename_options,
                visible_stats,
            ));
        }
        matches.extend(response.candidates.iter().map(|candidate| {
            exported_candidate_bytes(
                &edit.word_bytes,
                candidate.replacement_bytes(),
                response.options.filenames,
                &filename_options,
                visible_stats,
            )
        }));
        self.move_below_rendered_line(state)?;
        self.write_tracked_bytes(state, format!("{}\n", matches.len()).as_bytes())?;
        self.write_tracked_bytes(state, &edit.word_bytes)?;
        self.write_tracked_bytes(state, b"\n")?;
        let start = state.buffer.byte_index_for_char_index(edit.start);
        let end = state.buffer.byte_index_for_char_index(edit.end);
        self.write_tracked_bytes(state, format!("{start}:{end}\n").as_bytes())?;
        for candidate in matches {
            self.write_tracked_bytes(state, &candidate)?;
            self.write_tracked_bytes(state, b"\n")?;
        }
        state.completion.last_completion = Some(response);
        Ok(())
    }
}

fn exported_common_prefix_bytes(
    mut prefix: Vec<u8>,
    filenames: bool,
    utf8_locale: bool,
) -> Vec<u8> {
    if filenames
        && utf8_locale
        && let Err(error) = std::str::from_utf8(&prefix)
        && error.error_len().is_none()
    {
        prefix.truncate(error.valid_up_to());
    }
    prefix
}

fn exported_candidate_bytes(
    word: &[u8],
    candidate: &[u8],
    filenames: bool,
    options: &FilenameOptions,
    visible_stats: bool,
) -> Vec<u8> {
    let mut exported = candidate.to_vec();
    if !filenames {
        return exported;
    }
    let marker = visible_stats
        .then(|| visible_stats_marker_bytes(candidate))
        .flatten();
    match marker {
        Some('/') => append_exported_slash(&mut exported),
        Some(marker) => exported.push(marker as u8),
        None if options.mark_directories
            && filename_directory_completion(word, candidate, options).is_some() =>
        {
            append_exported_slash(&mut exported);
        }
        None => {}
    }
    escape_filename_control_bytes(&exported)
}

fn append_exported_slash(candidate: &mut Vec<u8>) {
    if !candidate.ends_with(b"/") {
        candidate.push(b'/');
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{exported_candidate_bytes, exported_common_prefix_bytes};
    use crate::completion::filename::FilenameOptions;
    use crate::variables::Variables;
    use std::os::unix::fs::PermissionsExt;

    #[cfg(target_os = "linux")]
    #[test]
    fn exported_visible_stats_mark_special_files_like_readline() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::net::UnixListener;

        let root = tempfile::tempdir().unwrap();
        let target_dir = root.path().join("target-dir");
        let target_file = root.path().join("target-file");
        std::fs::create_dir(&target_dir).unwrap();
        std::fs::write(&target_file, b"").unwrap();

        let symlink_dir = root.path().join("match-link-dir");
        let symlink_file = root.path().join("match-link-file");
        std::os::unix::fs::symlink(&target_dir, &symlink_dir).unwrap();
        std::os::unix::fs::symlink(&target_file, &symlink_file).unwrap();

        let fifo = root.path().join("match-fifo");
        let fifo_c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: the path is a NUL-terminated temporary fixture path and the
        // mode is a valid permission mask; the FIFO is removed with the tempdir.
        assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);

        let socket = root.path().join("match-socket");
        let _listener = UnixListener::bind(&socket).unwrap();
        let word = format!("{}/match-", root.path().display()).into_bytes();
        let record = |path: &std::path::Path, options: &FilenameOptions, visible_stats| {
            let path = path.as_os_str().as_bytes();
            exported_candidate_bytes(&word, path, true, options, visible_stats)
        };

        for mark_symlinked_directories in ["off", "on"] {
            let mut variables = Variables::default();
            variables.insert("mark-directories".to_owned(), "on".to_owned());
            variables.insert(
                "mark-symlinked-directories".to_owned(),
                mark_symlinked_directories.to_owned(),
            );
            let options = FilenameOptions::from_variables(&variables);
            assert_eq!(
                record(&fifo, &options, true),
                [fifo.as_os_str().as_bytes(), b"|"].concat()
            );
            assert_eq!(
                record(&symlink_dir, &options, true),
                [symlink_dir.as_os_str().as_bytes(), b"@"].concat()
            );
            assert_eq!(
                record(&symlink_dir, &options, false),
                [symlink_dir.as_os_str().as_bytes(), b"/"].concat()
            );
            assert_eq!(
                record(&symlink_file, &options, true),
                [symlink_file.as_os_str().as_bytes(), b"@"].concat()
            );
            assert_eq!(
                record(&socket, &options, true),
                [socket.as_os_str().as_bytes(), b"="].concat()
            );
        }
    }

    #[test]
    fn exported_filename_records_include_only_measured_suffixes() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("match-dir");
        let ordinary = root.path().join("match-file");
        let executable = root.path().join("match-run");
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(&ordinary, b"").unwrap();
        std::fs::write(&executable, b"").unwrap();
        let mut permissions = std::fs::metadata(&executable).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&executable, permissions).unwrap();

        let mut variables = Variables::default();
        variables.insert("mark-directories".to_owned(), "on".to_owned());
        let options = FilenameOptions::from_variables(&variables);
        let mut unmarked_variables = Variables::default();
        unmarked_variables.insert("mark-directories".to_owned(), "off".to_owned());
        let unmarked_options = FilenameOptions::from_variables(&unmarked_variables);
        let word = format!("{}/match-", root.path().display());
        let record = |path: &std::path::Path, options: &FilenameOptions, visible_stats| {
            let path = path.to_string_lossy();
            exported_candidate_bytes(
                word.as_bytes(),
                path.as_bytes(),
                true,
                options,
                visible_stats,
            )
        };

        let directory_record = format!("{}/", directory.display()).into_bytes();
        let unmarked_directory_record = directory.to_string_lossy().as_bytes().to_vec();
        let ordinary_record = ordinary.to_string_lossy().as_bytes().to_vec();
        let executable_record = executable.to_string_lossy().into_owned();
        assert_eq!(record(&directory, &options, false), directory_record);
        assert_eq!(record(&directory, &options, true), directory_record);
        assert_eq!(
            record(&directory, &unmarked_options, false),
            unmarked_directory_record
        );
        assert_eq!(
            record(&directory, &unmarked_options, true),
            directory_record
        );
        assert_eq!(record(&ordinary, &options, true), ordinary_record);
        assert_eq!(
            record(&executable, &options, true),
            format!("{executable_record}*").into_bytes()
        );
        assert_eq!(
            record(&executable, &options, false),
            executable_record.as_bytes()
        );
        assert_eq!(
            exported_candidate_bytes(
                word.as_bytes(),
                executable_record.as_bytes(),
                false,
                &options,
                true,
            ),
            executable_record.as_bytes()
        );
    }

    #[test]
    fn exported_filename_records_escape_controls_and_preserve_raw_bytes() {
        let mut variables = Variables::default();
        variables.insert("mark-directories".to_owned(), "off".to_owned());
        let options = FilenameOptions::from_variables(&variables);
        let controls: &[(u8, &[u8])] = &[
            (b'\n', b"^J"),
            (b'\t', b"^I"),
            (b'\r', b"^M"),
            (0x1b, b"^["),
            (0x7f, b"^?"),
        ];
        for (control, escaped) in controls {
            let mut candidate = b"./match-".to_vec();
            candidate.push(*control);
            candidate.push(b'a');
            let mut expected = b"./match-".to_vec();
            expected.extend_from_slice(escaped);
            expected.push(b'a');
            assert_eq!(
                exported_candidate_bytes(b"./mat", &candidate, true, &options, false),
                expected,
            );
        }
        assert_eq!(
            exported_candidate_bytes(b"./mat", b"./match-\xff", true, &options, false),
            b"./match-\xff",
        );
        assert_eq!(
            exported_candidate_bytes(b"./mat", b"./match-\n", false, &options, false),
            b"./match-\n",
        );
    }
    #[test]
    fn common_prefix_export_respects_utf8_boundaries_without_sanitizing_raw_bytes() {
        let partial = b"./match-\xc3";
        assert_eq!(
            exported_common_prefix_bytes(partial.to_vec(), true, true),
            b"./match-",
        );
        assert_eq!(
            exported_common_prefix_bytes(partial.to_vec(), true, false),
            partial,
        );
        assert_eq!(
            exported_common_prefix_bytes(partial.to_vec(), false, true),
            partial,
        );
        assert_eq!(
            exported_common_prefix_bytes(b"./match-\xc3\xa9".to_vec(), true, true),
            b"./match-\xc3\xa9",
        );
        let invalid = b"./match-\xff\xc3";
        assert_eq!(
            exported_common_prefix_bytes(invalid.to_vec(), true, true),
            invalid,
        );
    }
}
