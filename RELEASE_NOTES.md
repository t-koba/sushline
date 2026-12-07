Default history reads can select a no-file policy when no home directory is configured, while preserving the current-directory fallback.
Blocking-read command hooks and active host-driven sessions can now change bindings, variables, inputrc, application name, active keymap, and redisplay; subsequent dispatches and redraws use those changes.
`ReadLineSession::with_configuration` now restores an active completion confirmation or pager prompt after reporting inputrc diagnostics.
The compatibility guide now documents the measured GNU Readline 8.3-p6 history-grouping sequence and distinguishes it from Sushline's explicit per-read grouping policy.
`Hooks::pre_input` now takes `&mut BindApi` so a read can configure bindings and inputrc variables before pending macro replay and terminal input dispatch; it keeps its optional `Edit` return and cannot replace the active prompt.
