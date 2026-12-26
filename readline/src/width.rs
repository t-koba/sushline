//! Shared terminal cell-width helpers.
//!
//! This module intentionally keeps three different meanings separate:
//! ANSI-aware output measurement, buffer render measurement, and prompt marker
//! parsing. The rules differ and should not be collapsed into one function.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Returns the terminal cell width of a Unicode scalar value.
///
/// Control characters are explicitly zero width so measurement does not
/// depend on upstream width-table churn (`None` vs `Some(1)`).
pub(crate) fn char_width(ch: char) -> usize {
    if ch.is_control() {
        return 0;
    }
    // Bash 5.3 under C.UTF-8 advances one physical column for each halfwidth
    // katakana voicing mark. The pinned 0.1.x table assigns them zero cells,
    // so correct only these two scalars instead of upgrading the table.
    if matches!(ch, '\u{ff9e}' | '\u{ff9f}') {
        return 1;
    }
    unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0)
}

/// Returns the terminal cell width of one grapheme cluster.
///
/// The cluster is measured as a string so emoji ZWJ, regional-indicator,
/// keycap and variation-selector sequences occupy one display cell range.
/// Controls keep their scalar zero width, and the halfwidth katakana voicing
/// override from [`char_width`] is retained.
pub(crate) fn cluster_width(cluster: &str) -> usize {
    let mut chars = cluster.chars();
    let Some(first) = chars.next() else {
        return 0;
    };
    if chars.next().is_none() {
        return char_width(first);
    }
    if cluster.chars().any(char::is_control) {
        return cluster.chars().map(char_width).sum();
    }
    let mut width = cluster.width();
    for ch in cluster.chars() {
        if matches!(ch, '\u{ff9e}' | '\u{ff9f}') {
            width += 1;
        }
    }
    width
}

/// Returns the terminal cell width of text after segmenting it into grapheme
/// clusters.
pub(crate) fn text_width(text: &str) -> usize {
    text.graphemes(true).map(cluster_width).sum()
}

/// Returns visible width after removing readline hidden prompt markers and
/// terminal escape sequences.
pub(crate) fn visible_width(value: &str) -> usize {
    let mut width = 0;
    let mut run = String::new();
    let flush = |run: &mut String, width: &mut usize| {
        *width += text_width(run);
        run.clear();
    };
    let mut chars = value.chars().peekable();
    let mut hidden = false;
    while let Some(ch) = chars.next() {
        if ch == '\x01' {
            flush(&mut run, &mut width);
            hidden = true;
            continue;
        }
        if ch == '\x02' {
            flush(&mut run, &mut width);
            hidden = false;
            continue;
        }
        if hidden {
            continue;
        }
        if ch == '\x1b' {
            flush(&mut run, &mut width);
            consume_escape_tail(&mut chars);
        } else {
            run.push(ch);
        }
    }
    flush(&mut run, &mut width);
    width
}

/// Returns visible width of the last `\\n`-separated line.
pub(crate) fn last_line_width(value: &str) -> usize {
    value.rsplit('\n').next().map(visible_width).unwrap_or(0)
}

/// Consumes the tail of a terminal escape sequence after the leading ESC.
/// CSI (`ESC [`) runs to the first `@`..=`~` byte, OSC (`ESC ]`) runs to BEL
/// or `ESC \`, and any other ESC consumes one following byte when present.
fn consume_escape_tail<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) {
    match chars.peek().copied() {
        Some('[') => {
            chars.next();
            for ch in chars.by_ref() {
                if ('@'..='~').contains(&ch) {
                    break;
                }
            }
        }
        Some(']') => {
            chars.next();
            let mut previous = '\0';
            for ch in chars.by_ref() {
                if ch == '\x07' || (previous == '\x1b' && ch == '\\') {
                    break;
                }
                previous = ch;
            }
        }
        _ => {
            chars.next();
        }
    }
}

/// Advances one cell across a wrapped line, returning added rows and new column.
pub(crate) fn advance_cell(col: usize, width: usize, columns: usize) -> (usize, usize) {
    let mut col = col;
    let mut rows = 0usize;
    if width > 0 && col + width > columns {
        rows += 1;
        col = 0;
    }
    col += width;
    if col >= columns {
        rows += col / columns;
        col %= columns;
    }
    (rows, col)
}

