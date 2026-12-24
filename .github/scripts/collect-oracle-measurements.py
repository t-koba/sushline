#!/usr/bin/env python3
"""Collect every required oracle measurement report into one role bundle.

Each bundle keeps the current flat report filenames for the primary/replica
agreement checks and records each report's origin and role in a manifest. All
required reports must be present; available reports are still staged so the
bundle upload can run after a measurement failure for diagnosis.
"""

import os
import shutil
import sys
from pathlib import Path

MANIFEST = "bundle-manifest.tsv"

PRIMARY_REPORTS = (
    "/tmp/readline_termios.out",
    "/tmp/readline_input_window_probe.out",
    "/tmp/readline_sigint.out",
    "/tmp/readline_sigwinch.out",
    "/tmp/readline_sigquit.out",
    "/tmp/readline_paste.out",
    "/tmp/readline_named_include.out",
    "/tmp/readline_include_paths.out",
    "/tmp/readline_inputrc_variable_rhs.out",
    "/tmp/readline_inputrc_term.out",
    "/tmp/readline_inputrc_conditions.out",
    "/tmp/readline_inputrc_version_inequality.out",
    "/tmp/readline_inputrc_version_equality.out",
    "/tmp/readline_inputrc_version_double_equality.out",
    "/tmp/readline_inputrc_mode_vi_true.out",
    "/tmp/readline_inputrc_application_case.out",
    "/tmp/readline_inputrc_application_case_reverse.out",
    "/tmp/readline_inputrc_application_prefix.out",
    "/tmp/readline_inputrc_application_name_prefix.out",
    "/tmp/readline_include_cycle.out",
    "/tmp/readline_include_depth.out",
    "/tmp/readline_include_depth_32.out",
    "/tmp/readline_horizontal_render.out",
    "/tmp/readline_unicode_width.out",
    "/tmp/readline_invalid_history_search.out",
    "/tmp/readline_invalid_history_prefix_search.out",
    "/tmp/readline_unicode_history_prefix_search.out",
    "/tmp/readline_unicode_history_incremental_search.out",
    "/tmp/readline_c_locale_history_incremental_search.out",
    "/tmp/readline_c_locale_input_meta_history_incremental_search.out",
    "/tmp/readline_c_locale_input_meta_history_ascii_prefix_search.out",
    "/tmp/readline_unicode_history_expansion_incremental_search.out",
    "/tmp/readline_unicode_history_forward_incremental_search.out",
    "/tmp/readline_unicode_history_forward_expansion_incremental_search.out",
    "/tmp/readline_unicode_history_query_expansion_incremental_search.out",
    "/tmp/readline_unicode_history_forward_query_expansion_incremental_search.out",
    "/tmp/readline_stream_eof_primary.out",
    "/tmp/history_truncate_primary.out",
    "/tmp/history_append_primary.out",
    "/tmp/history_write_mode_primary.out",
    "/tmp/history_multiline_limit_primary.out",
    "/tmp/history_joined_eof_primary.out",
    "/tmp/history_expand_reuse_primary.out",
    "/tmp/history_search_offset_primary.out",
    "/tmp/history_search_nul_primary.out",
    "/tmp/history_range_per_line.out",
    "/tmp/history_range_joined.out",
    "/tmp/history_range_plain_joined.out",
    "/tmp/history_range_late_record.out",
    "/tmp/history_range_blank_lines.out",
    "/tmp/history_range_blank_lines_joined.out",
    "/tmp/history_range_plain_blank_lines.out",
    "/tmp/history_range_plain_blank_lines_joined.out",
    "/tmp/history_range_blank_line_edges_timestamped.out",
    "/tmp/history_range_blank_line_edges_plain.out",
    "/tmp/history_range_blank_line_edges_joined_timestamped.out",
    "/tmp/history_range_blank_line_edges_joined_plain.out",
    "/tmp/history_range_edge_timestamped.out",
    "/tmp/history_range_edge_plain.out",
    "/tmp/history_range_oob_timestamped.out",
    "/tmp/history_range_oob_plain.out",
    "/tmp/history_full_blank_timestamped_mode0.out",
    "/tmp/history_full_blank_timestamped_mode1.out",
    "/tmp/history_full_blank_plain_mode0.out",
    "/tmp/history_full_blank_plain_mode1.out",
    "/tmp/history_full_blank_leading_mode0.out",
    "/tmp/history_full_blank_leading_mode1.out",
    "/tmp/history_full_blank_gap_mode0.out",
    "/tmp/history_full_blank_gap_mode1.out",
    "/tmp/history_full_crlf_plain_mode0.out",
    "/tmp/history_full_crlf_plain_mode1.out",
    "/tmp/history_full_crlf_timestamped_mode0.out",
    "/tmp/history_full_crlf_timestamped_mode1.out",
    "/tmp/history_full_crlf_entries.out",
    "/tmp/history_full_nul_plain.out",
    "/tmp/history_full_nul_leading.out",
    "/tmp/history_full_nul_timestamped.out",
    "/tmp/history_full_nul_eof_unterminated.out",
    "/tmp/history_full_nul_eof_terminated.out",
    "/tmp/history_full_nul_eof.out",
    "/tmp/history_full_nul_eof_joined_unterminated.out",
    "/tmp/history_full_nul_eof_joined_terminated.out",
    "/tmp/history_full_nul_eof_joined.out",
    "/tmp/history_timestamp_nul.out",
    "/tmp/history_time.out",
    "/tmp/history_position.out",
    "/tmp/history_position_append.out",
    "/tmp/history_position_remove.out",
    "/tmp/history_position_replace.out",
    "/tmp/history_position_unstifle.out",
    "/tmp/history_position_clear.out",
    "/tmp/history_position_set_pos.out",
    "/tmp/history_position_navigation.out",
    "/tmp/history_position_search_pos.out",
    "/tmp/history_import_cursor.out",
    "/tmp/history_expand.out",
    "/tmp/history_multiline_blank_primary.out",
    "/tmp/history_truncate_primary_no_lf.out",
    "$RUNNER_TEMP/readline_num_chars_to_read_change.json",
    "$RUNNER_TEMP/readline_set_prompt.json",
    "$RUNNER_TEMP/readline_pre_input_hook.json",
    "$RUNNER_TEMP/readline_pre_input_set_keymap.json",
    "$RUNNER_TEMP/readline_full_quoting.json",
    "$RUNNER_TEMP/readline_save_restore_prompt.json",
    "$RUNNER_TEMP/readline_redisplay_primitives.json",
    "$RUNNER_TEMP/readline_signal_event_hook.json",
    "/tmp/readline_include_home_unset.out",
    "/tmp/readline_tilde_home_unset.out",
    "/tmp/readline_tilde_home_unset_vi.out",
    "/tmp/readline_include_home_empty.out",
    "/tmp/readline_tilde_home_empty.out",
    "/tmp/readline_tilde_home_empty_vi.out",
    "/tmp/readline_tilde_home_nonempty_vi.out",
    "/tmp/readline_tilde_home_nonempty.out",
    "/tmp/readline_tilde_named_user.out",
    "/tmp/readline_tilde_named_user_filename_off.out",
    "/tmp/readline_tilde_named_user_filename.out",
    "/tmp/readline_tilde_home_unset_filename.out",
    "/tmp/readline_tilde_home_empty_filename_bare.out",
    "/tmp/readline_tilde_home_nonempty_filename_bare.out",
    "/tmp/readline_tilde_home_nonempty_filename_bare_off.out",
    "/tmp/readline_tilde_home_unset_filename_bare_off.out",
    "/tmp/readline_tilde_home_empty_filename_bare_off.out",
    "/tmp/readline_tilde_home_nonempty_filename_off.out",
    "/tmp/readline_tilde_home_nonempty_filename.out",
    "/tmp/readline_tilde_named_user_vi.out",
    "/tmp/readline_include_unreadable.out",
    "/tmp/readline_include_bare_cr.out",
    "/tmp/readline_conditional_crlf.out",
    "/tmp/history_home_unset.out",
    "$RUNNER_TEMP/readline_crlf_set_value.json",
)

