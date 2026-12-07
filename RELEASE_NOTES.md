Default history reads can select a no-file policy when no home directory is configured, while preserving the current-directory fallback.
Blocking-read command hooks and active host-driven sessions can now change bindings, variables, inputrc, application name, active keymap, and redisplay; subsequent dispatches and redraws use those changes.
`ReadLineSession::with_configuration` now restores an active completion confirmation or pager prompt after reporting inputrc diagnostics.
