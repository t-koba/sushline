use crate::completion::filename::{
    filename_matches_response, filenames_response, is_executable_file, join_display_dir,
    split_word_path_bytes,
};
use crate::completion::{CompletionCandidate, CompletionOptions, CompletionResponse};
use crate::hooks::{HookEditor, Hooks};
use crate::path_bytes::{os_bytes, path_from_bytes};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

pub(super) fn complete_commands_bytes(word: &[u8]) -> CompletionResponse {
    let mut candidates = Vec::new();
    #[cfg(windows)]
    let pathext = std::env::var_os("PATHEXT");
    #[cfg(not(windows))]
    let pathext: Option<std::ffi::OsString> = None;
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let os_name = entry.file_name();
                let Some(name) = os_bytes(&os_name) else {
                    continue;
                };
                if name.starts_with(word) && is_executable_file(&entry.path(), pathext.as_deref()) {
                    candidates.push(CompletionCandidate::plain(name.to_vec()));
                }
            }
        }
    }
    CompletionResponse {
        common_prefix: None,
        candidates,
        options: Default::default(),
    }
}

pub(crate) fn complete_commands_with_hooks_bytes(
    word: &[u8],
    hooks: &mut impl Hooks,
    editor: &mut HookEditor,
) -> CompletionResponse {
    let mut response = complete_commands_bytes(word);
    response.candidates.extend(
        hooks
            .command_names(editor)
            .into_iter()
            .filter(|name| name.starts_with(word))
            .map(CompletionCandidate::plain),
    );
    response
}

pub(super) fn complete_variables(
    word: &[u8],
    hooks: &mut impl Hooks,
    editor: &mut HookEditor,
) -> CompletionResponse {
    let has_sigil = word.first() == Some(&b'$');
    let prefix = word.strip_prefix(b"$").unwrap_or(word);
    let candidates = hooks
        .variable_names(editor)
        .into_iter()
        .filter(|name| name.starts_with(prefix))
        .map(|name| {
            CompletionCandidate::plain(if has_sigil {
                let mut replacement = Vec::with_capacity(name.len() + 1);
                replacement.push(b'$');
                replacement.extend(name);
                replacement
            } else {
                name
            })
        })
        .collect();
    CompletionResponse {
        common_prefix: None,
        candidates,
        options: Default::default(),
    }
}

pub(super) fn complete_users(
    word: &[u8],
    hooks: &mut impl Hooks,
    editor: &mut HookEditor,
) -> CompletionResponse {
    let prefix = word.strip_prefix(b"~").unwrap_or(word);
    let mut candidates = Vec::new();
    if let Ok(passwd) = fs::read("/etc/passwd") {
        for line in passwd.split(|byte| *byte == b'\n') {
            if let Some(name) = passwd_user_name_bytes(line) {
                push_prefixed_candidate(&mut candidates, name, prefix, join_user_completion);
            }
        }
    }
    if let Some(lines) = getent_lines_bytes("passwd") {
        for line in getent_line_refs(&lines) {
            if let Some(name) = passwd_user_name_bytes(line) {
                push_prefixed_candidate(&mut candidates, name, prefix, join_user_completion);
            }
        }
    }
    for name in hooks.user_names(editor) {
        push_prefixed_candidate(&mut candidates, &name, prefix, join_user_completion);
    }
    CompletionResponse {
        common_prefix: None,
        candidates,
        options: CompletionOptions {
            filenames: true,
            nospace: true,
            ..Default::default()
        },
    }
}

