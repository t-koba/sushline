//! History storage, navigation, persistence, and expansion.
#![warn(missing_docs)]

mod backend;
/// Expansion.
pub mod expansion;
mod file;

pub use backend::HistoryBackend;

use std::borrow::Cow;
use std::collections::VecDeque;
use std::num::NonZeroUsize;

/// Default marker for history timestamp records.
const DEFAULT_TIMESTAMP_MARKER: u8 = b'#';

/// Current Unix seconds, saturating to zero when the clock is unavailable.
pub(crate) fn current_unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Untouched history-file version default reported by [`History::file_version`].
///
/// GNU 8.3 `history.h` marks `history_file_version` reserved for future use.
/// The pinned probe (see
/// `.github/scripts/readline-history-file-version.py`) leaves it untouched and
/// observes this value before any read and after plain, timestamped, and range
/// reads, timestamped writes, and clears; no observed operation derives another
/// value from file contents. Applications may assign the GNU global (an ad-hoc
/// check assigning 7 keeps 7 through reads, writes, and clears with normal
/// stamped output); it neither detects the on-disk format nor governs the
/// tested read/write I/O. Sushline reports the untouched default and provides
/// no mutable reserved global and no setter.
const HISTORY_FILE_VERSION_CURRENT: i32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
/// HistoryEntry.
pub struct HistoryEntry {
    /// Line bytes.
    pub line_bytes: Vec<u8>,
    /// Retained raw timestamp record bytes. File input preserves the exact
    /// record bytes, including invalid UTF-8 and NUL suffixes, unless
    /// explicitly truncated by [`HistoryNulPolicy::TruncateAtNul`].
    pub timestamp: Option<Vec<u8>>,
    /// Modified.
    pub modified: bool,
    /// Undo list.
    pub undo_list: Vec<HistoryUndoEntry>,
}

impl HistoryEntry {
    /// Return a lossy UTF-8 view of the history line.
    ///
    /// Invalid UTF-8 sequences are replaced with U+FFFD. Use
    /// [`Self::line_bytes`] to preserve the original bytes.
    pub fn line(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.line_bytes)
    }

    /// The exact stored timestamp record bytes before the first NUL, or
    /// `None` if the entry has no timestamp. This preserves invalid UTF-8
    /// exactly; use [`Self::gnu_timestamp_text`] for a lossy text view. This
    /// does not control writes and is not a general GNU compatibility
    /// guarantee; paired observations are in `history/tests/history.rs`.
    pub fn gnu_timestamp_bytes(&self) -> Option<&[u8]> {
        self.timestamp.as_deref().map(|bytes| {
            let end = bytes
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(bytes.len());
            &bytes[..end]
        })
    }

    /// A GNU-style lossy text view of the stored timestamp bytes before the
    /// first NUL, or `None` if the entry has no timestamp. Invalid UTF-8 is
    /// replaced with U+FFFD. Use [`Self::gnu_timestamp_bytes`] to preserve
    /// the original bytes. This does not control writes and is not a general
    /// GNU compatibility guarantee; paired observations are in
    /// `history/tests/history.rs`.
    pub fn gnu_timestamp_text(&self) -> Option<Cow<'_, str>> {
        self.gnu_timestamp_bytes()
            .map(|bytes| String::from_utf8_lossy(bytes))
    }

    /// The seconds the entry's timestamp record carries when it uses the
    /// default `#` marker.
    ///
    /// The record's bytes are the default `#`-plus-digits form the reader
    /// recognizes, and the seconds are the number that follows the marker, parsed
    /// with the C library's number conversion: the whitespace that
    /// conversion skips, an optional sign, then a decimal prefix. Missing
    /// digits or a value outside `i64` yields `None`. Parsing operates over
    /// the raw ASCII bytes before the first NUL with the existing
    /// C `strtol`-prefix rules, so invalid UTF-8 after the digit prefix does
    /// not change the value. For entries read with a non-default marker, use
    /// [`Self::gnu_timestamp_seconds`] with that marker.
    ///
    /// GNU's function reports the absence of a time as zero, so there a
    /// record whose time is the epoch cannot be told from a record without
    /// one; this reports the absence instead, so the two are told apart.
    /// Unlike this accessor, GNU's `history_get_time` uses the mutable
    /// `history_comment_char` and returns zero when the marker does not match
    /// or conversion fails. On the installed GNU History 8.2 library, that
    /// character was zero by default, so a `#` record returned zero until the
    /// caller set it to `#`. Readline 8.3 source likewise checks the current
    /// comment character before calling `strtol`.
    pub fn timestamp_seconds(&self) -> Option<i64> {
        let bytes = self.gnu_timestamp_bytes()?;
        let digits = bytes.strip_prefix(&[DEFAULT_TIMESTAMP_MARKER])?;
        parse_seconds(digits)
    }

    /// A GNU `history_get_time`-style view using an explicit comment marker.
    ///
    /// Returns the parsed seconds only when the first byte of the GNU
    /// timestamp-bytes view matches `comment_char`; otherwise it returns zero.
    /// The decimal-prefix conversion uses the same rules as
    /// [`timestamp_seconds`](Self::timestamp_seconds). Like GNU, a missing
    /// timestamp or failed conversion returns zero. This is a read-only view
    /// and does not change the stored timestamp or process-global state.
    pub fn gnu_timestamp_seconds(&self, comment_char: u8) -> i64 {
        let Some(bytes) = self.gnu_timestamp_bytes() else {
            return 0;
        };
        if bytes.first().copied() != Some(comment_char) {
            return 0;
        }
        bytes.get(1..).and_then(parse_seconds).unwrap_or(0)
    }
}

/// Read the base-10 integer prefix after a timestamp record's marker.
/// The whitespace the C library's number conversion skips and a sign are
/// accepted; no digits or a value outside `i64` has no value.
fn parse_seconds(bytes: &[u8]) -> Option<i64> {
    let mut index = 0;
    while index < bytes.len() && is_c_whitespace(bytes[index]) {
        index += 1;
    }
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    let first_digit = index;
    let mut magnitude: u64 = 0;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        magnitude = magnitude
            .checked_mul(10)?
            .checked_add(u64::from(bytes[index] - b'0'))?;
        index += 1;
    }
    if index == first_digit {
        return None;
    }
    if negative {
        if magnitude > (1u64 << 63) {
            return None;
        }
        Some(-(magnitude as i128) as i64)
    } else {
        if magnitude > i64::MAX as u64 {
            return None;
        }
        Some(magnitude as i64)
    }
}

/// The whitespace the C library's number conversion skips.
///
/// It is the ASCII whitespace set plus the vertical tab, which the C
/// library counts and Rust's ASCII whitespace set leaves out.
fn is_c_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | b'\x0c' | b'\r')
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// HistoryUndoEntry.
pub struct HistoryUndoEntry {
    /// Start.
    pub start: usize,
    /// Deleted.
    pub deleted: Vec<u8>,
    /// Inserted.
    pub inserted: Vec<u8>,
    /// Optional editor point to restore after applying the entry.
    pub undo_point: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// HistoryDirection.
pub enum HistoryDirection {
    /// Previous.
    Previous,
    /// Next.
    Next,
}

/// How a history file's physical lines are grouped into entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryMultiline {
    /// Each physical line is an entry of its own. This is the initial
    /// grouping when [`History::multiline_entries`] is zero. With the
    /// implicit `#` marker (`None`/`Some(0)`), a leading
    /// marker-plus-digits line selects timestamped-file format; later `#`
    /// lines delimit entries only in that format. An explicitly selected
    /// marker (`Some(b'#')` or another nonzero marker) is recognized
    /// throughout the file, including after an initial command, matching the
    /// guarded GNU 8.3-p6 `!` and explicit-`#` fixtures for
    /// `plain-first\n<marker>1700000000\n<later>\n`. Entries without an
    /// explicit record then carry a generated `<marker><current Unix seconds>`
    /// timestamp. The selected marker comes from
    /// [`HistoryReadOptions::timestamp_marker`].
    #[default]
    PerLine,
    /// The physical lines that follow a timestamp record make one entry,
    /// dropping leading blanks and retaining interior blanks. Installed GNU 8.2
    /// dropped an interior blank in a full-file comparison; pinned GNU 8.3
    /// retained one in a range fixture. For a plain file,
    /// selected physical lines form one entry, including blank lines. Pinned
    /// GNU History 8.3 range and full-file plain fixtures show the same joined
    /// bytes; the paired cases are in `history/tests/history.rs`.
    Joined,
}

/// How completed physical history-file lines handle embedded NUL bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryNulPolicy {
    /// Retain command bytes and raw timestamp record bytes (the default).
    #[default]
    Preserve,
    /// Discard the first NUL and everything after it on each completed line,
    /// before timestamp recognition and UTF-8 decoding. A leading NUL becomes
    /// a blank command line; grouping and physical range counting are unchanged.
    /// This reproduces command truncation, leading-NUL handling, and
    /// timestamp-prefix parsing in the pinned GNU History 8.3 fixtures; it is
    /// not a general GNU compatibility guarantee.
    TruncateAtNul,
}