REPLICA_REPORTS = (
    "/tmp/readline_include_depth.out",
    "/tmp/readline_include_depth_32.out",
    "/tmp/readline_horizontal_render.out",
    "/tmp/readline_stream_eof_replica.out",
    "/tmp/readline_invalid_history_search.out",
    "/tmp/readline_invalid_history_prefix_search.out",
    "/tmp/readline_unicode_history_prefix_search.out",
    "/tmp/readline_unicode_history_incremental_search.out",
    "/tmp/readline_c_locale_history_incremental_search.out",
    "/tmp/readline_c_locale_input_meta_history_incremental_search.out",
    "/tmp/readline_c_locale_input_meta_history_ascii_prefix_search.out",
    "/tmp/readline_unicode_history_expansion_incremental_search.out",
    "/tmp/readline_unicode_history_forward_incremental_search.out",
    "/tmp/readline_unicode_history_forward_expansion_incremental_search.out",
    "/tmp/readline_unicode_history_query_expansion_incremental_search.out",
    "/tmp/readline_unicode_history_forward_query_expansion_incremental_search.out",
    "/tmp/readline_unicode_width.out",
    "/tmp/history_truncate_replica.out",
    "/tmp/history_append_replica.out",
    "/tmp/history_write_mode_replica.out",
    "/tmp/history_multiline_limit_replica.out",
    "/tmp/history_joined_eof_replica.out",
    "/tmp/history_expand_reuse_replica.out",
    "/tmp/history_search_offset_replica.out",
    "/tmp/history_search_nul_replica.out",
    "/tmp/readline_inputrc_application_name_prefix.out",
    "/tmp/readline_inputrc_application_prefix.out",
    "/tmp/readline_inputrc_application_case_reverse.out",
    "/tmp/readline_inputrc_application_case.out",
    "/tmp/readline_inputrc_version_inequality.out",
    "/tmp/readline_inputrc_version_equality.out",
    "/tmp/readline_inputrc_version_double_equality.out",
    "/tmp/readline_inputrc_mode_vi_true.out",
    "/tmp/readline_inputrc_conditions.out",
    "/tmp/readline_inputrc_term.out",
    "/tmp/readline_inputrc_variable_rhs.out",
)