/// Measures rendered output once, returning terminal rows and whether output
/// ends exactly at the wrap boundary.
pub(crate) fn measured_rows_for_output(output: &str, columns: usize) -> (u16, bool) {
    let metrics = measure_output_with_tab_interval(output.chars(), columns, None, 0);
    (metrics.rows, metrics.pending_wrap)
}

/// Measures terminal output with a periodic horizontal-tab stop interval.
pub(crate) fn measured_rows_for_output_with_tab_interval(
    output: &str,
    columns: usize,
    tab_interval: usize,
) -> (u16, bool) {
    let metrics =
        measure_output_with_tab_interval(output.chars(), columns, Some(tab_interval.max(1)), 0);
    (metrics.rows, metrics.pending_wrap)
}

/// Last-line cursor width after terminal tab expansion and wrapping.
pub(crate) fn last_line_width_for_output_with_tab_interval(
    output: &str,
    columns: usize,
    tab_interval: usize,
) -> usize {
    measure_output_with_tab_interval(output.chars(), columns, Some(tab_interval.max(1)), 0)
        .last_line_width
}

/// Measures terminal output starting at `start_col` (host-observed origin).
pub(crate) fn measured_rows_for_output_with_tab_interval_from(
    output: &str,
    columns: usize,
    tab_interval: usize,
    start_col: usize,
) -> (u16, bool) {
    let metrics = measure_output_with_tab_interval(
        output.chars(),
        columns,
        Some(tab_interval.max(1)),
        start_col,
    );
    (metrics.rows, metrics.pending_wrap)
}

/// Last-line width when output starts at `start_col` (host-observed origin).
pub(crate) fn last_line_width_for_output_with_tab_interval_from(
    output: &str,
    columns: usize,
    tab_interval: usize,
    start_col: usize,
) -> usize {
    measure_output_with_tab_interval(
        output.chars(),
        columns,
        Some(tab_interval.max(1)),
        start_col,
    )
    .last_line_width
}

/// Rows and deferred-wrap flag for a char stream (e.g. chained frame parts)
/// starting at `start_col`, without concatenating the parts.
pub(crate) fn measured_rows_for_output_chars_with_tab_interval_from(
    chars: impl Iterator<Item = char>,
    columns: usize,
    tab_interval: usize,
    start_col: usize,
) -> (u16, bool) {
    let metrics =
        measure_output_with_tab_interval(chars, columns, Some(tab_interval.max(1)), start_col);
    (metrics.rows, metrics.pending_wrap)
}

/// Last-line width for a char stream starting at `start_col`.
pub(crate) fn last_line_width_for_output_chars_with_tab_interval_from(
    chars: impl Iterator<Item = char>,
    columns: usize,
    tab_interval: usize,
    start_col: usize,
) -> usize {
    measure_output_with_tab_interval(chars, columns, Some(tab_interval.max(1)), start_col)
        .last_line_width
}

#[derive(Clone, Copy)]
struct OutputMetrics {
    rows: u16,
    pending_wrap: bool,
    last_line_width: usize,
}

