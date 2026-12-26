use super::EditorState;

/// Character-unit operations shared by the editing commands.
///
/// Callers select `bytewise` once and every step, delete, replacement and
/// end-of-line backoff then uses the same raw-byte or grapheme boundary.
impl EditorState {
    pub(crate) fn move_forward_unit(&mut self, bytewise: bool) -> bool {
        if bytewise {
            self.buffer.move_forward_byte()
        } else {
            self.buffer.move_forward()
        }
    }

    pub(crate) fn move_backward_unit(&mut self, bytewise: bool) -> bool {
        if bytewise {
            self.buffer.move_backward_byte()
        } else {
            self.buffer.move_backward()
        }
    }

    /// Delete a counted span and report whether the whole count was met.
    /// Vi commands use the latter to distinguish partial kills for the bell.
    pub(crate) fn delete_units(
        &mut self,
        count: u32,
        forward: bool,
        bytewise: bool,
    ) -> (Vec<u8>, bool) {
        if bytewise {
            let point = self.buffer.point();
            let count = count as usize;
            let deleted = if forward {
                self.buffer
                    .delete_range_bytes(point, point.saturating_add(count))
            } else {
                self.buffer
                    .delete_range_bytes(point.saturating_sub(count), point)
            };
            let complete = deleted.len() == count;
            return (deleted, complete);
        }
        let mut complete = true;
        let deleted = self.buffer.delete_by_motion(count, |line| {
            complete = if forward {
                line.move_forward()
            } else {
                line.move_backward()
            };
            complete
        });
        (deleted, complete)
    }

    /// Standalone deletions record the span before any vi cursor backoff.
    /// Compound changes such as vi substitute use delete_units directly.
    pub(crate) fn delete_unit(&mut self, forward: bool, bytewise: bool) -> bool {
        self.commit_pending_undo();
        let (deleted, complete) = self.delete_units(1, forward, bytewise);
        self.record_deletion(deleted);
        complete
    }

    pub(crate) fn kill_units(
        &mut self,
        count: u32,
        forward: bool,
        bytewise: bool,
    ) -> (Vec<u8>, bool) {
        self.commit_pending_undo();
        let (deleted, complete) = self.delete_units(count, forward, bytewise);
        self.record_deletion(deleted.clone());
        (deleted, complete)
    }

    /// Vi `r` edits one span. Undo lands after its first original unit,
    /// but the register keeps only the last displaced unit.
    pub(crate) fn vi_replace_units(
        &mut self,
        count: u32,
        replacement: &[u8],
        bytewise: bool,
    ) -> bool {
        let start = self.buffer.point();
        let mut last = start;
        let mut undo_point = None;
        let mut units = 0;
        while units < count {
            let previous = self.buffer.point();
            if !self.move_forward_unit(bytewise) {
                break;
            }
            last = previous;
            undo_point.get_or_insert(self.buffer.point());
            units += 1;
        }
        let end = self.buffer.point();
        self.buffer.set_point(start);
        if units == 0 {
            self.record_noop_undo();
            return false;
        }
        let displaced = self.buffer.range_bytes(last, end);
        self.replace_span_at(start..end, replacement.repeat(units as usize), undo_point);
        self.buffer
            .set_point(self.buffer.point() - replacement.len());
        self.push_kill(displaced, super::KillDirection::Forward, false);
        true
    }

    /// Interior overwrite Backspace leaves blanks. An explicit count also
    /// kills the original text. Only blank units that actually exist.
    pub(crate) fn blank_previous_units(
        &mut self,
        argument: Option<u32>,
        bytewise: bool,
        append: bool,
    ) -> bool {
        let end = self.buffer.point();
        let count = argument.unwrap_or(1);
        let mut units = 0;
        while units < count && self.move_backward_unit(bytewise) {
            units += 1;
        }
        let start = self.buffer.point();
        if argument.is_some() {
            self.push_kill(
                self.buffer.range_bytes(start, end),
                super::KillDirection::Backward,
                append,
            );
        }
        self.replace_span(start..end, vec![b' '; units as usize]);
        self.buffer.set_point(start);
        units == count
    }

    /// Move point back one unit when text ends at point, as vi command mode
    /// requires after deleting or undoing to the end of the line.
    pub(crate) fn back_off_final_unit(&mut self, bytewise: bool) -> bool {
        if self.buffer.is_empty() || self.buffer.point() != self.buffer.len_bytes() {
            return false;
        }
        self.move_backward_unit(bytewise)
    }
}
