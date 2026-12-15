use crate::completion::display::{
    dedup_completion_response, response_common_prefix_bytes, sort_completion_response,
};
use crate::completion::filename::{
    FilenameMetadata, FilenameOptions, escape_filename_control_bytes,
    filename_directory_completion, filename_visible_stats_marker,
};
use crate::completion::{CompletionCandidate, CompletionType};
use crate::editor::{Editor, ReadlineError};
#[cfg(test)]
use crate::hooks::HookEditor;
use crate::hooks::Hooks;
use crate::state::EditorState;
use crate::terminal::TerminalIo;
use history::HistoryBackend;

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(crate) fn export_completions(
        &mut self,
        state: &mut EditorState,
        key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        let Some(mut edit) = self.completion_edit(state, hooks)? else {
            return Ok(());
        };
        let Some((mut response, context)) = self.generate_completion_response(
            state,
            key,
            CompletionType::Complete,
            &mut edit,
            hooks,
        )?
        else {
            return Ok(());
        };
        // Readline computes the prefix from generation order, including duplicates.
        let mut prefix = (response.candidates.len() > 1).then(|| {
            exported_common_prefix_bytes(
                &response.candidates,
                response_common_prefix_bytes(&response).unwrap_or_default(),
                response.options.filenames,
                self.variables.utf8_locale(),
            )
        });
        // Owned metadata moves with each row through sorting and
        // deduplication; compute the prefix before that reordering.
        sort_completion_response(&mut response);
        dedup_completion_response(&mut response);
        let before_prune: Vec<Vec<u8>> = response
            .candidates
            .iter()
            .map(|candidate| candidate.replacement_bytes().to_vec())
            .collect();
        let ((), edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.prune_completion_candidates(&context, &mut response.candidates, editor)
        })?;
        if edited {
            return Ok(());
        }
        // Pruning changes the finalized set, so the exported prefix row must
        // describe the pruned candidates, not the generation-order set.
        let after_prune: Vec<&[u8]> = response
            .candidates
            .iter()
            .map(|candidate| candidate.replacement_bytes())
            .collect();
        if before_prune.iter().map(Vec::as_slice).collect::<Vec<_>>() != after_prune {
            prefix = (response.candidates.len() > 1).then(|| {
                exported_common_prefix_bytes(
                    &response.candidates,
                    response_common_prefix_bytes(&response).unwrap_or_default(),
                    response.options.filenames,
                    self.variables.utf8_locale(),
                )
            });
        }

        let filename_options = FilenameOptions::from_variables(&self.variables);
        let visible_stats = self.variable_is_on("visible-stats");
        let filenames = response.options.filenames;
        // Classify each exported row in its own hook batch so a queued edit is
        // judged by its replay outcome: only a batch that actually edits the
        // draft stops the export. A queued no-op (such as an undo with an
        // empty undo list) replays as unedited and keeps the remaining rows.
        let mut matches = Vec::new();
        if let Some(prefix_bytes) = prefix.filter(|_| response.candidates.len() > 1) {
            // An exact match uses the first sorted row, not another alias
            // with the same spelling. A synthetic prefix has no row metadata.
            let prefix_metadata = response
                .candidates
                .iter()
                .find(|candidate| candidate.replacement_bytes() == prefix_bytes)
                .and_then(|candidate| candidate.filename_metadata());
            let Some(prefix_match) = self.export_candidate_batched(
                state,
                &edit.word_bytes,
                &prefix_bytes,
                filenames,
                &filename_options,
                visible_stats,
                prefix_metadata,
                hooks,
            )?
            else {
                return Ok(());
            };
            matches.push(prefix_match);
        }
        for candidate in &response.candidates {
            let Some(row) = self.export_candidate_batched(
                state,
                &edit.word_bytes,
                candidate.replacement_bytes(),
                filenames,
                &filename_options,
                visible_stats,
                candidate.filename_metadata(),
                hooks,
            )?
            else {
                return Ok(());
            };
            matches.push(row);
        }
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
        // The final record already ends with a newline; redraw from there.
        Self::reset_display_frame(state);
        state.completion.last_completion = Some(response);
        Ok(())
    }
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    /// Classify one exported row with each hook in its own batch, so a queued
    /// edit is judged by its replay outcome: only a batch that actually edits
    /// the draft stops the export. A queued no-op (such as an undo with an
    /// empty undo list) replays as unedited and keeps the row. Splitting the
    /// marker from the suffix also preserves the pinned stop: a real edit in
    /// the marker batch cancels before the suffix probe runs.
    #[allow(clippy::too_many_arguments)]
    fn export_candidate_batched(
        &mut self,
        state: &mut EditorState,
        word: &[u8],
        candidate: &[u8],
        filenames: bool,
        options: &FilenameOptions,
        visible_stats: bool,
        metadata: Option<&FilenameMetadata>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<Vec<u8>>, ReadlineError> {
        if !filenames {
            return Ok(Some(candidate.to_vec()));
        }
        let (marker, marker_edited) = self.completion_hook(state, hooks, |hooks, editor| {
            visible_stats
                .then(|| filename_visible_stats_marker(word, candidate, metadata, hooks, editor))
                .flatten()
        })?;
        if marker_edited {
            return Ok(None);
        }
        let (row, row_edited) = self.completion_hook(state, hooks, |hooks, editor| {
            let mut exported = candidate.to_vec();
            match marker {
                Some('/') => append_exported_slash(&mut exported),
                Some(marker) => exported.push(marker as u8),
                None if options.mark_directories
                    && filename_directory_completion(
                        word, candidate, options, metadata, hooks, None, editor,
                    )
                    .is_some() =>
                {
                    append_exported_slash(&mut exported);
                }
                None => {}
            }
            escape_filename_control_bytes(&exported)
        })?;
        if row_edited {
            return Ok(None);
        }
        Ok(Some(row))
    }
}