fn measure_output_with_tab_interval(
    chars: impl Iterator<Item = char>,
    columns: usize,
    tab_interval: Option<usize>,
    start_col: usize,
) -> OutputMetrics {
    let columns = columns.max(1);
    let mut row = 0usize;
    let mut line_row = 0usize;
    let mut col = start_col.min(columns.saturating_sub(1));
    let mut pending_wrap = false;
    let mut chars = chars.peekable();
    let mut run = String::new();
    let flush = |run: &mut String,
                 row: &mut usize,
                 line_row: &mut usize,
                 col: &mut usize,
                 pending_wrap: &mut bool| {
        for cluster in run.graphemes(true) {
            let width = cluster_width(cluster);
            let (added, next) = advance_cell(*col, width, columns);
            *row += added;
            *line_row += added;
            *col = next;
            if width > 0 {
                *pending_wrap = *col == 0;
            }
        }
        run.clear();
    };
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            flush(
                &mut run,
                &mut row,
                &mut line_row,
                &mut col,
                &mut pending_wrap,
            );
            consume_escape_tail(&mut chars);
            continue;
        }
        if ch == '\t'
            && let Some(interval) = tab_interval
        {
            flush(
                &mut run,
                &mut row,
                &mut line_row,
                &mut col,
                &mut pending_wrap,
            );
            // A host-written HT moves to the next stop without wrapping. If
            // the preceding printable cell left a deferred wrap, restore the
            // physical last column before applying the stop and right-margin
            // clamp.
            if pending_wrap {
                row -= 1;
                line_row -= 1;
                col = columns - 1;
                pending_wrap = false;
            }
            col = ((col / interval) + 1) * interval;
            col = col.min(columns - 1);
            continue;
        }
        if ch == '\r' || ch == '\n' {
            flush(
                &mut run,
                &mut row,
                &mut line_row,
                &mut col,
                &mut pending_wrap,
            );
            // Exact-width output eagerly counts the deferred wrap so callers
            // can size a rendered frame. CR cancels it; LF realizes one row,
            // not both the wrap and the line feed.
            if pending_wrap {
                row -= 1;
                line_row -= 1;
                pending_wrap = false;
            }
            if ch == '\n' {
                row += 1;
                line_row = 0;
            }
            col = 0;
            continue;
        }
        run.push(ch);
    }
    flush(
        &mut run,
        &mut row,
        &mut line_row,
        &mut col,
        &mut pending_wrap,
    );
    OutputMetrics {
        rows: row as u16,
        pending_wrap,
        last_line_width: line_row * columns + col,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        last_line_width_for_output_chars_with_tab_interval_from,
        last_line_width_for_output_with_tab_interval_from, measured_rows_for_output,
        measured_rows_for_output_chars_with_tab_interval_from,
        measured_rows_for_output_with_tab_interval_from, text_width, visible_width,
    };

    #[test]
    fn output_chars_measure_across_part_boundaries() {
        // An escape tail split across parts consumes exactly as in the
        // concatenated stream.
        let split_rows = measured_rows_for_output_chars_with_tab_interval_from(
            "\x1b".chars().chain("[31mX".chars()),
            80,
            8,
            0,
        );
        assert_eq!(
            split_rows,
            measured_rows_for_output_with_tab_interval_from("\x1b[31mX", 80, 8, 0)
        );
        // A grapheme cluster split across parts stays one cluster.
        let split_width = last_line_width_for_output_chars_with_tab_interval_from(
            "e".chars().chain("\u{301}".chars()),
            80,
            8,
            0,
        );
        assert_eq!(
            split_width,
            last_line_width_for_output_with_tab_interval_from("e\u{301}", 80, 8, 0)
        );
        assert_eq!(split_width, 1);
    }

    #[test]
    fn output_metrics_start_at_the_host_observed_column() {
        assert_eq!(
            measured_rows_for_output_with_tab_interval_from("a", 80, 8, 4),
            (0, false)
        );
        assert_eq!(
            last_line_width_for_output_with_tab_interval_from("\t", 80, 8, 4),
            8,
            "a tab advances from the host column to the next stop"
        );
        assert_eq!(
            measured_rows_for_output_with_tab_interval_from("x", 80, 8, 79),
            (1, true),
            "one cell at the margin leaves a deferred wrap"
        );
        assert_eq!(
            last_line_width_for_output_with_tab_interval_from("x", 80, 8, 79),
            80
        );
        assert_eq!(
            last_line_width_for_output_with_tab_interval_from("x\nab", 80, 8, 79),
            2,
            "an explicit newline resets the following row to column zero"
        );
    }

    #[test]
    fn output_metrics_count_grapheme_clusters_once() {
        for (cluster, width) in [
            ("👨‍👩‍👧‍👦", 2),
            ("🇯🇵", 2),
            ("1\u{fe0f}\u{20e3}", 2),
            ("\u{263a}\u{fe0f}", 2),
        ] {
            assert_eq!(visible_width(cluster), width, "{cluster:?}");
            let output = format!("a{cluster}");
            assert_eq!(
                measured_rows_for_output(&output, width + 2),
                (0, false),
                "{cluster:?}"
            );
            assert_eq!(
                measured_rows_for_output(&output, width + 1),
                (1, true),
                "{cluster:?}"
            );
        }
        let voiced_kana = "ｶﾞ";
        assert_eq!(
            text_width(voiced_kana),
            voiced_kana.chars().map(super::char_width).sum::<usize>(),
            "the existing halfwidth voicing-mark override remains in force"
        );
    }
}
