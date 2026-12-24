#!/usr/bin/env bash
# Run the optional upstream-only primary Readline measurements in order.
set -euo pipefail
cd "$(dirname "$0")/../.."
bash .github/scripts/history-import-cursor.sh
bash .github/scripts/history-multiline-blank.sh primary
bash .github/scripts/readline-history-truncate.sh primary no-lf-only
python3 .github/scripts/readline-num-chars-to-read.py
python3 .github/scripts/readline-num-chars-to-read-change.py
python3 .github/scripts/readline-timeout-change.py
python3 .github/scripts/readline-insert-text.py
python3 .github/scripts/readline-ding-undo.py
python3 .github/scripts/readline-history-file-version.py
python3 .github/scripts/readline-history-multiline-transition.py
python3 .github/scripts/readline-history-comment-char.py
python3 .github/scripts/readline-timeout-hook-draft.py
python3 .github/scripts/readline-set-screen-size.py
python3 .github/scripts/readline-timeout-startup-budget.py
python3 .github/scripts/readline-echo-area-message.py
python3 .github/scripts/readline-set-prompt.py
python3 .github/scripts/readline-pre-input-hook.py
python3 .github/scripts/readline-pre-input-set-keymap.py
python3 .github/scripts/readline-full-quoting.py
python3 .github/scripts/readline-save-restore-prompt.py
python3 .github/scripts/readline-numeric-arg.py
python3 .github/scripts/readline-custom-redisplay.py
python3 .github/scripts/readline-redisplay-primitives.py
python3 .github/scripts/readline-signal-event-hook.py
python3 .github/scripts/bash-read-char-counts.py
bash .github/scripts/readline-installed-default.sh
bash .github/scripts/readline-output-stream-pinned.sh
bash .github/scripts/readline-literal-prompt.sh
bash .github/scripts/readline-event-hook.sh
bash .github/scripts/readline-input-available.sh
bash .github/scripts/readline-input-window.sh
bash .github/scripts/readline-termios.sh
bash .github/scripts/history-range.sh
bash .github/scripts/history-timestamp.sh
bash .github/scripts/history-total-bytes.sh
bash .github/scripts/history-multiline-limit.sh primary
bash .github/scripts/history-joined-eof.sh primary
bash .github/scripts/history-position.sh
bash .github/scripts/history-expansion.sh
bash .github/scripts/history-expand-reuse.sh primary
bash .github/scripts/history-search-offset.sh primary
bash .github/scripts/history-search-offset.sh primary nul-query
bash .github/scripts/readline-sigint.sh
bash .github/scripts/readline-sigwinch.sh
bash .github/scripts/readline-sigquit.sh
bash .github/scripts/readline-paste.sh
bash .github/scripts/readline-include-users.sh
bash .github/scripts/readline-include-paths.sh
bash .github/scripts/readline-include-cycle.sh
bash .github/scripts/readline-include-depth.sh
bash .github/scripts/readline-horizontal-render.sh
bash .github/scripts/readline-unicode-width.sh
bash .github/scripts/readline-inputrc-variable-rhs.sh primary
bash .github/scripts/readline-inputrc-variable-rhs.sh primary term
bash .github/scripts/readline-inputrc-variable-rhs.sh primary conditions
bash .github/scripts/readline-inputrc-variable-rhs.sh primary version-inequality
bash .github/scripts/readline-inputrc-variable-rhs.sh primary version-equality
bash .github/scripts/readline-inputrc-variable-rhs.sh primary version-double-equality
bash .github/scripts/readline-inputrc-variable-rhs.sh primary mode-vi-true
bash .github/scripts/readline-inputrc-variable-rhs.sh primary application-case
bash .github/scripts/readline-inputrc-variable-rhs.sh primary application-case-reverse
bash .github/scripts/readline-inputrc-variable-rhs.sh primary application-prefix
bash .github/scripts/readline-inputrc-variable-rhs.sh primary application-name-prefix
bash .github/scripts/readline-invalid-history-search.sh primary
bash .github/scripts/readline-invalid-history-search.sh primary prefix
bash .github/scripts/readline-invalid-history-search.sh primary unicode-prefix
bash .github/scripts/readline-invalid-history-search.sh primary unicode-incremental
bash .github/scripts/readline-invalid-history-search.sh primary c-locale-incremental
bash .github/scripts/readline-invalid-history-search.sh primary c-locale-input-meta-incremental
bash .github/scripts/readline-invalid-history-search.sh primary c-locale-input-meta-ascii-prefix
bash .github/scripts/readline-invalid-history-search.sh primary unicode-expansion-incremental
bash .github/scripts/readline-invalid-history-search.sh primary unicode-forward-incremental
bash .github/scripts/readline-invalid-history-search.sh primary unicode-forward-expansion-incremental
bash .github/scripts/readline-invalid-history-search.sh primary unicode-query-expansion-incremental
bash .github/scripts/readline-invalid-history-search.sh primary unicode-forward-query-expansion-incremental
bash .github/scripts/readline-stream-eof.sh primary
bash .github/scripts/readline-history-truncate.sh primary
bash .github/scripts/history-append.sh primary
bash .github/scripts/history-write-mode.sh primary
bash .github/scripts/readline-include-paths.sh --home-unset-only
bash .github/scripts/readline-include-paths.sh --tilde-home-unset-only
bash .github/scripts/readline-include-paths.sh --vi-tilde-home-unset-only
bash .github/scripts/readline-include-paths.sh --home-empty-only
bash .github/scripts/readline-include-paths.sh --tilde-home-empty-only
bash .github/scripts/readline-include-paths.sh --vi-tilde-home-empty-only
bash .github/scripts/readline-include-paths.sh --vi-tilde-home-nonempty-only
bash .github/scripts/readline-include-paths.sh --tilde-home-nonempty-only
bash .github/scripts/readline-include-paths.sh --tilde-named-user-only
bash .github/scripts/readline-include-paths.sh --filename-named-user-expand-tilde-off-only
bash .github/scripts/readline-include-paths.sh --filename-named-user-only
bash .github/scripts/readline-include-paths.sh --filename-home-unset-only
bash .github/scripts/readline-include-paths.sh --filename-bare-tilde-home-empty-only
bash .github/scripts/readline-include-paths.sh --filename-bare-tilde-home-nonempty-only
bash .github/scripts/readline-include-paths.sh --filename-bare-tilde-home-nonempty-expand-tilde-off-only
bash .github/scripts/readline-include-paths.sh --filename-bare-tilde-home-unset-expand-tilde-off-only
bash .github/scripts/readline-include-paths.sh --filename-bare-tilde-home-empty-expand-tilde-off-only
bash .github/scripts/readline-include-paths.sh --filename-home-nonempty-expand-tilde-off-only
bash .github/scripts/readline-include-paths.sh --filename-home-nonempty-only
bash .github/scripts/readline-include-paths.sh --vi-tilde-named-user-only
bash .github/scripts/readline-include-paths.sh --unreadable-only
bash .github/scripts/readline-include-paths.sh --bare-cr-only
bash .github/scripts/readline-include-paths.sh --conditional-crlf-only
bash .github/scripts/history-home-unset.sh
python3 .github/scripts/readline-crlf-set-value.py
python3 .github/scripts/readline-completion-mark-symlink-dirs.py
python3 .github/scripts/readline-completion-mark-directories.py
python3 .github/scripts/readline-menu-completion-entry.py
python3 .github/scripts/readline-completion-pruning.py
python3 .github/scripts/readline-undo-records.py
bash .github/scripts/readline-history-quick-substitution.sh