fn exported_common_prefix_bytes(
    candidates: &[CompletionCandidate],
    mut prefix: Vec<u8>,
    filenames: bool,
    utf8_locale: bool,
) -> Vec<u8> {
    if !filenames || !utf8_locale {
        return prefix;
    }

    // An incomplete UTF-8 scalar spans at most three trailing bytes. Inspect
    // only that tail so earlier malformed bytes don't hide a split scalar.
    let tail_start = prefix.len().saturating_sub(3);
    let Some(offset) = prefix[tail_start..]
        .iter()
        .rposition(|byte| byte & 0xc0 != 0x80)
    else {
        return prefix;
    };
    let start = tail_start + offset;
    let width = prefix[start].leading_ones() as usize;
    let scalar_at_split = |candidate: &CompletionCandidate| {
        let bytes = candidate.replacement_bytes().get(start..start + width)?;
        std::str::from_utf8(bytes).ok()?.chars().next()
    };
    // A malformed candidate breaks adjacency; two valid but equal scalars don't trim.
    if width > prefix.len() - start
        && width <= 4
        && candidates.windows(2).any(|pair| {
            matches!((scalar_at_split(&pair[0]), scalar_at_split(&pair[1])),
                (Some(a), Some(b)) if a != b)
        })
    {
        prefix.truncate(start);
    }
    prefix
}