/// Selection policy for history-file range reads and loads only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryRangePolicy {
    /// Equal bounds select one physical command position; reversed bounds
    /// select through EOF. This is Sushline's previous default; select it
    /// explicitly to keep that behavior.
    Sushline,
    /// Match the pinned GNU Readline 8.3 patch-level-6 range-edge fixtures:
    /// equal/reversed bounds select at most one command position, stopping at
    /// a timestamp boundary at FROM. Forward ranges and explicit suffixes
    /// (`None`) are unchanged. This is the default. This is not a general GNU
    /// compatibility guarantee; the timestamped, plain-file, and blank-line
    /// matrix is in `history/tests/history.rs`.
    #[default]
    GnuReadline83,
}

/// Read-side history-file policies. Defaults preserve NUL bytes, use the
/// `#` timestamp marker, group one entry per physical line, use the GNU
/// Readline 8.3 patch-level-6 range selection, and never trigger the
/// multiline flip. These options do not affect file writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HistoryReadOptions {
    /// How physical command lines are grouped into entries.
    pub multiline: HistoryMultiline,
    /// How embedded NUL bytes are handled before interpreting each line.
    pub nul_policy: HistoryNulPolicy,
    /// Whether this read may trigger the multiline flip.
    ///
    /// This is the read-side `history_write_timestamps` knob for
    /// explicit-options reads: when `true` and the first physical line of
    /// the file is a marker-plus-digits record for
    /// [`Self::timestamp_marker`](Self::timestamp_marker), the read
    /// increments [`History::multiline_entries`] by one before grouping.
    /// The grouping itself still follows [`Self::multiline`](Self::multiline)
    /// unchanged, so an explicit [`HistoryMultiline::PerLine`] read with
    /// `write_timestamps` set flips the counter yet keeps one entry per
    /// physical line. Defaults to `false`, which never flips.
    pub write_timestamps: bool,
    /// Marker used to recognize timestamp records. `None` and `Some(0)` use
    /// the implicit default `#`, whose timestamped-file format is selected by
    /// the first physical line. An explicitly selected marker (`Some(b'#')`
    /// or another nonzero marker) is recognized throughout the file, including
    /// after an initial command line. When such a marker is explicitly
    /// selected, the options-based file readers assign a generated
    /// `<marker><current Unix seconds>` byte timestamp to command entries with
    /// no explicit record, matching the guarded GNU 8.3-p6 `!` fixture for a
    /// plain-only file and `plain-first\n!1700000000\nbang-later\n`, and the
    /// guarded GNU 8.3-p6 explicit-`#` fixture for
    /// `plain-first\n#1700000000\nhash-later\n` (implicit `None`/`Some(0)`
    /// keeps three untimestamped commands there). Explicit records are
    /// preserved.
    pub timestamp_marker: Option<u8>,
    /// How equal/reversed range bounds select lines. Ignored by full-file APIs.
    pub range_policy: HistoryRangePolicy,
    /// Policy for default-file reads and loads when no home-directory
    /// environment value is available. Ignored by explicit-path operations.
    /// Defaults to [`HistoryHomeUnsetPolicy::CurrentDirectory`].
    pub home_unset_policy: HistoryHomeUnsetPolicy,
}

/// Policy for default history reads when no home-directory environment value
/// is available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryHomeUnsetPolicy {
    /// Read `./.history`. This preserves Sushline's existing default behavior.
    #[default]
    CurrentDirectory,
    /// Return an empty history or leave a loaded history unchanged without
    /// opening a file. On Unix, this matches only the pinned GNU Readline
    /// 8.3-p6 `read_history(NULL)` fixture; it is not a general GNU guarantee.
    NoFile,
}

/// Timestamp, missing-destination and sync policy for history-file appends.
/// Defaults to following [`History::write_timestamps`], creating missing
/// destinations and not requesting file synchronization. See
/// [`History::append_file_with_options`] for locking and synchronization
/// semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryAppendOptions {
    /// Create a missing destination, even when no entries are selected (default:
    /// `true`). If `false`, opening a missing destination returns
    /// [`std::io::ErrorKind::NotFound`] without creating it. This opt-out matches
    /// only the pinned GNU History 8.3 missing-path count-0 and count-1 fixtures,
    /// not a general GNU compatibility guarantee.
    pub create_missing: bool,
    /// Request [`std::fs::File::sync_data`] after writes and before the history
    /// file lock is released (before close on targets without that lock; default:
    /// `false`). Platform semantics apply: file metadata may remain
    /// unsynchronized, and the parent directory is not synchronized. This does
    /// not make appends crash-atomic or guarantee that a new path survives a
    /// crash.
    pub sync_data: bool,
    /// Whether appends write stored timestamp bytes: `None` (the default)
    /// follows [`History::write_timestamps`], while `Some(true)`/`Some(false)`
    /// override it for this call.
    ///
    /// When enabled, stored timestamp bytes including any NUL suffix are
    /// re-emitted verbatim; unstamped entries stay bare. Stored stamps re-emit
    /// verbatim regardless of [`History::comment_char`]; a resolved `false`
    /// strips all stamps. Entries gain their timestamps at [`History::push`]
    /// creation time, never at write time.
    pub write_timestamps: Option<bool>,
}

impl Default for HistoryAppendOptions {
    fn default() -> Self {
        Self {
            create_missing: true,
            sync_data: false,
            write_timestamps: None,
        }
    }
}

/// Policy for full history-file writes and truncation, not appends.
///
/// Regular files are replaced using an exclusively created temporary file.
/// This provides atomic replacement, not fsync or crash-durability guarantees.
/// Full writes replace the destination from the in-memory history rather than
/// merging it, and do not take the lock used by Sushline append and truncation
/// calls. Concurrent full writes or external writers can replace another
/// session's changes. On Unix and Windows, append/truncate locking coordinates
/// only those Sushline operations; use [`History::append_file_with_options`]
/// for incremental multi-session saves only when every writer uses the
/// cooperating Sushline append/truncate APIs.
///
/// This struct is non-exhaustive: start from [`Default::default`] and assign
/// the fields your host needs instead of using a struct literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct HistoryWriteOptions {
    /// Maximum temporary-name creation attempts, including the first attempt.
    /// Defaults to 100. Only name collisions are retried; other errors return
    /// immediately. Exhaustion returns [`std::io::ErrorKind::AlreadyExists`]
    /// without changing the destination or existing colliding files.
    ///
    /// This budget is unused when no replacement is needed during truncation,
    /// or when a full write targets a non-regular file (written in place).
    pub temporary_file_attempts: NonZeroUsize,
    /// Maximum symbolic links followed while resolving full-write and
    /// truncation targets. Defaults to 40. Exceeding the bound returns
    /// `InvalidInput` before replacing the target; direct paths use no hops.
    /// This safety budget can be raised or lowered to match the host's path
    /// behavior. It does not affect append operations.
    pub maximum_symlink_hops: NonZeroUsize,
    /// On Unix, preserve the existing regular target's permission mode when
    /// rewriting through a symlink (default: `false`). Direct paths and missing
    /// targets still use mode `0o600`, as do all rewrites with this option off.
    /// Temporary files remain owner-only until writing and closing succeed;
    /// target metadata and permission-setting errors propagate.
    ///
    /// This opt-in matches only the pinned GNU Readline 8.3 `write_history`
    /// symlink fixture, not a general GNU compatibility guarantee. It has no
    /// effect on non-Unix platforms, non-regular files, or no-op truncation.
    pub preserve_symlink_target_mode: bool,
    /// Whether full writes emit stored timestamp bytes: `None` (the default)
    /// follows [`History::write_timestamps`], while `Some(true)`/`Some(false)`
    /// override it for this call.
    ///
    /// When enabled, stored timestamp bytes including any NUL suffix are
    /// re-emitted verbatim; unstamped entries stay bare. Stored stamps re-emit
    /// verbatim regardless of [`History::comment_char`]; `false` strips all
    /// stamps. Entries gain their timestamps at [`History::push`] creation
    /// time, never at write time. Truncation does not write entries and ignores
    /// this field.
    pub write_timestamps: Option<bool>,
}

