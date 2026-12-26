#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BindFunctionKind {
    Editor,
    Embedder,
}

// Function names accepted by the bind/inputrc surface and printed by `bind -l`.
// Names classified as `Embedder` are dispatched through Hooks.
pub(crate) const BIND_FUNCTION_NAMES: &[&str] = &[
    "abort",
    "accept-line",
    "alias-expand-line",
    "arrow-key-prefix",
    "backward-byte",
    "backward-char",
    "backward-delete-char",
    "backward-kill-line",
    "backward-kill-word",
    "backward-word",
    "bash-vi-complete",
    "beginning-of-history",
    "beginning-of-line",
    "bracketed-paste-begin",
    "call-last-kbd-macro",
    "capitalize-word",
    "character-search",
    "character-search-backward",
    "clear-display",
    "clear-screen",
    "complete",
    "complete-command",
    "complete-filename",
    "complete-hostname",
    "complete-into-braces",
    "complete-username",
    "complete-variable",
    "copy-backward-word",
    "copy-forward-word",
    "copy-region-as-kill",
    "dabbrev-expand",
    "delete-char",
    "delete-char-or-list",
    "delete-horizontal-space",
    "digit-argument",
    "display-shell-version",
    "do-lowercase-version",
    "downcase-word",
    "dump-functions",
    "dump-macros",
    "dump-variables",
    "dynamic-complete-history",
    "edit-and-execute-command",
    "emacs-editing-mode",
    "end-kbd-macro",
    "end-of-history",
    "end-of-line",
    "exchange-point-and-mark",
    "execute-named-command",
    "export-completions",
    "fetch-history",
    "forward-backward-delete-char",
    "forward-byte",
    "forward-char",
    "forward-search-history",
    "forward-word",
    "glob-complete-word",
    "glob-expand-word",
    "glob-list-expansions",
    "history-and-alias-expand-line",
    "history-expand-line",
    "history-search-backward",
    "history-search-forward",
    "history-substring-search-backward",
    "history-substring-search-forward",
    "insert-comment",
    "insert-completions",
    "insert-last-argument",
    "kill-line",
    "kill-region",
    "kill-whole-line",
    "kill-word",
    "magic-space",
    "menu-complete",
    "menu-complete-backward",
    "next-history",
    "next-screen-line",
    "non-incremental-forward-search-history",
    "non-incremental-forward-search-history-again",
    "non-incremental-reverse-search-history",
    "non-incremental-reverse-search-history-again",
    "old-menu-complete",
    "operate-and-get-next",
    "overwrite-mode",
    "possible-command-completions",
    "possible-completions",
    "possible-filename-completions",
    "possible-hostname-completions",
    "possible-username-completions",
    "possible-variable-completions",
    "previous-history",
    "previous-screen-line",
    "print-last-kbd-macro",
    "quoted-insert",
    "re-read-init-file",
    "redraw-current-line",
    "reverse-search-history",
    "revert-line",
    "self-insert",
    "set-mark",
    "shell-backward-kill-word",
    "shell-backward-word",
    "shell-expand-line",
    "shell-forward-word",
    "shell-kill-word",
    "shell-transpose-words",
    "skip-csi-sequence",
    "spell-correct-word",
    "start-kbd-macro",
    "tab-insert",
    "tilde-expand",
    "transpose-chars",
    "transpose-words",
    "tty-status",
    "undo",
    "universal-argument",
    "unix-filename-rubout",
    "unix-line-discard",
    "unix-word-rubout",
    "upcase-word",
    "vi-append-eol",
    "vi-append-mode",
    "vi-arg-digit",
    "vi-bWord",
    "vi-back-to-indent",
    "vi-backward-bigword",
    "vi-backward-word",
    "vi-bword",
    "vi-change-case",
    "vi-change-char",
    "vi-change-to",
    "vi-char-search",
    "vi-column",
    "vi-complete",
    "vi-delete",
    "vi-delete-to",
    "vi-eWord",
    "vi-edit-and-execute-command",
    "vi-editing-mode",
    "vi-end-bigword",
    "vi-end-word",
    "vi-eof-maybe",
    "vi-eword",
    "vi-fWord",
    "vi-fetch-history",
    "vi-first-print",
    "vi-forward-bigword",
    "vi-forward-word",
    "vi-fword",
    "vi-goto-mark",
    "vi-insert-beg",
    "vi-insertion-mode",
    "vi-match",
    "vi-movement-mode",
    "vi-next-word",
    "vi-overstrike",
    "vi-overstrike-delete",
    "vi-prev-word",
    "vi-put",
    "vi-redo",
    "vi-replace",
    "vi-rubout",
    "vi-search",
    "vi-search-again",
    "vi-set-mark",
    "vi-subst",
    "vi-tilde-expand",
    "vi-undo",
    "vi-unix-word-rubout",
    "vi-yank-arg",
    "vi-yank-pop",
    "vi-yank-to",
    "yank",
    "yank-last-arg",
    "yank-nth-arg",
    "yank-pop",
];