/// Detached/test-only row classification without a live read: there is no
/// replay here, so the pre-replay predicate keeps its historical role for
/// scratch editors. Live reads use [`Editor::export_candidate_batched`].
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn exported_candidate_bytes(
    word: &[u8],
    candidate: &[u8],
    filenames: bool,
    options: &FilenameOptions,
    visible_stats: bool,
    metadata: Option<&FilenameMetadata>,
    hooks: &mut impl Hooks,
    editor: &mut HookEditor,
) -> Vec<u8> {
    let mut exported = candidate.to_vec();
    if !filenames {
        return exported;
    }
    // Detached/test-only path without a replay: the pre-replay predicate keeps
    // its historical role here. Live reads use `export_candidate_batched`,
    // which decides from the replay outcome instead.
    let marker = visible_stats
        .then(|| filename_visible_stats_marker(word, candidate, metadata, hooks, editor))
        .flatten();
    if editor.has_queued_explicit_edit() {
        return escape_filename_control_bytes(&exported);
    }
    match marker {
        Some('/') => append_exported_slash(&mut exported),
        Some(marker) => exported.push(marker as u8),
        None if options.mark_directories
            && filename_directory_completion(
                word, candidate, options, metadata, hooks, None, editor,
            )
            .is_some() =>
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
    use crate::completion::CompletionCandidate;
    use crate::completion::filename::FilenameOptions;
    use crate::hooks::HookAccess;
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
            crate::hooks::with_detached_hook_editor(|editor| {
                exported_candidate_bytes(
                    &word,
                    path,
                    true,
                    options,
                    visible_stats,
                    None,
                    &mut (),
                    editor,
                )
            })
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
    fn exported_candidate_stops_after_first_stat_edit() {
        use std::os::unix::ffi::OsStrExt;

        struct EditingStat {
            calls: usize,
        }
        impl crate::hooks::Hooks for EditingStat {
            fn rewrite_filename_stat_path(
                &mut self,
                _path: &[u8],
                editor: &mut crate::HookEditor<'_>,
            ) -> Option<Vec<u8>> {
                self.calls += 1;
                editor.insert_text(b"!");
                None
            }
        }

        let root = tempfile::tempdir().unwrap();
        let ordinary = root.path().join("match-file");
        std::fs::write(&ordinary, b"").unwrap();
        let mut variables = Variables::default();
        variables.insert("mark-directories".to_owned(), "on".to_owned());
        let options = FilenameOptions::from_variables(&variables);
        let word = format!("{}/match-", root.path().display());
        let mut hooks = EditingStat { calls: 0 };
        let exported = crate::hooks::with_detached_hook_editor(|editor| {
            exported_candidate_bytes(
                word.as_bytes(),
                ordinary.as_os_str().as_bytes(),
                true,
                &options,
                true,
                None,
                &mut hooks,
                editor,
            )
        });
        assert_eq!(
            hooks.calls, 1,
            "the first edit must stop further classification"
        );
        assert_eq!(exported, ordinary.as_os_str().as_bytes().to_vec());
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
            crate::hooks::with_detached_hook_editor(|editor| {
                exported_candidate_bytes(
                    word.as_bytes(),
                    path.as_bytes(),
                    true,
                    options,
                    visible_stats,
                    None,
                    &mut (),
                    editor,
                )
            })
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
            crate::hooks::with_detached_hook_editor(|editor| {
                exported_candidate_bytes(
                    word.as_bytes(),
                    executable_record.as_bytes(),
                    false,
                    &options,
                    true,
                    None,
                    &mut (),
                    editor,
                )
            }),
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
                crate::hooks::with_detached_hook_editor(|editor| {
                    exported_candidate_bytes(
                        b"./mat",
                        &candidate,
                        true,
                        &options,
                        false,
                        None,
                        &mut (),
                        editor,
                    )
                }),
                expected,
            );
        }
        assert_eq!(
            crate::hooks::with_detached_hook_editor(|editor| {
                exported_candidate_bytes(
                    b"./mat",
                    b"./match-\xff",
                    true,
                    &options,
                    false,
                    None,
                    &mut (),
                    editor,
                )
            }),
            b"./match-\xff",
        );
        assert_eq!(
            crate::hooks::with_detached_hook_editor(|editor| {
                exported_candidate_bytes(
                    b"./mat",
                    b"./match-\n",
                    false,
                    &options,
                    false,
                    None,
                    &mut (),
                    editor,
                )
            }),
            b"./match-\n",
        );
    }

    #[test]
    fn common_prefix_export_trims_split_scalars_for_adjacent_distinct_valid_completions() {
        type Bytes = &'static [u8];
        let cases: &[(&[Bytes], Bytes, Bytes)] = &[
            (&[b"\xc3\xa9", b"\xc3\xaa"], b"\xc3", b""),
            (&[b"\xff\xc3\xa9", b"\xff\xc3\xaa"], b"\xff\xc3", b"\xff"),
            (
                &[b"\xff\xc3\xa9", b"\xff\xc3\xaa", b"\xff\xc3\xff"],
                b"\xff\xc3",
                b"\xff",
            ),
            (
                &[
                    b"\xff\xc3x",
                    b"\xff\xc3\xff",
                    b"\xff\xc3\xaa",
                    b"\xff\xc3\xa9",
                ],
                b"\xff\xc3",
                b"\xff",
            ),
            (
                &[
                    b"\xff\xc3x",
                    b"\xff\xc3\xaa",
                    b"\xff\xc3\xff",
                    b"\xff\xc3\xa9",
                ],
                b"\xff\xc3",
                b"\xff\xc3",
            ),
            (
                &[b"\xff\xc3\xa9a", b"\xff\xc3\xa9b", b"\xff\xc3\xff"],
                b"\xff\xc3",
                b"\xff\xc3",
            ),
            (
                &[b"\xff\xc3\xa9", b"\xff\xc3\xff"],
                b"\xff\xc3",
                b"\xff\xc3",
            ),
            (
                &[b"\xff\xc3\xa9", b"\xff\xc3\xff", b"\xff\xc3x"],
                b"\xff\xc3",
                b"\xff\xc3",
            ),
            (&[b"\xc3x", b"\xc3y"], b"\xc3", b"\xc3"),
            (&[b"\xc3\xa9", b"\xc3"], b"\xc3", b"\xc3"),
            (&[b"\xc3\xa9", b"\xc3x"], b"\xc3", b"\xc3"),
            (&[b"\xc3\xa9a", b"\xc3\xa9b"], b"\xc3\xa9", b"\xc3\xa9"),
            (
                &[b"\xe0\x80\x80", b"\xe0\x80\x81"],
                b"\xe0\x80",
                b"\xe0\x80",
            ),
            (
                &[b"\xf0\x9f\x98\x80", b"\xf0\x9f\x98\x81"],
                b"\xf0\x9f\x98",
                b"",
            ),
        ];
        let filename = |suffix: &[u8]| [b"./match-", suffix].concat();
        for &(suffixes, raw_prefix, utf8_prefix) in cases {
            let candidates: Vec<_> = suffixes
                .iter()
                .map(|suffix| CompletionCandidate::plain(filename(suffix)))
                .collect();
            for (filenames, utf8_locale, expected) in [
                (true, true, utf8_prefix),
                (true, false, raw_prefix),
                (false, true, raw_prefix),
            ] {
                assert_eq!(
                    exported_common_prefix_bytes(
                        &candidates,
                        filename(raw_prefix),
                        filenames,
                        utf8_locale
                    ),
                    filename(expected),
                    "{suffixes:?}; filenames={filenames}; UTF-8={utf8_locale}",
                );
            }
        }
    }
}