REPORTS = {"primary": PRIMARY_REPORTS, "replica": REPLICA_REPORTS}


def resolve(origin):
    prefix = "$RUNNER_TEMP/"
    if origin.startswith(prefix):
        runner_temp = os.environ.get("RUNNER_TEMP")
        if not runner_temp:
            raise SystemExit("RUNNER_TEMP is required for runner-temp reports")
        return Path(runner_temp, origin[len(prefix):])
    return Path(origin)


def collect(role, destination, origins=None):
    destination = Path(destination)
    destination.mkdir(parents=True, exist_ok=False)
    seen = set()
    manifest = ["role\torigin\tfile\tstatus\n"]
    missing = []
    for origin in (REPORTS[role] if origins is None else origins):
        source = resolve(origin)
        if source.name in seen:
            raise SystemExit(f"duplicate report filename in {role} bundle: {source.name}")
        seen.add(source.name)
        if source.is_file():
            shutil.copyfile(source, destination / source.name)
            status = "present"
        else:
            status = "missing"
            missing.append(origin)
        manifest.append(f"{role}\t{source}\t{source.name}\t{status}\n")
    (destination / MANIFEST).write_text("".join(manifest), encoding="utf-8")
    if missing:
        raise SystemExit(
            f"{role} bundle is missing {len(missing)} required report(s): "
            + ", ".join(missing)
        )


def self_test():
    import tempfile

    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        present = root / "present.out"
        present.write_text("report=present\n", encoding="utf-8")
        missing = root / "missing.out"
        destination = root / "bundle"
        try:
            collect("primary", destination, [str(present), str(missing)])
        except SystemExit as error:
            if "missing 1 required report(s)" not in str(error):
                raise SystemExit(f"unexpected missing-report failure: {error}") from None
        else:
            raise SystemExit("collector accepted a missing required report")
        manifest = (destination / MANIFEST).read_text(encoding="utf-8").splitlines()
        expected = [
            "role\torigin\tfile\tstatus",
            f"primary\t{present}\tpresent.out\tpresent",
            f"primary\t{missing}\tmissing.out\tmissing",
        ]
        if manifest != expected:
            raise SystemExit(f"collector manifest mismatch: {manifest!r}")
        protected = destination / "preserve-me"
        protected.write_text("keep\n", encoding="utf-8")
        try:
            collect("primary", destination, [str(missing)])
        except FileExistsError:
            pass
        else:
            raise SystemExit("collector reused an existing destination")
        if protected.read_text(encoding="utf-8") != "keep\n":
            raise SystemExit("collector modified an existing destination")
        complete = root / "complete"
        collect("replica", complete, [str(present)])
        if (complete / "present.out").read_text(encoding="utf-8") != "report=present\n":
            raise SystemExit("collector did not retain a required report")


def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return
    if len(sys.argv) != 3 or sys.argv[1] not in REPORTS:
        raise SystemExit(f"usage: {sys.argv[0]} {{primary|replica}} DEST")
    collect(sys.argv[1], sys.argv[2])


if __name__ == "__main__":
    main()