pub(super) fn complete_hosts(
    word: &[u8],
    hooks: &mut impl Hooks,
    editor: &mut HookEditor,
) -> CompletionResponse {
    let prefix = word.strip_prefix(b"@").unwrap_or(word);
    let mut candidates = Vec::new();
    let mut push_host = |name: &[u8]| {
        push_prefixed_candidate(&mut candidates, name, prefix, <[u8]>::to_vec);
    };
    if let Ok(hosts_source) = fs::read("/etc/hosts") {
        for line in hosts_source.split(|byte| *byte == b'\n') {
            if trim_ascii(line).first() == Some(&b'#') {
                continue;
            }
            for host in host_names_in_line_bytes(line) {
                push_host(host);
            }
        }
    }
    if let Some(lines) = getent_lines_bytes("hosts") {
        for line in getent_line_refs(&lines) {
            for host in host_names_in_line_bytes(line) {
                push_host(host);
            }
        }
    }
    if let Some(home) = crate::home::env_home().map(PathBuf::from) {
        let path = home.join(".ssh").join("known_hosts");
        if let Ok(source) = fs::read(path) {
            for line in source.split(|byte| *byte == b'\n') {
                for host in known_host_names_in_line_bytes(line) {
                    push_host(host);
                }
            }
        }
    }
    for name in hooks.host_names(editor) {
        if name.starts_with(prefix) {
            candidates.push(CompletionCandidate::plain(name));
        }
    }
    CompletionResponse {
        common_prefix: None,
        candidates,
        options: Default::default(),
    }
}

fn join_user_completion(name: &[u8]) -> Vec<u8> {
    let mut replacement = Vec::with_capacity(name.len() + 2);
    replacement.push(b'~');
    replacement.extend_from_slice(name);
    replacement.push(b'/');
    replacement
}

fn push_prefixed_candidate(
    candidates: &mut Vec<CompletionCandidate>,
    name: &[u8],
    prefix: &[u8],
    replacement: impl Fn(&[u8]) -> Vec<u8>,
) {
    if name.starts_with(prefix) {
        candidates.push(CompletionCandidate::plain(replacement(name)));
    }
}

fn trim_ascii(line: &[u8]) -> &[u8] {
    let start = line
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(line.len());
    let end = line
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map(|pos| pos + 1)
        .unwrap_or(0);
    if start >= end { &[] } else { &line[start..end] }
}

fn passwd_user_name_bytes(line: &[u8]) -> Option<&[u8]> {
    let pos = line.iter().position(|byte| *byte == b':')?;
    Some(&line[..pos])
}

fn host_names_in_line_bytes(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    let end = line
        .iter()
        .position(|byte| *byte == b'#')
        .unwrap_or(line.len());
    let line = &line[..end];
    line.split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty())
        .skip(1)
}

fn getent_lines_bytes(table: &str) -> Option<Vec<u8>> {
    let output = Command::new("getent").arg(table).output().ok()?;
    output.status.success().then_some(output.stdout)
}

