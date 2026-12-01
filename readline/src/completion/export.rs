use crate::completion::CompletionType;
use crate::completion::builtin::visible_stats_marker_bytes;
use crate::completion::display::common_prefix_bytes;
use crate::completion::filename::{FilenameOptions, filename_directory_completion};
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
            matches.push(common_prefix_bytes(&response.candidates).unwrap_or_default());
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
    if filename_directory_completion(word, candidate, options)
        .is_some_and(|directory| directory.append_slash)
    {
        if !exported.ends_with(b"/") {
            exported.push(b'/');
        }
    } else if visible_stats && visible_stats_marker_bytes(candidate) == Some('*') {
        exported.push(b'*');
    }
    exported
}

#[cfg(all(test, unix))]
mod tests {
    use super::exported_candidate_bytes;
    use crate::completion::filename::FilenameOptions;
    use crate::variables::Variables;
    use std::os::unix::fs::PermissionsExt;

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
        let word = format!("{}/match-", root.path().display());
        let record = |path: &std::path::Path, visible_stats| {
            let path = path.to_string_lossy();
            exported_candidate_bytes(
                word.as_bytes(),
                path.as_bytes(),
                true,
                &options,
                visible_stats,
            )
        };

        let directory_record = format!("{}/", directory.display()).into_bytes();
        let ordinary_record = ordinary.to_string_lossy().as_bytes().to_vec();
        let executable_record = executable.to_string_lossy().into_owned();
        assert_eq!(record(&directory, false), directory_record);
        assert_eq!(record(&ordinary, true), ordinary_record);
        assert_eq!(
            record(&executable, true),
            format!("{executable_record}*").into_bytes()
        );
        assert_eq!(record(&executable, false), executable_record.as_bytes());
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
}
