`Hooks::pre_prompt` now receives `&mut PrePromptEditor` for initial edits; `Hooks::pre_input` now receives one `&mut PreInputEditor` for edits, deferred prompt replacement, binding/keymap and inputrc configuration, and an exact per-read byte cutoff. The separate `pre_input_prompt` method is removed without a compatibility shim; startup order and redraw behavior remain unchanged.
`Hooks::pre_input` can now select the dispatch keymap with `PreInputEditor::select_keymap`, so the chosen map handles the first input byte; in Emacs mode the selection stays current for later reads, while vi mode starts each read in the insertion map.
`CompletionOptions.fullquote` now applies `Hooks::filename_quote_characters` to non-filename candidates as GNU Readline's `rl_full_quoting_desired` does, so application quote bytes are honored whenever filename-style quoting is forced.
`Hooks::quote_completion`'s context now reports whether the completion has multiple matches, so application quoting functions can mirror GNU Readline's `MULT_MATCH` and `SINGLE_MATCH` handling.
`History::history_search_prefix_bytes` and `History::history_search_pos_bytes` now accept arbitrary byte needles, including invalid UTF-8, for GNU `history_search_prefix` and `history_search_pos`-style lookups.
History::replace_bytes now replaces raw line bytes and returns the previous entry; the UTF-8 replacement API shares the same metadata and cursor behavior.
History file notes now identify the NUL-import default, numeric cursor preservation on in-place loads, and the measured symlink-target mode option.
History expansion documentation now distinguishes bytes-only stateful calls from status-bearing calls that preserve cross-call session state.
History file truncation now searches backward for a short retained suffix instead of rescanning the discarded prefix.
Default History reads and loads can now combine HOME-unset handling with explicit file parsing options.
History exposes the absolute event-number base so callers can label resident entries after capped appends.
Capped History file loads now preserve event bases and saved-cursor behavior as if all records were imported.
The History compatibility crosswalk now records pinned GNU event-base results for capped imports and distinguishes them from applying a cap after loading.
`CompletionOptions::mark_symlinked_directories` optionally overrides `mark-symlinked-directories` for one application response, so symlink-to-directory insertion can follow the callback with `mark-directories` as the gate; unset keeps editor policy and listing/export are unchanged.
History truncation with a zero limit now empties nonempty files without line feeds.
`CompletionOptions::mark_directories` optionally overrides `mark-directories` for one application response, so ordinary-directory insertion and listing can follow the callback; unset keeps editor policy and symlink/export are unchanged.
`CompletionOptions::mark_directories` also sets symlink-to-directory listing slashes for the response, regardless of `mark-symlinked-directories`; it does not change symlink insertion or exported results.
