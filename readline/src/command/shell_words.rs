use crate::buffer::LineBuffer;
use crate::hooks::{HookEditor, Hooks, validate_token_spans};

pub(super) fn hook_token_spans(
    hooks: &mut impl Hooks,
    editor: &mut HookEditor<'_>,
) -> Option<Vec<(usize, usize)>> {
    let line = editor.state.buffer.as_bytes();
    let spans = hooks.shell_word_spans(line, editor)?;
    validate_token_spans(line, &spans).then_some(spans)
}

pub(super) fn move_shell_word(
    buffer: &mut LineBuffer,
    spans: Option<&[(usize, usize)]>,
    forward: bool,
) -> bool {
    let Some(spans) = spans else {
        return if forward {
            buffer.forward_command_word()
        } else {
            buffer.backward_command_word()
        };
    };
    let mut point = buffer.point();
    move_word_spans_by_count(&mut point, spans, 1, forward);
    let moved = point != buffer.point();
    buffer.set_point(point);
    moved
}

pub(super) fn transpose_shell_words_by_count(
    buffer: &mut LineBuffer,
    spans: Option<Vec<(usize, usize)>>,
    count: i32,
) -> bool {
    if count != 1 {
        let spans = spans.unwrap_or_else(|| buffer.command_word_spans());
        return transpose_word_spans_by_count(buffer, &spans, count);
    }
    let Some(spans) = spans else {
        return buffer.transpose_command_words();
    };
    // Swap the word before point with its successor, or the last two
    // when point is in or beyond the final word.
    let before = spans.partition_point(|&(start, _)| start < buffer.point());
    let right = before.min(spans.len().saturating_sub(1));
    if right == 0 {
        return false;
    }
    let (left_start, left_end) = spans[right - 1];
    let (right_start, right_end) = spans[right];
    buffer.transpose_word_ranges(left_start, left_end, right_start, right_end)
}

fn transpose_word_spans_by_count(
    buffer: &mut LineBuffer,
    spans: &[(usize, usize)],
    count: i32,
) -> bool {
    let mut point = buffer.point();
    move_word_spans_by_count(&mut point, spans, count, true);
    let right_end = point;
    move_word_spans_by_count(&mut point, spans, 1, false);
    let right_start = point;
    move_word_spans_by_count(&mut point, spans, count, false);
    let left_start = point;
    move_word_spans_by_count(&mut point, spans, 1, true);
    let left_end = point;

    if left_start == right_start || right_start < left_end {
        return false;
    }
    buffer.transpose_word_ranges(left_start, left_end, right_start, right_end)
}

fn move_word_spans_by_count(
    point: &mut usize,
    spans: &[(usize, usize)],
    count: i32,
    forward: bool,
) {
    let steps = count.unsigned_abs() as usize;
    if steps == 0 {
        return;
    }
    if forward != count.is_negative() {
        let first = spans.partition_point(|&(_, end)| end <= *point);
        let remaining = &spans[first..];
        if let Some(&(_, end)) = remaining[..steps.min(remaining.len())].last() {
            *point = end;
        }
    } else {
        let before = spans.partition_point(|&(start, _)| start < *point);
        if let Some(&(start, _)) = spans[before.saturating_sub(steps)..before].first() {
            *point = start;
        }
    }
}