pub(crate) const EXTRA_BIND_FUNCTION_NAMES: &[&str] = &["end-of-file", "prefix-meta"];

const EMBEDDER_BIND_FUNCTION_NAMES: &[&str] = &[
    "alias-expand-line",
    "display-shell-version",
    "history-and-alias-expand-line",
    "shell-expand-line",
    "tty-status",
];

pub(crate) fn bind_function_kind(value: &str) -> Option<BindFunctionKind> {
    if EXTRA_BIND_FUNCTION_NAMES.binary_search(&value).is_ok() {
        return Some(BindFunctionKind::Editor);
    }
    if BIND_FUNCTION_NAMES.binary_search(&value).is_err() {
        return None;
    }
    if EMBEDDER_BIND_FUNCTION_NAMES.binary_search(&value).is_ok() {
        Some(BindFunctionKind::Embedder)
    } else {
        Some(BindFunctionKind::Editor)
    }
}

pub(crate) fn is_bindable_function_name(value: &str) -> bool {
    bind_function_kind(value).is_some()
}

/// Sushline-specific command enabled by the `sushline-vi-registers` variable.
pub(crate) const SUSHLINE_VI_REGISTER_COMMAND: &str = "vi-set-register";

pub(crate) fn bind_function_names(
    vi_registers_enabled: bool,
) -> std::borrow::Cow<'static, [&'static str]> {
    if vi_registers_enabled {
        let mut names = BIND_FUNCTION_NAMES.to_vec();
        names.push(SUSHLINE_VI_REGISTER_COMMAND);
        names.sort_unstable();
        std::borrow::Cow::Owned(names)
    } else {
        std::borrow::Cow::Borrowed(BIND_FUNCTION_NAMES)
    }
}

/// GNU function-name groups whose members share one function identity;
/// the first member is the canonical name stored for bindings in any
/// spelling. Probed exhaustively against GNU Bash 5.3/Readline 8.3p6:
/// binding any member makes every member (in any case) report the
/// binding, and each vi word group executes the big-word motion; all
/// other names are singletons.
pub(crate) const FUNCTION_ALIAS_GROUPS: &[&[&str]] = &[
    &["insert-last-argument", "yank-last-arg"],
    &["vi-bWord", "vi-backward-bigword", "vi-bword"],
    &["vi-eWord", "vi-end-bigword", "vi-eword"],
    &["vi-fWord", "vi-forward-bigword", "vi-fword"],
];

/// Resolve a function name the way GNU lookup does: case-insensitively,
/// with alias-group members resolving to the group's canonical name.
/// Returns `None` when no known name matches in any case.
pub(crate) fn canonical_bind_function_name(
    value: &str,
    vi_registers_enabled: bool,
) -> Option<&'static str> {
    FUNCTION_ALIAS_GROUPS
        .iter()
        .find(|group| group.iter().any(|name| name.eq_ignore_ascii_case(value)))
        .map(|group| group[0])
        .or_else(|| {
            bind_function_names(vi_registers_enabled)
                .iter()
                .copied()
                .find(|name| name.eq_ignore_ascii_case(value))
        })
        .or_else(|| {
            EXTRA_BIND_FUNCTION_NAMES
                .iter()
                .find(|name| name.eq_ignore_ascii_case(value))
                .copied()
        })
}

pub(crate) fn is_bindable_function_name_with_registers(
    value: &str,
    vi_registers_enabled: bool,
) -> bool {
    if value == SUSHLINE_VI_REGISTER_COMMAND {
        return vi_registers_enabled;
    }
    is_bindable_function_name(value)
}