impl Default for HistoryWriteOptions {
    fn default() -> Self {
        Self {
            temporary_file_attempts: NonZeroUsize::new(100).unwrap(),
            maximum_symlink_hops: NonZeroUsize::new(40).unwrap(),
            preserve_symlink_target_mode: false,
            write_timestamps: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// HistoryState.
pub struct HistoryState {
    /// Offset.
    pub offset: usize,
    /// Length.
    pub length: usize,
    /// Allocated entry slots (`entries.capacity()`), not the content-byte count from
    /// [`History::total_bytes`].
    pub size: usize,
    /// Stifled.
    pub stifled: bool,
    /// Max entries.
    pub max_entries: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// A history cursor and its saved edit, for restoring navigation around nested
/// work. Backends construct this snapshot; the editor passes it back unchanged.
pub struct HistoryCursorState {
    /// Numeric history position when saved.
    pub position: usize,
    /// Resident length when saved, to distinguish the unsaved line from an entry.
    pub length: usize,
    /// Cumulative front removals used to translate indexes after a trim.
    pub front_trims: usize,
    /// Generation changed by clearing history, so old indexes are not reused.
    pub clear_generation: usize,
    /// Original draft bytes saved on entering history.
    pub current_edit: Vec<u8>,
    /// Whether a trim left a draft pending restoration at the unsaved line.
    pub pending_edit_restore: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// HistorySearchMatch.
pub struct HistorySearchMatch {
    /// Entry index.
    pub entry_index: usize,
    /// Byte offset.
    pub byte_offset: usize,
    /// Line bytes.
    pub line_bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
/// History.
///
/// Stifling, removal and state restoration can retain an offset beyond the list. In
/// that state cursor-relative navigation and searches return `None` without
/// moving it. Use `set_pos`, `reset_cursor`, `beginning_bytes`, or `end_bytes`
/// to recover a valid position.
pub struct History {
    entries: VecDeque<HistoryEntry>,
    search_masks: VecDeque<u64>,
    cursor: Option<usize>,
    current_edit: Vec<u8>,
    // Offset for GNU-style event numbers. Capped appends advance it for each
    // eviction; stifling resets the base to the number removed by that call.
    event_base_offset: usize,
    max_entries: Option<usize>,
    file_loaded_len: usize,
    // A cap reduction during active navigation leaves the position unset but
    // keeps the saved edit for the first later forward move back to it, even
    // across intervening backward moves.
    pending_edit_restore: bool,
    front_trims: usize,
    clear_generation: usize,
    multiline_entries: i64,
    comment_char: u8,
    write_timestamps: bool,
}

impl Default for History {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            search_masks: VecDeque::new(),
            cursor: None,
            current_edit: Vec::new(),
            event_base_offset: 0,
            max_entries: None,
            file_loaded_len: 0,
            pending_edit_restore: false,
            front_trims: 0,
            clear_generation: 0,
            multiline_entries: 0,
            comment_char: DEFAULT_TIMESTAMP_MARKER,
            write_timestamps: false,
        }
    }
}

impl History {
    /// New.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a history entry, including an empty line.
    ///
    /// Preserve the numeric position; an unpositioned end becomes the newly
    /// appended entry if there is room. This matches the measured GNU 8.3
    /// unstifled and stifled append fixtures.
    ///
    /// Like GNU `add_history`, the new entry is stamped at creation: when
    /// [`Self::comment_char`] is nonzero the entry carries
    /// `<comment_char><current Unix seconds>`, independent of
    /// [`Self::write_timestamps`]. A zero comment character leaves the entry
    /// unstamped. Timestamped writes later emit that stored record verbatim;
    /// they never generate a record for unstamped entries.
    pub fn push(&mut self, line: impl Into<String>) {
        self.push_bytes(line.into().into_bytes());
    }

    /// Add a byte-oriented history entry, including an empty line.
    ///
    /// Preserve the numeric position as in [`Self::push`]. The new entry is
    /// stamped at creation exactly like [`Self::push`]: a nonzero
    /// [`Self::comment_char`] stores `<comment_char><current Unix seconds>`,
    /// `0` stores no timestamp.
    pub fn push_bytes(&mut self, line: Vec<u8>) {
        let position = self.where_history();
        let timestamp = self.new_entry_timestamp();
        self.push_entry(line, timestamp, false);
        self.restore_offset(position);
    }

    /// Enforce max len.
    ///
    /// This resets the cursor and discards the current edit. Inputrc cap
    /// changes use [`Self::enforce_max_len_preserving_position`], which leaves
    /// an untrimmed position and edit in place.
    pub fn enforce_max_len(&mut self, max_len: Option<usize>) {
        let Some(max_len) = max_len else {
            return;
        };
        self.remove_oldest_above(max_len);
        self.reset_cursor();
    }

    /// Enforce a maximum length, preserving an active position and edit when
    /// no entries are removed.
    ///
    /// Like [`Self::enforce_max_len`], this drops only the oldest entries
    /// when the list exceeds `max_len`; a `None` limit is a no-op. A reload
    /// that trims nothing leaves the cursor and stashed edit untouched. When
    /// trimming happens during navigation, the position is unset: the next
    /// backward move starts from the newest survivor without touching the
    /// saved edit, and the first later forward move that reaches the end
    /// restores the edit saved when navigation began. This is the cap path
    /// for reloads and other mid-navigation changes.
    pub fn enforce_max_len_preserving_position(&mut self, max_len: Option<usize>) {
        let Some(max_len) = max_len else {
            return;
        };
        let positioned = self.cursor.is_some();
        let position = self.where_history();
        let removed = self.remove_oldest_above(max_len);
        if removed == 0 {
            return;
        }
        if positioned {
            self.cursor = None;
            self.pending_edit_restore = true;
        } else {
            self.restore_offset(position.saturating_sub(removed));
        }
    }

    fn remove_oldest_above(&mut self, max_len: usize) -> usize {
        let remove = self.entries.len().saturating_sub(max_len);
        if remove > 0 {
            self.front_trims = self.front_trims.saturating_add(remove);
            for _ in 0..remove {
                self.entries
                    .pop_front()
                    .expect("entry count was checked before front trim");
                self.search_masks
                    .pop_front()
                    .expect("search masks stay aligned with history entries");
            }
            self.file_loaded_len = self.file_loaded_len.saturating_sub(remove);
        }
        remove
    }

    /// Stifle.
    ///
    /// When entries are removed, the GNU-style event base becomes the number
    /// removed by this call. A zero cap discards later pushes without
    /// advancing the base.
    pub fn stifle(&mut self, max_entries: usize) {
        let position = self.where_history();
        let removed = self.entries.len().saturating_sub(max_entries);
        self.max_entries = Some(max_entries);
        self.enforce_max_len(Some(max_entries));
        if removed > 0 {
            self.event_base_offset = removed.saturating_sub(1);
        }
        self.restore_offset(position);
    }

    /// Unstifle.
    pub fn unstifle(&mut self) -> Option<usize> {
        self.max_entries.take()
    }

    /// Is stifled.
    pub fn is_stifled(&self) -> bool {
        self.max_entries.is_some()
    }

    /// Max entries.
    pub fn max_entries(&self) -> Option<usize> {
        self.max_entries
    }

    /// Len.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Clear.
    pub fn clear(&mut self) {
        self.front_trims = self.front_trims.saturating_add(self.entries.len());
        self.clear_generation = self.clear_generation.saturating_add(1);
        self.entries.clear();
        self.search_masks.clear();
        self.file_loaded_len = 0;
        self.event_base_offset = 0;
        self.reset_cursor();
    }

    /// Save the current navigation position and its editable draft.
    ///
    /// Restore the returned state after nested reads that share this history;
    /// entries remain shared, while front trims are accounted for and a clear
    /// leaves the cursor at the new end rather than pointing into new entries.
    pub fn cursor_state(&self) -> HistoryCursorState {
        HistoryCursorState {
            position: self.where_history(),
            length: self.entries.len(),
            front_trims: self.front_trims,
            clear_generation: self.clear_generation,
            current_edit: self.current_edit.clone(),
            pending_edit_restore: self.pending_edit_restore,
        }
    }

    /// Restore a saved cursor and draft without reverting history entries.
    /// Returns the number of front entries removed since the snapshot so an
    /// editor can translate its own entry indexes.
    pub fn restore_cursor_state(&mut self, state: HistoryCursorState) -> usize {
        let removed = self.front_trims.saturating_sub(state.front_trims);
        let reset = self.clear_generation != state.clear_generation;
        let position = if reset || state.position == state.length || removed > state.position {
            self.entries.len()
        } else {
            state.position - removed
        };
        self.cursor = (position != self.entries.len()).then_some(position);
        self.current_edit = state.current_edit;
        self.pending_edit_restore =
            state.pending_edit_restore || (reset || removed > state.position);
        removed
    }

    /// State.
    pub fn state(&self) -> HistoryState {
        HistoryState {
            offset: self.where_history(),
            length: self.entries.len(),
            size: self.entries.capacity(),
            stifled: self.is_stifled(),
            max_entries: self.max_entries,
        }
    }

    /// Restore the cursor offset and stifling cap from `state`, including an
    /// offset beyond the end produced by stifling.
    ///
    /// The current entries and their allocation are kept; `state.length` and
    /// `state.size` do not replace or resize the list. A cap is restored only
    /// when `state.stifled` is true and `state.max_entries` is `Some`.
    pub fn set_state(&mut self, state: HistoryState) -> bool {
        self.max_entries = state.max_entries.filter(|_| state.stifled);
        self.restore_offset(state.offset);
        true
    }

    /// Remove an entry while preserving the numeric position.
    pub fn remove(&mut self, index: usize) -> Option<HistoryEntry> {
        if index >= self.entries.len() {
            // An invalid removal is a no-op: the positioned cursor is kept.
            return None;
        }
        let position = self.where_history();
        let removed = self.entries.remove(index)?;
        if index == 0 {
            self.front_trims = self.front_trims.saturating_add(1);
        }
        self.search_masks
            .remove(index)
            .expect("search masks stay aligned with history entries");
        if index < self.file_loaded_len {
            self.file_loaded_len = self.file_loaded_len.saturating_sub(1);
        }
        self.reset_cursor();
        self.restore_offset(position);
        Some(removed)
    }

    /// Replace an entry's UTF-8 line, preserving its timestamp and undo list and marking it modified.
    pub fn replace(&mut self, index: usize, line: impl Into<String>) -> Option<HistoryEntry> {
        self.entries.get(index)?;
        self.replace_bytes(index, line.into().into_bytes())
    }

    /// Replace an entry's line with raw bytes, returning its previous value.
    ///
    /// The timestamp, undo list, and positioned cursor are preserved, and the
    /// replacement is marked modified. Use this when a history line is not
    /// valid UTF-8; [`Self::replace`] is the text convenience form.
    pub fn replace_bytes(&mut self, index: usize, line: Vec<u8>) -> Option<HistoryEntry> {
        let entry = self.entries.get_mut(index)?;
        let timestamp = entry.timestamp.clone();
        let undo_list = entry.undo_list.clone();
        let previous = std::mem::replace(
            entry,
            HistoryEntry {
                line_bytes: line,
                timestamp,
                modified: true,
                undo_list,
            },
        );
        self.search_masks[index] = byte_bigram_mask(&entry.line_bytes);
        // Replacing content keeps the positioned cursor (and any stashed
        // current edit), matching the pinned GNU behavior.
        Some(previous)
    }

    /// Add time.
    ///
    /// The value is the timestamp record's bytes. The default reader recognizes
    /// `#`-plus-digits, while [`HistoryReadOptions::timestamp_marker`] selects
    /// another marker for reads. Timestamped writes preserve those bytes. The
    /// implicit `#` marker (`None`/`Some(0)`) requires the first physical line
    /// to select timestamped format; explicitly selected markers
    /// (`Some(b'#')` or another nonzero marker) are recognized throughout
    /// the file.
    pub fn add_time(&mut self, timestamp: impl Into<String>) -> bool {
        self.add_time_bytes(timestamp.into().into_bytes())
    }

    /// Add raw timestamp record bytes to the last entry.
    ///
    /// This preserves the exact record bytes, including invalid UTF-8; see
    /// [`HistoryEntry::gnu_timestamp_bytes`] for the exact view and
    /// [`HistoryEntry::gnu_timestamp_text`] for the lossy text view.
    pub fn add_time_bytes(&mut self, timestamp: Vec<u8>) -> bool {
        let Some(entry) = self.entries.back_mut() else {
            return false;
        };
        entry.timestamp = Some(timestamp);
        true
    }

    /// Get.
    pub fn get(&self, index: usize) -> Option<&HistoryEntry> {
        self.entries.get(index)
    }

    /// Undo list.
    pub fn undo_list(&self, index: usize) -> Option<&[HistoryUndoEntry]> {
        self.entries
            .get(index)
            .map(|entry| entry.undo_list.as_slice())
    }

    /// Update an entry's line bytes, preserving its timestamp and undo list.
    ///
    /// The entry is marked modified only when the bytes actually change, so
    /// traversing history without editing does not dirty entries.
    pub fn set_line_bytes(&mut self, index: usize, line: Vec<u8>) -> bool {
        let Some(entry) = self.entries.get_mut(index) else {
            return false;
        };
        if entry.line_bytes != line {
            self.search_masks[index] = byte_bigram_mask(&line);
            entry.line_bytes = line;
            entry.modified = true;
        }
        true
    }

    /// Restore an entry's line bytes, undo list, and modification flag.
    ///
    /// This undoes an edit already committed to history, reinstating the flag
    /// the entry carried before that edit; unlike [`Self::set_line_bytes`],
    /// it does not mark the entry modified.
    pub fn restore_line_and_undo(
        &mut self,
        index: usize,
        line: Vec<u8>,
        undo_list: Vec<HistoryUndoEntry>,
        modified: bool,
    ) -> bool {
        let Some(entry) = self.entries.get_mut(index) else {
            return false;
        };
        if entry.line_bytes != line {
            self.search_masks[index] = byte_bigram_mask(&line);
            entry.line_bytes = line;
        }
        entry.undo_list = undo_list;
        entry.modified = modified;
        true
    }

    /// Set undo list.
    pub fn set_undo_list(&mut self, index: usize, undo_list: Vec<HistoryUndoEntry>) -> bool {
        let Some(entry) = self.entries.get_mut(index) else {
            return false;
        };
        entry.undo_list = undo_list;
        true
    }

    /// Current index.
    pub fn current_index(&self) -> Option<usize> {
        self.cursor.filter(|&pos| pos < self.entries.len())
    }

    /// Returns borrowed entries in oldest-to-newest order.
    ///
    /// The deque supports indexed access and iteration without copying; unlike
    /// a slice, its elements are not guaranteed to be contiguous.
    pub fn entries(&self) -> &VecDeque<HistoryEntry> {
        &self.entries
    }

    /// Where history.
    pub fn where_history(&self) -> usize {
        self.cursor.unwrap_or(self.entries.len())
    }

    /// Current history.
    pub fn current_history(&self) -> Option<&HistoryEntry> {
        self.cursor.and_then(|idx| self.entries.get(idx))
    }

    /// Set pos.
    pub fn set_pos(&mut self, pos: usize) -> bool {
        if pos > self.entries.len() {
            return false;
        }
        self.restore_offset(pos);
        true
    }

    fn restore_offset(&mut self, pos: usize) {
        self.cursor = (pos != self.entries.len()).then_some(pos);
        self.pending_edit_restore = false;
    }

    fn offset_beyond_end(&self) -> bool {
        self.where_history() > self.entries.len()
    }

    /// Previous history.
    pub fn previous_history(&mut self) -> Option<&HistoryEntry> {
        let pos = self.where_history();
        if pos == 0 || pos > self.entries.len() {
            return None;
        }
        self.cursor = Some(pos - 1);
        self.current_history()
    }

    /// Next history.
    pub fn next_history(&mut self) -> Option<&HistoryEntry> {
        let pos = self.cursor?;
        if pos > self.entries.len() {
            return None;
        }
        let next = pos + 1;
        if next >= self.entries.len() {
            self.cursor = None;
            return None;
        }
        self.cursor = Some(next);
        self.current_history()
    }

    /// Total bytes of resident lines plus resident raw timestamp bytes
    /// (without terminators); this is content accounting, not a
    /// heap-allocation measure.
    pub fn total_bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| {
                entry.line_bytes.len() + entry.timestamp.as_ref().map(|ts| ts.len()).unwrap_or(0)
            })
            .sum()
    }

    fn push_entry(
        &mut self,
        line: Vec<u8>,
        timestamp: Option<Vec<u8>>,
        suppress_adjacent_duplicate: bool,
    ) {
        let added = !suppress_adjacent_duplicate
            || self.entries.back().map(|entry| entry.line_bytes.as_slice())
                != Some(line.as_slice());
        if added {
            self.search_masks.push_back(byte_bigram_mask(&line));
            self.entries.push_back(HistoryEntry {
                line_bytes: line,
                timestamp,
                modified: false,
                undo_list: Vec::new(),
            });
            if let Some(max_entries) = self.max_entries.filter(|&max_entries| max_entries > 0) {
                let evicted = self.entries.len().saturating_sub(max_entries);
                self.event_base_offset = self.event_base_offset.saturating_add(evicted);
            }
        }
        self.enforce_max_len(self.max_entries);
        self.reset_cursor();
    }

    /// Reset cursor.
    pub fn reset_cursor(&mut self) {
        self.cursor = None;
        self.current_edit.clear();
        self.pending_edit_restore = false;
    }

    /// Navigate bytes.
    ///
    /// After a history-size trim during navigation, backward steps from the
    /// unpositioned end select the newest survivor without replacing the
    /// saved edit. The first forward step that reaches the end restores that
    /// edit and clears the pending restore.
    pub fn navigate_bytes(
        &mut self,
        direction: HistoryDirection,
        current: Vec<u8>,
    ) -> Option<Vec<u8>> {
        let restoring_edit = self.pending_edit_restore;
        if self.entries.is_empty() || self.offset_beyond_end() {
            self.pending_edit_restore = false;
            return None;
        }

        match (direction, self.cursor) {
            (HistoryDirection::Previous, None) => {
                if !restoring_edit {
                    self.current_edit = current;
                }
                self.cursor = Some(self.entries.len() - 1);
            }
            (HistoryDirection::Previous, Some(0)) => {}
            (HistoryDirection::Previous, Some(pos)) => self.cursor = Some(pos - 1),
            (HistoryDirection::Next, None) if restoring_edit => {
                self.pending_edit_restore = false;
                return Some(self.current_edit.clone());
            }
            (HistoryDirection::Next, None) => return None,
            (HistoryDirection::Next, Some(pos)) if pos + 1 >= self.entries.len() => {
                self.cursor = None;
                self.pending_edit_restore = false;
                return Some(self.current_edit.clone());
            }
            (HistoryDirection::Next, Some(pos)) => self.cursor = Some(pos + 1),
        }

        self.cursor.map(|pos| self.entries[pos].line_bytes.clone())
    }

    /// Beginning bytes.
    pub fn beginning_bytes(&mut self, current: Vec<u8>) -> Option<Vec<u8>> {
        if self.entries.is_empty() {
            self.cursor = None;
            return None;
        }
        if self.cursor.is_none() {
            self.current_edit = current;
        }
        self.cursor = Some(0);
        Some(self.entries[0].line_bytes.clone())
    }

    /// End bytes.
    pub fn end_bytes(&mut self) -> Option<Vec<u8>> {
        self.cursor?;
        self.cursor = None;
        Some(self.current_edit.clone())
    }

    /// Next after current cursor bytes.
    pub fn next_after_current_cursor_bytes(&self) -> Option<Vec<u8>> {
        let cursor = self.cursor?;
        self.entries
            .get(cursor.checked_add(1)?)
            .map(|entry| entry.line_bytes.clone())
    }

    /// Search prefix backward bytes.
    pub fn search_prefix_backward_bytes(
        &mut self,
        prefix: &[u8],
        current: Vec<u8>,
    ) -> Option<Vec<u8>> {
        self.search_prefix_backward_bytes_with_case(prefix, current, false)
    }

    /// Search prefix backward bytes with optional ASCII-only case-insensitive matching.
    pub fn search_prefix_backward_bytes_with_case(
        &mut self,
        prefix: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        self.search_backward_matching(current, |line| starts_with_bytes(line, prefix, ignore_case))
    }

    /// Search backward from the cursor for an entry matching `matches`.
    ///
    /// The positioned entry is excluded. Starting at the unsaved line saves
    /// `current` as the draft, and the cursor moves only on a match.
    fn search_backward_matching(
        &mut self,
        current: Vec<u8>,
        matches: impl Fn(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        if self.offset_beyond_end() || self.entries.is_empty() {
            return None;
        }
        if self.cursor.is_none() {
            self.current_edit = current;
        }
        let start = self.cursor.unwrap_or(self.entries.len());
        let found = self
            .entries
            .range(..start)
            .rposition(|entry| matches(&entry.line_bytes))?;
        self.cursor = Some(found);
        Some(self.entries[found].line_bytes.clone())
    }

    /// Search prefix forward bytes.
    pub fn search_prefix_forward_bytes(&mut self, prefix: &[u8]) -> Option<Vec<u8>> {
        self.search_prefix_forward_bytes_with_case(prefix, false)
    }

    /// Search prefix forward bytes with optional ASCII-only case-insensitive matching.
    pub fn search_prefix_forward_bytes_with_case(
        &mut self,
        prefix: &[u8],
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        if self.offset_beyond_end() {
            return None;
        }
        let cursor = self.cursor?;

        if let Some(offset) = self
            .entries
            .range(cursor + 1..)
            .position(|entry| starts_with_bytes(&entry.line_bytes, prefix, ignore_case))
        {
            let found = cursor + 1 + offset;
            self.cursor = Some(found);
            return Some(self.entries[found].line_bytes.clone());
        }

        // A failed forward search from the newest entry returns to the saved
        // current edit (Bash 5.3 PTY: `alp` backward to `alpha two`, forward
        // past the newest match restores `alp`); from an older entry it
        // preserves the current line (cross-case fixtures stay at the typed
        // prefix instead of reverting to a stale saved edit).
        if cursor + 1 >= self.entries.len() {
            self.cursor = None;
            return Some(self.current_edit.clone());
        }
        None
    }

    /// Search containing backward index bytes.
    pub fn search_containing_backward_index_bytes(
        &self,
        needle: &[u8],
        before: Option<usize>,
    ) -> Option<(usize, Vec<u8>)> {
        if needle.is_empty() {
            return None;
        }
        let end = before.unwrap_or(self.entries.len()).min(self.entries.len());
        self.entries
            .range(..end)
            .enumerate()
            .rev()
            .find(|(_, entry)| find_bytes(&entry.line_bytes, needle).is_some())
            .map(|(idx, entry)| (idx, entry.line_bytes.clone()))
    }

    /// Search forward for a containing byte substring, exclusive of `after`.
    /// `None` starts at index zero; indexes at or beyond the last entry yield
    /// no match.
    pub fn search_containing_forward_index_bytes(
        &self,
        needle: &[u8],
        after: Option<usize>,
    ) -> Option<(usize, Vec<u8>)> {
        if needle.is_empty() {
            return None;
        }
        let start = after
            .map(|idx| idx.saturating_add(1))
            .unwrap_or(0)
            .min(self.entries.len());
        self.entries
            .range(start..)
            .enumerate()
            .find(|(_, entry)| find_bytes(&entry.line_bytes, needle).is_some())
            .map(|(offset, entry)| (start + offset, entry.line_bytes.clone()))
    }

    /// Search history using the complete byte-slice needle.
    ///
    /// Embedded NUL bytes are ordinary needle bytes, not string terminators.
    /// For the pinned GNU History 8.3 `alpha\0suffix` fixture, GNU searches
    /// the prefix `alpha`. Callers needing that observed C-string behavior can
    /// pass `needle.split(|byte| *byte == 0).next().unwrap_or(needle)` as the
    /// query. This is fixture-scoped; the Rust API remains byte-slice based.
    pub fn history_search_bytes(
        &mut self,
        needle: &[u8],
        direction: HistoryDirection,
    ) -> Option<HistorySearchMatch> {
        self.history_search_bytes_with_case(needle, direction, false)
    }

    /// Search history using the complete byte-slice needle, optionally matching
    /// ASCII case-insensitively. Embedded NUL bytes are ordinary needle bytes,
    /// not string terminators. See [`Self::history_search_bytes`] for the
    /// pinned GNU C-string query fixture and its caller-side prefix workaround.
    ///
    /// Like GNU `history_search`, the positioned entry is included in both
    /// directions; repeat commands express their step-past policy at their
    /// own call sites instead.
    pub fn history_search_bytes_with_case(
        &mut self,
        needle: &[u8],
        direction: HistoryDirection,
        ignore_case: bool,
    ) -> Option<HistorySearchMatch> {
        if self.offset_beyond_end() {
            return None;
        }
        let start = self.where_history();
        let found =
            self.search_from_pos_bytes_with_case(needle, direction, start, false, ignore_case)?;
        self.cursor = Some(found.entry_index);
        Some(found)
    }

    /// History search prefix.
    pub fn history_search_prefix(
        &mut self,
        prefix: &str,
        direction: HistoryDirection,
    ) -> Option<HistorySearchMatch> {
        self.history_search_prefix_bytes(prefix.as_bytes(), direction)
    }

    /// Search history by a byte prefix.
    ///
    /// This is the byte-oriented form of [`Self::history_search_prefix`]; the
    /// prefix may contain invalid UTF-8. Matching and cursor behavior are
    /// otherwise identical.
    pub fn history_search_prefix_bytes(
        &mut self,
        prefix: &[u8],
        direction: HistoryDirection,
    ) -> Option<HistorySearchMatch> {
        if self.offset_beyond_end() {
            return None;
        }
        let start = self.where_history();
        let found = self.search_from_pos_bytes(prefix, direction, start, true)?;
        self.cursor = Some(found.entry_index);
        Some(found)
    }

    /// Search from a zero-based history position, including that entry, without
    /// moving the current cursor. A one-past-end position searches backward
    /// from the newest entry and has no forward entries. Positions beyond the
    /// history end fall back to the current cursor, matching GNU History. If
    /// that cursor is beyond the end, the fallback returns `None`.
    pub fn history_search_pos(
        &self,
        needle: &str,
        direction: HistoryDirection,
        pos: usize,
    ) -> Option<HistorySearchMatch> {
        self.history_search_pos_bytes(needle.as_bytes(), direction, pos)
    }

    /// Search from a zero-based history position using a byte needle.
    ///
    /// This is the byte-oriented form of [`Self::history_search_pos`]; the
    /// needle may contain invalid UTF-8. The search still includes the entry at
    /// `pos` and does not move the cursor.
    pub fn history_search_pos_bytes(
        &self,
        needle: &[u8],
        direction: HistoryDirection,
        pos: usize,
    ) -> Option<HistorySearchMatch> {
        let start = if pos > self.entries.len() {
            if self.offset_beyond_end() {
                return None;
            }
            self.where_history()
        } else {
            pos
        };
        self.search_from_pos_bytes(needle, direction, start, false)
    }

    fn search_from_pos_bytes(
        &self,
        needle: &[u8],
        direction: HistoryDirection,
        pos: usize,
        anchored: bool,
    ) -> Option<HistorySearchMatch> {
        self.search_from_pos_bytes_with_case(needle, direction, pos, anchored, false)
    }

    fn search_from_pos_bytes_with_case(
        &self,
        needle: &[u8],
        direction: HistoryDirection,
        pos: usize,
        anchored: bool,
        ignore_case: bool,
    ) -> Option<HistorySearchMatch> {
        if needle.is_empty() || self.entries.is_empty() {
            return None;
        }
        match direction {
            HistoryDirection::Previous => {
                let end = pos.min(self.entries.len().saturating_sub(1));
                let needle_mask = byte_bigram_mask(needle);
                // A one-byte ignore-case query has no bigram bits to filter on.
                let prefilter = !anchored && (!ignore_case || needle.len() > 1);
                let finder = memchr::memmem::FinderRev::new(needle);
                self.entries
                    .range(..=end)
                    .enumerate()
                    .rev()
                    .find_map(|(idx, entry)| {
                        if prefilter && self.search_masks[idx] & needle_mask != needle_mask {
                            return None;
                        }
                        let byte_offset = if anchored {
                            starts_with_bytes(&entry.line_bytes, needle, ignore_case).then_some(0)
                        } else if ignore_case {
                            rfind_bytes_with_case(&entry.line_bytes, needle, ignore_case)
                        } else {
                            // GNU scans backwards from the end of the line,
                            // so the offset is the last occurrence.
                            finder.rfind(&entry.line_bytes)
                        }?;
                        Some(HistorySearchMatch {
                            entry_index: idx,
                            byte_offset,
                            line_bytes: entry.line_bytes.clone(),
                        })
                    })
            }
            HistoryDirection::Next => {
                let start = pos.min(self.entries.len());
                self.entries
                    .range(start..)
                    .enumerate()
                    .find_map(|(offset, entry)| {
                        let byte_offset = if anchored {
                            starts_with_bytes(&entry.line_bytes, needle, ignore_case).then_some(0)
                        } else {
                            find_bytes_with_case(&entry.line_bytes, needle, ignore_case)
                        }?;
                        Some(HistorySearchMatch {
                            entry_index: start + offset,
                            byte_offset,
                            line_bytes: entry.line_bytes.clone(),
                        })
                    })
            }
        }
    }

    /// Search containing forward from cursor bytes without wrapping at history end.
    pub fn search_containing_forward_from_cursor_bytes(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
    ) -> Option<Vec<u8>> {
        self.search_containing_forward_from_cursor_bytes_with_case(needle, current, false)
    }

    /// Search containing forward from cursor bytes with optional ASCII-only case-insensitive matching.
    pub fn search_containing_forward_from_cursor_bytes_with_case(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        if self.offset_beyond_end() {
            return None;
        }
        if self.entries.is_empty() {
            return None;
        }
        if self.cursor.is_none() {
            self.current_edit = current;
            return None;
        }
        let start = self.cursor?;
        let current_matches =
            find_bytes_with_case(&self.entries[start].line_bytes, needle, ignore_case).is_some();
        let found = self
            .entries
            .range(start + usize::from(current_matches)..)
            .position(|entry| {
                find_bytes_with_case(&entry.line_bytes, needle, ignore_case).is_some()
            })
            .map(|offset| start + usize::from(current_matches) + offset)?;
        self.cursor = Some(found);
        Some(self.entries[found].line_bytes.clone())
    }

    /// Search containing backward from cursor bytes.
    pub fn search_containing_backward_from_cursor_bytes(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
    ) -> Option<Vec<u8>> {
        self.search_containing_backward_from_cursor_bytes_with_case(needle, current, false)
    }

    /// Search containing backward from cursor bytes with optional ASCII-only case-insensitive matching.
    pub fn search_containing_backward_from_cursor_bytes_with_case(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        self.search_backward_matching(current, |line| {
            find_bytes_with_case(line, needle, ignore_case).is_some()
        })
    }

    /// Return the current base for GNU-style absolute event numbers.
    ///
    /// The first resident entry, when present, uses this number; resident
    /// ordinals can be added with checked arithmetic. The base also identifies
    /// the next event number when the history is empty. When stifling removes
    /// entries, it follows GNU History's reset to the number removed by that
    /// call; pushes under a zero cap do not advance it. Returns `None` only if
    /// that number cannot be represented by `usize`.
    pub fn event_base(&self) -> Option<usize> {
        self.event_base_offset.checked_add(1)
    }

    /// Untouched history-file version default.
    ///
    /// GNU 8.3 `history.h` marks `history_file_version` reserved for future
    /// use. Pinned GNU History 8.3-p6 reports the untouched initial value 1
    /// before any read and after plain, timestamped, and range reads,
    /// timestamped writes, and clears (see
    /// `.github/scripts/readline-history-file-version.py`); it never derives
    /// the value from file contents. Applications may assign the GNU global
    /// (an ad-hoc check assigning 7 keeps 7 through reads, writes, and clears
    /// with normal stamped output); it neither detects the on-disk format nor
    /// governs the tested read/write I/O. This always returns the untouched
    /// default; reads, writes, loads, clears, and failures leave it unchanged.
    /// There is no setter, as the probe does not establish the need.
    pub fn file_version(&self) -> i32 {
        HISTORY_FILE_VERSION_CURRENT
    }

    /// Pinned GNU `history_multiline_entries` value.
    ///
    /// Starts at 0 for a fresh history. A successful file-based read or load
    /// (full, range, capped/suffix, or timestamp-only) adds one exactly when
    /// the read-side `history_write_timestamps` knob is set and the first
    /// physical line of the file is a marker-plus-digits record for the
    /// active recognizer. The peek is always at file line 1 regardless of
    /// range (`from`/`to`) or cap, so a range starting past the marker still
    /// flips when the file itself leads with one, and a timestamp-only file
    /// flips with no entries imported. A `false` knob never flips, and a
    /// late marker never flips.
    ///
    /// The increment happens before grouping. Default (no-options) reads and
    /// loads use the stored [`Self::write_timestamps`] knob and the stored
    /// [`Self::comment_char`] recognizer (`0`/`b'#'` keep the implicit `#`,
    /// any other byte selects that explicit marker), and group that same
    /// read as [`HistoryMultiline::Joined`] when the post-transition counter
    /// is nonzero, otherwise [`HistoryMultiline::PerLine`]. Explicit-options
    /// reads use `options.write_timestamps` for the trigger and keep the
    /// caller `options.multiline` grouping unchanged, so an explicit
    /// `PerLine` read with `write_timestamps` set flips yet still splits
    /// lines. An explicit `Joined` read of a late-stamped file keeps the
    /// counter unchanged and stays joined.
    ///
    /// The recognizer counts a leading `#`-plus-digits line even when the
    /// stored comment character is `0`; only the active marker counts
    /// otherwise, so a leading `#` line does not flip when the active marker
    /// is `!` (pinned s8b), while a leading `!` line flips only for `!`
    /// (pinned s8a). Generated timestamps keep the existing stored-only
    /// policy for the implicit marker: `0`/`b'#'` assign no generated stamps
    /// on reads even when the transition fires, so the trailing lines of a
    /// leading-stamped file under comment `0` stay untimestamped in Sushline
    /// while GNU assigns them current-time records.
    ///
    /// A Joined load whose leading segment has no preceding timestamp record
    /// continues the resident last entry instead of starting a new entry.
    /// Clearing and file writes preserve the value. Resetting this value to 0
    /// with [`Self::set_multiline_entries`] reproduces an application-side
    /// reset.
    pub fn multiline_entries(&self) -> i64 {
        self.multiline_entries
    }

    /// Set the pinned GNU `history_multiline_entries` value.
    ///
    /// This mirrors assigning GNU's process-global variable. It does not
    /// reparse or regroup resident entries; it is the pre-transition counter
    /// for the next default read or load, whose post-transition value
    /// selects that read's grouping (nonzero joins, zero splits per physical
    /// line) together with the stored [`Self::write_timestamps`] knob and
    /// the file-leading marker.
    pub fn set_multiline_entries(&mut self, value: i64) {
        self.multiline_entries = value;
    }

    /// Pinned GNU `history_write_timestamps` value.
    ///
    /// Starts at `false` for a fresh history. Only
    /// [`Self::set_write_timestamps`] changes it. It is the shared timestamp
    /// policy for default (no-options) reads and loads and for plain writes
    /// and appends: [`HistoryWriteOptions::write_timestamps`] and
    /// [`HistoryAppendOptions::write_timestamps`] default to `None`, which
    /// follows this value, while `Some(true)`/`Some(false)` override it for
    /// one call. Explicit-options reads use
    /// [`HistoryReadOptions::write_timestamps`] unchanged and ignore this
    /// value.
    ///
    /// For reads, when `true`, the next default full, range, or
    /// capped read/load increments [`Self::multiline_entries`] by one before
    /// grouping if the file's first physical line is a marker-plus-digits
    /// record for the stored [`Self::comment_char`] recognizer, matching the
    /// pinned GNU 8.3-p6 `history_write_timestamps = 1` transition. When
    /// `false`, default reads never flip and a fresh default load stays
    /// [`HistoryMultiline::PerLine`], matching `history_write_timestamps = 0`.
    ///
    /// For writes and appends, `true` emits stored timestamp records
    /// verbatim (unstamped entries stay bare) and `false` strips them.
    /// Stamping still happens at [`Self::push`] creation time, never at write
    /// time.
    pub fn write_timestamps(&self) -> bool {
        self.write_timestamps
    }

    /// Set the pinned GNU `history_write_timestamps` value.
    ///
    /// This mirrors assigning GNU's process-global variable. It does not
    /// reparse or regroup resident entries; it gates whether the next default
    /// read or load may increment [`Self::multiline_entries`] and whether
    /// plain writes and appends emit stored timestamps. Explicit-options reads
    /// keep using [`HistoryReadOptions::write_timestamps`], and explicit
    /// `Some` write/append options override this value.
    pub fn set_write_timestamps(&mut self, value: bool) {
        self.write_timestamps = value;
    }

    /// Pinned GNU `history_comment_char` value.
    ///
    /// Starts at `b'#'` for a fresh history. Only [`Self::set_comment_char`]
    /// changes it; clearing, file writes, and the timestamped-read flip of
    /// [`Self::multiline_entries`] leave it unchanged.
    ///
    /// The stored character selects the timestamp marker for default
    /// (no-options) reads and loads and the add-time marker for
    /// [`Self::push`] and [`Self::push_bytes`]: `0` stores no timestamp on
    /// new entries, while any other byte (including `b'#'`) stores
    /// `<comment_char><current Unix seconds>` at creation, independent of
    /// [`Self::write_timestamps`]. For default reads, `0` assigns no
    /// generated stamps yet still detects `#` records like `#` on reads;
    /// `b'#'` keeps the implicit `#` behavior; any other byte behaves like an
    /// explicit [`HistoryReadOptions::timestamp_marker`] selection for those
    /// default reads. Timestamped writes and appends only re-emit stored
    /// records verbatim when timestamps are requested (regardless of the
    /// current value, so stored `'!'`/`'#'` records survive a later switch
    /// or a zero value); unstamped entries stay bare even with timestamps
    /// requested. Explicit-options reads use `options.timestamp_marker`
    /// unchanged and ignore this value, and explicit-options writes likewise
    /// emit only stored stamps. A `false` timestamp flag strips all stamps.
    ///
    /// The pinned probe is
    /// `.github/scripts/readline-history-comment-char.py`.
    pub fn comment_char(&self) -> u8 {
        self.comment_char
    }

    /// Set the pinned GNU `history_comment_char` value.
    ///
    /// This mirrors assigning GNU's process-global variable. It does not
    /// reparse or regroup resident entries; it selects the effective marker
    /// of the next default read or load and the add-time marker of the next
    /// [`Self::push`] or [`Self::push_bytes`] entry. It never rewrites
    /// stored timestamps or generates records at write time.
    pub fn set_comment_char(&mut self, comment_char: u8) {
        self.comment_char = comment_char;
    }

    /// Effective timestamp marker for default reads and loads.
    ///
    /// `0` and `b'#'` keep the implicit default (`None`); any other stored
    /// byte selects that explicit marker (`Some(byte)`).
    pub(crate) fn effective_read_marker(&self) -> Option<u8> {
        if self.comment_char == 0 || self.comment_char == DEFAULT_TIMESTAMP_MARKER {
            None
        } else {
            Some(self.comment_char)
        }
    }

    /// Add-time timestamp record for a new [`Self::push`] entry.
    ///
    /// A zero [`Self::comment_char`] stores no timestamp; any other byte
    /// stores `<comment_char><current Unix seconds>`. This is independent of
    /// [`Self::write_timestamps`]: the flag only selects whether later
    /// timestamped writes emit the stored record, never whether creation
    /// stores one.
    pub(crate) fn new_entry_timestamp(&self) -> Option<Vec<u8>> {
        if self.comment_char == 0 {
            return None;
        }
        let mut record = Vec::with_capacity(1 + 20);
        record.push(self.comment_char);
        record.extend_from_slice(current_unix_seconds().to_string().as_bytes());
        Some(record)
    }

    /// Get 1 based entry by resident ordinal.
    pub fn get_1_based_entry(&self, index: usize) -> Option<&HistoryEntry> {
        index.checked_sub(1).and_then(|idx| self.entries.get(idx))
    }

    /// Get an entry by its GNU-style absolute event number.
    pub(crate) fn get_event_entry(&self, event: usize) -> Option<&HistoryEntry> {
        event
            .checked_sub(self.event_base()?)
            .and_then(|index| self.entries.get(index))
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    find_bytes_with_case(haystack, needle, false)
}

fn find_bytes_with_case(haystack: &[u8], needle: &[u8], ignore_case: bool) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if !ignore_case {
        return memchr::memmem::find(haystack, needle);
    }
    haystack
        .windows(needle.len())
        .position(|window| bytes_equal(window, needle, ignore_case))
}

fn rfind_case_insensitive_candidates(
    haystack: &[u8],
    needle: &[u8],
    positions: impl Iterator<Item = usize>,
) -> Option<usize> {
    for pos in positions {
        if bytes_equal(&haystack[pos..pos + needle.len()], needle, true) {
            return Some(pos);
        }
    }
    None
}

fn rfind_bytes_with_case(haystack: &[u8], needle: &[u8], ignore_case: bool) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if !ignore_case {
        return memchr::memmem::rfind(haystack, needle);
    }
    let last_start = haystack.len().checked_sub(needle.len())?;
    let candidates = &haystack[..=last_start];
    let lower = needle[0].to_ascii_lowercase();
    let upper = needle[0].to_ascii_uppercase();
    if lower == upper {
        rfind_case_insensitive_candidates(haystack, needle, memchr::memrchr_iter(lower, candidates))
    } else {
        rfind_case_insensitive_candidates(
            haystack,
            needle,
            memchr::memrchr2_iter(lower, upper, candidates),
        )
    }
}

fn starts_with_bytes(haystack: &[u8], needle: &[u8], ignore_case: bool) -> bool {
    haystack
        .get(..needle.len())
        .map(|window| bytes_equal(window, needle, ignore_case))
        .unwrap_or(false)
}

fn bytes_equal(left: &[u8], right: &[u8], ignore_case: bool) -> bool {
    if !ignore_case {
        return left == right;
    }
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

// A substring contains all of its needle's ASCII-folded byte pairs. These are
// only a prefilter: exact matching preserves semantics in both case modes.
// Hash collisions admit extra checks; zero pairs (including one-byte needles) filter none.
fn byte_bigram_mask(bytes: &[u8]) -> u64 {
    bytes.windows(2).fold(0, |mask, pair| {
        let k =
            u16::from_be_bytes([pair[0].to_ascii_lowercase(), pair[1].to_ascii_lowercase()]) as u32;
        let product = k.wrapping_mul(0x9e37_79b1);
        let h = product ^ (product >> 16);
        mask | (1u64 << (h & 63))
    })
}

#[cfg(test)]
mod tests {
    use super::{
        History, HistoryDirection, HistorySearchMatch, find_bytes_with_case, rfind_bytes_with_case,
    };

    #[test]
    fn event_base_reports_unrepresentable_next_event_number() {
        let mut history = History::new();
        history.event_base_offset = usize::MAX;
        assert_eq!(history.event_base(), None);
        assert_eq!(history.get_event_entry(usize::MAX), None);
    }

    #[test]
    fn restore_line_and_undo_restores_search_mask_and_modified_flag() {
        use super::HistoryUndoEntry;

        let mut history = History::new();
        history.push("alpha old");
        history.push("alpha new");
        history.set_line_bytes(1, b"edited line".to_vec());
        assert!(
            history
                .search_from_pos_bytes(b"edited", HistoryDirection::Previous, 1, false)
                .is_some()
        );

        history.set_undo_list(
            1,
            vec![HistoryUndoEntry {
                start: 0,
                deleted: Vec::new(),
                inserted: b"edited".to_vec(),
                undo_point: Some(6),
            }],
        );
        assert!(history.entries()[1].modified);
        assert!(!history.restore_line_and_undo(history.len(), Vec::new(), Vec::new(), false));
        assert!(history.restore_line_and_undo(1, b"alpha new".to_vec(), Vec::new(), true));
        assert_eq!(history.entries()[1].line_bytes, b"alpha new");
        assert!(history.entries()[1].undo_list.is_empty());
        assert!(history.entries()[1].modified);
        assert!(
            history
                .search_from_pos_bytes(b"edited", HistoryDirection::Previous, 1, false)
                .is_none()
        );
        assert_eq!(
            history.search_from_pos_bytes(b"alpha new", HistoryDirection::Previous, 1, true),
            Some(super::HistorySearchMatch {
                entry_index: 1,
                byte_offset: 0,
                line_bytes: b"alpha new".to_vec(),
            })
        );

        history.set_line_bytes(0, b"edited old".to_vec());
        assert!(history.entries()[0].modified);
        assert!(history.restore_line_and_undo(0, b"alpha old".to_vec(), Vec::new(), false));
        assert_eq!(history.entries()[0].line_bytes, b"alpha old");
        assert!(!history.entries()[0].modified);
    }

    #[test]
    fn previous_search_matches_reference_after_mutations() {
        fn check(history: &History) {
            let mut needles: Vec<&[u8]> = vec![
                b"",
                b"a",
                b"z",
                b"abc",
                b"ABC",
                b"aba",
                b"replaced",
                b"absent",
                b"\x00\xff",
                b"\xff",
                b"\xff\x80",
                b"\x80\x00",
            ];
            // Every substring must survive the filter, including raw bytes.
            for entry in history.entries() {
                for start in 0..entry.line_bytes.len() {
                    for end in start + 1..=entry.line_bytes.len() {
                        needles.push(&entry.line_bytes[start..end]);
                    }
                }
            }
            for needle in needles {
                for pos in 0..=history.len() {
                    for (anchored, ignore_case) in [(false, false), (true, false), (false, true)] {
                        let expected = history.entries().iter().enumerate().rev().find_map(
                            |(index, entry)| {
                                if index > pos || needle.is_empty() {
                                    return None;
                                }
                                let byte_offset =
                                    entry.line_bytes.windows(needle.len()).rposition(|bytes| {
                                        if ignore_case {
                                            bytes.eq_ignore_ascii_case(needle)
                                        } else {
                                            bytes == needle
                                        }
                                    })?;
                                let byte_offset = if anchored {
                                    entry.line_bytes.starts_with(needle).then_some(0)?
                                } else {
                                    byte_offset
                                };
                                Some(HistorySearchMatch {
                                    entry_index: index,
                                    byte_offset,
                                    line_bytes: entry.line_bytes.clone(),
                                })
                            },
                        );
                        assert_eq!(
                            history.search_from_pos_bytes_with_case(
                                needle,
                                HistoryDirection::Previous,
                                pos,
                                anchored,
                                ignore_case,
                            ),
                            expected,
                            "needle={needle:?}, pos={pos}, anchored={anchored}, ignore_case={ignore_case}",
                        );
                    }
                }
            }
        }

        let mut history = History::new();
        for line in [
            b"old abc".as_slice(),
            b"ababa",
            b"\x00\xffa\x00\xff",
            b"ABC",
            b"",
        ] {
            history.push_bytes(line.to_vec());
            check(&history);
        }
        // A suppressed append must not insert a mask of its own.
        history.push_entry(Vec::new(), None, true);
        check(&history);
        history.enforce_max_len(Some(4));
        check(&history);
        history.stifle(4);
        history.push("new abc abc");
        check(&history);
        assert!(history.replace(0, "replaced aba aba").is_some());
        check(&history);
        assert!(history.set_line_bytes(1, b"\xff\x80\x00\xff\x80".to_vec()));
        check(&history);
        assert!(history.set_line_bytes(1, b"\xff\x80\x00\xff\x80".to_vec()));
        assert!(history.remove(2).is_some());
        check(&history);
        assert!(history.remove(history.len()).is_none());
        assert!(history.replace(history.len(), "invalid").is_none());
        assert!(!history.set_line_bytes(history.len(), vec![0]));
        check(&history);
        history.clear();
        check(&history);
        history.push_bytes(b"\x80\x00abcabc".to_vec());
        history.push("ABC");
        check(&history);
        history.stifle(0);
        history.push("discarded");
        check(&history);
    }

    #[test]
    fn byte_substring_matching_preserves_boundaries_and_case() {
        for ignore_case in [false, true] {
            assert_eq!(rfind_bytes_with_case(b"", b"", ignore_case), Some(0));
            assert_eq!(rfind_bytes_with_case(b"abc", b"", ignore_case), Some(0));
            assert_eq!(rfind_bytes_with_case(b"", b"a", ignore_case), None);
            assert_eq!(rfind_bytes_with_case(b"ab", b"abc", ignore_case), None);
            assert_eq!(
                rfind_bytes_with_case(b"\xffabcabc", b"abc", ignore_case),
                Some(4)
            );
            assert_eq!(
                rfind_bytes_with_case(b"ababa", b"aba", ignore_case),
                Some(2)
            );
            assert_eq!(
                rfind_bytes_with_case(b"\x00\xffa\x00\xff", b"\x00\xff", ignore_case),
                Some(3)
            );
            assert_eq!(
                rfind_bytes_with_case("Ä".as_bytes(), "ä".as_bytes(), ignore_case),
                None
            );
            assert_eq!(find_bytes_with_case(b"", b"", ignore_case), Some(0));
            assert_eq!(find_bytes_with_case(b"abc", b"", ignore_case), Some(0));
            assert_eq!(find_bytes_with_case(b"", b"a", ignore_case), None);
            assert_eq!(find_bytes_with_case(b"ab", b"abc", ignore_case), None);
            assert_eq!(
                find_bytes_with_case(b"\xffabcabc", b"abc", ignore_case),
                Some(1)
            );
            assert_eq!(
                find_bytes_with_case(b"a\x00\xff", b"\x00\xff", ignore_case),
                Some(1)
            );
            assert_eq!(
                find_bytes_with_case("Ä".as_bytes(), "ä".as_bytes(), ignore_case),
                None
            );
        }
        assert_eq!(rfind_bytes_with_case(b"aA", b"a", true), Some(1));
        assert_eq!(rfind_bytes_with_case(b"aA", b"A", true), Some(1));
        assert_eq!(
            rfind_bytes_with_case(b"\xff\x80\xff", b"\xff", true),
            Some(2)
        );
        assert_eq!(rfind_bytes_with_case(b"aA", b"a", false), Some(0));
        assert_eq!(rfind_bytes_with_case(b"xABC", b"abc", false), None);
        assert_eq!(rfind_bytes_with_case(b"xABCabc", b"ABC", false), Some(1));
        assert_eq!(rfind_bytes_with_case(b"xABCabc", b"ABC", true), Some(4));
        assert_eq!(rfind_bytes_with_case(b"aBaBa", b"AbA", true), Some(2));
        assert_eq!(rfind_bytes_with_case(b"abXa!", b"ab", true), Some(0));
        let mut dense_candidates = vec![b'a'; 128];
        dense_candidates.extend_from_slice(b"ab#ba#ac#cz#zz");
        assert_eq!(
            rfind_bytes_with_case(&dense_candidates, b"abaczz", true),
            None
        );
        let mut earlier_match = b"abaczz".to_vec();
        earlier_match.extend_from_slice(&dense_candidates);
        assert_eq!(
            rfind_bytes_with_case(&earlier_match, b"abaczz", true),
            Some(0)
        );
        assert_eq!(find_bytes_with_case(b"xABC", b"abc", false), None);
        assert_eq!(find_bytes_with_case(b"xABC", b"abc", true), Some(1));
    }

    #[test]
    fn enforce_max_len_preserving_position_without_trim_keeps_navigation_and_edit() {
        let mut history = History::new();
        for entry in ["one", "two", "three", "four"] {
            history.push(entry);
        }
        history.reset_cursor();
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
            Some(b"four".to_vec())
        );
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
            Some(b"three".to_vec())
        );

        history.enforce_max_len_preserving_position(Some(5));
        assert_eq!(history.current_index(), Some(2));
        assert_eq!(history.current_history().unwrap().line(), "three");

        history.enforce_max_len_preserving_position(None);
        assert_eq!(history.current_index(), Some(2));
        assert_eq!(history.current_history().unwrap().line(), "three");
        assert_eq!(history.end_bytes(), Some(b"draft".to_vec()));
    }

    #[test]
    fn enforce_max_len_preserving_position_trim_resets_navigation() {
        let mut history = History::new();
        for entry in ["one", "two", "three", "four"] {
            history.push(entry);
        }
        history.reset_cursor();
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
            Some(b"four".to_vec())
        );
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
            Some(b"three".to_vec())
        );