fn getent_line_refs(lines: &[u8]) -> impl Iterator<Item = &[u8]> {
    lines
        .split(|byte| *byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

fn known_host_names_in_line_bytes(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    let line = trim_ascii(line);
    let host_list: &[u8] = if line.is_empty() || line.starts_with(b"#") || line.starts_with(b"|") {
        &[]
    } else {
        let mut fields = line
            .split(u8::is_ascii_whitespace)
            .filter(|field| !field.is_empty());
        let first = fields.next().unwrap_or(&[]);
        if first == b"@cert-authority" || first == b"@revoked" {
            fields.next().unwrap_or(&[])
        } else {
            first
        }
    };
    host_list
        .split(|byte| *byte == b',')
        .map(trim_ascii)
        .filter(|host| !host.is_empty() && !host.starts_with(b"[") && !host.starts_with(b"|"))
}

/// Run only the `glob_expand` hook. A `None` return means the hook
/// declined; whether a queued edit cancels the pass is decided by the engine
/// after replaying the hook batch, where the true `edited` flag is known. A
/// queued `Undo` with an empty undo list, for example, rings the bell without
/// editing, so the engine must still fall through to [`glob_enumerate`].
pub(crate) fn glob_expand_matches(
    word: &[u8],
    hooks: &mut impl Hooks,
    editor: &mut HookEditor,
) -> Option<CompletionResponse> {
    hooks
        .glob_expand(word, editor)
        .map(filename_matches_response)
}

/// Built-in filesystem enumeration for glob patterns. Returns `None` for
/// non-pattern words so the caller falls through to interactive filename
/// lookup without quote context.
pub(crate) fn glob_enumerate(word: &[u8], utf8_locale: bool) -> Option<CompletionResponse> {
    use crate::completion::filename::glob_match_filename_bytes;
    if !word.iter().any(|byte| matches!(byte, b'*' | b'?' | b'[')) {
        // Let the editor run interactive filename lookup without quote context.
        return None;
    }
    let (dir_bytes, pattern, display_dir) = split_word_path_bytes(word);
    let Some(dir) = path_from_bytes(dir_bytes) else {
        return Some(filenames_response(Vec::new()));
    };
    let mut candidates = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let os_name = entry.file_name();
            let Some(name_bytes) = os_bytes(&os_name) else {
                continue;
            };
            if pattern.first() != Some(&b'.') && name_bytes.first() == Some(&b'.') {
                continue;
            }
            if !glob_match_filename_bytes(pattern, name_bytes, utf8_locale) {
                continue;
            }
            let replacement = join_display_dir(display_dir, name_bytes);
            candidates.push(CompletionCandidate::plain(replacement));
        }
    }
    Some(filenames_response(candidates))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::HookAccess;

    fn hosts_in_line(line: &[u8]) -> Vec<Vec<u8>> {
        host_names_in_line_bytes(line)
            .map(|host| host.to_vec())
            .collect()
    }

    #[test]
    fn hosts_line_discards_inline_comment_words() {
        assert_eq!(
            hosts_in_line(b"127.0.0.1 localhost myhost alias # comment prose words"),
            vec![b"localhost".to_vec(), b"myhost".to_vec(), b"alias".to_vec(),]
        );
    }

    #[test]
    fn hosts_line_ignores_full_line_comment() {
        assert!(hosts_in_line(b"# localhost myhost comment prose").is_empty());
    }

    fn known_hosts_in_line(line: &[u8]) -> Vec<Vec<u8>> {
        known_host_names_in_line_bytes(line)
            .map(|host| host.to_vec())
            .collect()
    }

    #[test]
    fn known_hosts_line_splits_plain_comma_separated_hosts() {
        assert_eq!(
            known_hosts_in_line(b"alpha,beta ssh-rsa AAAAB3NzaC1"),
            vec![b"alpha".to_vec(), b"beta".to_vec(),]
        );
    }

    #[test]
    fn known_hosts_cert_authority_marker_supplies_host_list() {
        assert_eq!(
            known_hosts_in_line(b"@cert-authority gamma,delta ssh-rsa AAAAB3NzaC1"),
            vec![b"gamma".to_vec(), b"delta".to_vec(),]
        );
    }

    #[test]
    fn known_hosts_revoked_marker_supplies_host_list() {
        assert_eq!(
            known_hosts_in_line(b"@revoked epsilon ssh-rsa AAAAB3NzaC1"),
            vec![b"epsilon".to_vec(),]
        );
    }

    #[test]
    fn known_hosts_marked_line_without_host_field_yields_no_candidates() {
        assert!(known_hosts_in_line(b"@cert-authority").is_empty());
        assert!(known_hosts_in_line(b"@revoked").is_empty());
    }

    #[test]
    fn known_hosts_line_keeps_hashed_and_bracketed_filtering() {
        assert!(known_hosts_in_line(b"|1|salt|hash ssh-rsa AAAAB3NzaC1").is_empty());
        assert!(
            known_hosts_in_line(b"@cert-authority |1|salt|hash ssh-rsa AAAAB3NzaC1").is_empty()
        );
        assert!(known_hosts_in_line(b"@revoked |1|salt|hash ssh-rsa AAAAB3NzaC1").is_empty());
        assert_eq!(
            known_hosts_in_line(b"@revoked plain,[10.0.0.1]:2222 ssh-rsa AAAAB3NzaC1"),
            vec![b"plain".to_vec(),]
        );
    }

    struct GlobNoneWithEdit;
    impl Hooks for GlobNoneWithEdit {
        fn glob_expand(
            &mut self,
            _pattern: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            editor.insert_text(b"X");
            None
        }
    }

    struct GlobNoneWithBell;
    impl Hooks for GlobNoneWithBell {
        fn glob_expand(
            &mut self,
            _pattern: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            editor.ring_bell();
            None
        }
    }

    struct GlobNoneWithUndo;
    impl Hooks for GlobNoneWithUndo {
        fn glob_expand(
            &mut self,
            _pattern: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            editor.undo();
            None
        }
    }

    fn glob_pattern_in_temp_dir(dir: &tempfile::TempDir) -> String {
        format!("{}/*", dir.path().display())
    }

    fn assert_enumerates_match(pattern: &str) {
        let response = glob_enumerate(pattern.as_bytes(), false)
            .expect("glob pattern must yield a response when the hook declines");
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.replacement.ends_with(b"matched")),
            "built-in enumeration must find the temp file, got {:?}",
            response.candidates
        );
    }

    #[test]
    fn glob_none_with_queued_edit_defers_to_engine_gate() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("matched"), "").unwrap();
        let pattern = glob_pattern_in_temp_dir(&dir);
        let mut hooks = GlobNoneWithEdit;
        let (hook_response, queued_edit) = crate::hooks::with_detached_hook_editor(|editor| {
            let response = glob_expand_matches(pattern.as_bytes(), &mut hooks, editor);
            (response, editor.has_queued_explicit_edit())
        });
        assert!(
            hook_response.is_none(),
            "a declining hook must return None from the hook step"
        );
        assert!(
            queued_edit,
            "InsertText must still queue an explicit edit so the engine's replay gate cancels"
        );
        // The builtin no longer suppresses enumeration here; the engine
        // cancels via the replay `edited` flag instead. The end-to-end
        // `glob_expand_none_with_edit_cancels_insertion` hook test proves the
        // pass still ends without enumerating once replayed.
        assert_enumerates_match(&pattern);
    }

    #[test]
    fn glob_none_without_edit_still_enumerates() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("matched"), "").unwrap();
        let pattern = glob_pattern_in_temp_dir(&dir);
        let mut hooks = ();
        let hook_response = crate::hooks::with_detached_hook_editor(|editor| {
            glob_expand_matches(pattern.as_bytes(), &mut hooks, editor)
        });
        assert!(
            hook_response.is_none(),
            "plain None must decline in the hook step"
        );
        assert_enumerates_match(&pattern);
    }

    #[test]
    fn glob_none_with_feedback_only_still_enumerates() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("matched"), "").unwrap();
        let pattern = glob_pattern_in_temp_dir(&dir);
        let mut hooks = GlobNoneWithBell;
        let (hook_response, queued_edit) = crate::hooks::with_detached_hook_editor(|editor| {
            let response = glob_expand_matches(pattern.as_bytes(), &mut hooks, editor);
            (response, editor.has_queued_explicit_edit())
        });
        assert!(
            hook_response.is_none(),
            "feedback-only hook must decline in the hook step"
        );
        assert!(!queued_edit, "ring_bell must not queue an explicit edit");
        assert_enumerates_match(&pattern);
    }

    #[test]
    fn glob_none_with_failed_undo_still_enumerates() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("matched"), "").unwrap();
        let pattern = glob_pattern_in_temp_dir(&dir);
        let mut hooks = GlobNoneWithUndo;
        let (hook_response, queued_edit) = crate::hooks::with_detached_hook_editor(|editor| {
            let response = glob_expand_matches(pattern.as_bytes(), &mut hooks, editor);
            (response, editor.has_queued_explicit_edit())
        });
        assert!(
            hook_response.is_none(),
            "declining undo hook must return None from the hook step"
        );
        // The pre-replay predicate still sees the queued Undo, but replay on
        // an empty undo list rings the bell and reports edited=false, so the
        // engine must still enumerate. The end-to-end
        // `glob_expand_failed_undo_still_expands` hook test proves it.
        assert!(
            queued_edit,
            "queued Undo must look explicit pre-replay even when it cannot edit"
        );
        assert_enumerates_match(&pattern);
    }
}