        history.enforce_max_len_preserving_position(Some(2));
        assert_eq!(
            history
                .entries()
                .iter()
                .map(|entry| entry.line())
                .collect::<Vec<_>>(),
            ["three", "four"]
        );
        assert_eq!(history.where_history(), history.len());
        assert_eq!(history.current_index(), None);
        assert_eq!(history.current_history(), None);

        // Down once restores the saved edit; thereafter navigation is ordinary.
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Next, b"three".to_vec()),
            Some(b"draft".to_vec())
        );
        assert_eq!(history.current_index(), None);
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Next, Vec::new()),
            None
        );
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
            Some(b"four".to_vec())
        );
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
            Some(b"three".to_vec())
        );
    }

    #[test]
    fn trimmed_edit_restore_survives_backward_then_forward() {
        let mut history = History::new();
        for entry in ["one", "two", "three", "four"] {
            history.push(entry);
        }
        history.reset_cursor();
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
            Some(b"four".to_vec())
        );
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
            Some(b"three".to_vec())
        );

        history.enforce_max_len_preserving_position(Some(2));
        assert_eq!(history.current_index(), None);

        // Back up from the unpositioned end: the buffer still shows `three`,
        // but the newest survivor is recalled without saving that buffer.
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Previous, b"three".to_vec()),
            Some(b"four".to_vec())
        );
        assert_eq!(history.current_index(), Some(1));

        // The first forward step back to the end restores the edit from
        // before the trim, not the intervening history line.
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Next, Vec::new()),
            Some(Vec::new())
        );
        assert_eq!(history.current_index(), None);
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Next, Vec::new()),
            None
        );
    }
}
