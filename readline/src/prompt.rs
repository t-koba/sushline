use crate::buffer::{bytes_lossless, escape_raw_marker, utf8_sequence_len};
use crate::width::{char_width, text_width};

/// The backslash sequences a prompt's text is read as.
///
/// GNU Readline draws the prompt it is given: it reads the invisible markers
/// the shell hands it and leaves every other byte as it is. A shell expands
/// its own prompt escapes before the editor sees them, so an editor that
/// decodes them changes a prompt the caller meant literally. The shell's
/// spelling is therefore an explicit choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PromptEscapes {
    /// The prompt text as given; only Readline's own invisible markers are
    /// read.
    #[default]
    None,
    /// The shell's prompt spelling: the backslash sequences a shell reads in
    /// a prompt.
    ///
    /// A shell reads the prompt escapes in two passes: the first reads the
    /// escapes, the second removes the quoting its expansion removes. The
    /// escapes the first pass reads are `\\`, `\a`, `\e`, `\n` and `\r`, `\[`
    /// and `\]` mark a non-printing span, and `\NNN` with exactly three
    /// octal digits is one byte, or the character with that code point when
    /// the byte is above 0x7f. The second pass reads `\\`, `\"`, `\$` and
    /// `` \` ``. Every other backslash sequence is left as it was written.
    ///
    /// What a shell does with the result is its own work: the shell's prompt
    /// sequences (`\u`, `\w`, `\t`, ...) name the shell's variables, and
    /// the shell expands the parameters and commands a prompt holds. Neither
    /// is read here, so a prompt the shell would expand is drawn here as it
    /// was written, with the escapes read the way the shell reads them.
    ///
    /// A byte above 0x7f has no single-byte spelling in a UTF-8 prompt, so
    /// an octal escape above it is carried as the character with that code
    /// point, and the prompt is drawn as UTF-8 rather than as the bytes the
    /// shell writes.
    Shell,
}

/// An owned application prompt returned by [`crate::ReadLineSession::save_prompt`]
/// or [`crate::HookAccess::save_prompt`] (on `CommandEditor`, `HookEditor`,
/// hence `StartupEditor`/`EventEditor`). Hook snapshots reflect entry
/// state, not queued prompt changes.
///
/// The token does not borrow or lock a session and can be stored while the
/// host suspends a read or starts a nested read. Restoring it consumes the
/// token and changes only the active read's application prompt; it does not
/// clear an active message overlay or restore other editor state. Applications
/// own the token and decide whether to keep or clone it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedPrompt(Prompt);

impl SavedPrompt {
    pub(crate) fn capture(prompt: &Prompt) -> Self {
        Self(prompt.clone())
    }

    pub(crate) fn into_prompt(self) -> Prompt {
        self.0
    }
}

/// Primary prompt with an optional right-side prompt.
///
/// Prompts are byte-preserving: the exact input bytes are retained and drawn
/// verbatim on byte-capable terminals, including bytes that are not valid
/// UTF-8; the Windows console backend substitutes one U+FFFD cell per invalid
/// byte. [`Prompt::raw`] and
/// [`Prompt::visible`] are lossy UTF-8 views (invalid sequences become
/// U+FFFD); [`Prompt::raw_bytes`] and [`Prompt::visible_bytes`] are exact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    raw: String,
    visible: String,
    raw_bytes: Vec<u8>,
    visible_bytes: Vec<u8>,
    width: usize,
    escapes: PromptEscapes,
    marked: bool,
    right_prompt: Option<Box<Prompt>>,
}

impl Prompt {
    /// New.
    ///
    /// The text is taken as given: only Readline's own invisible markers
    /// (`\x01` ... `\x02`) are read, so a prompt the caller meant literally
    /// stays literal. A shell expands its own prompt escapes before it hands
    /// the prompt to the editor, and GNU Readline draws the prompt it is
    /// given. [`Prompt::with_escapes`] reads the shell's spelling instead.
    pub fn new(raw: impl Into<String>) -> Self {
        Self::with_escapes(raw, PromptEscapes::None)
    }

    /// New prompt whose text is read as `escapes` says.
    pub fn with_escapes(raw: impl Into<String>, escapes: PromptEscapes) -> Self {
        let raw_string = raw.into();
        Self::build(raw_string.into_bytes(), escapes, false)
    }

    /// New prompt from exact bytes.
    ///
    /// Invalid UTF-8 bytes are retained verbatim, count one cell each in
    /// [`Prompt::width`], and are drawn as raw bytes by the built-in
    /// renderer on byte-capable terminals; the Windows console backend
    /// substitutes one U+FFFD cell per invalid byte. Valid text keeps the
    /// [`PromptEscapes::None`] meaning:
    /// only `\x01`/`\x02` markers are read.
    pub fn from_bytes(raw: Vec<u8>) -> Self {
        Self::from_bytes_with_escapes(raw, PromptEscapes::None)
    }

    /// New prompt from exact bytes read as `escapes` says.
    ///
    /// Valid text is decoded like [`Prompt::with_escapes`]; invalid bytes
    /// pass through verbatim, count one cell each, and survive rendering.
    pub fn from_bytes_with_escapes(raw: Vec<u8>, escapes: PromptEscapes) -> Self {
        Self::build(raw, escapes, false)
    }

    fn build(raw_bytes: Vec<u8>, escapes: PromptEscapes, marked: bool) -> Self {
        let units = decode_prompt_bytes(&raw_bytes, escapes);
        let (visible_bytes, width) = visible_bytes_and_width(&units);
        let raw = String::from_utf8_lossy(&raw_bytes).into_owned();
        let visible = String::from_utf8_lossy(&visible_bytes).into_owned();
        Self {
            raw,
            visible,
            raw_bytes,
            visible_bytes,
            width,
            escapes,
            marked,
            right_prompt: None,
        }
    }

    /// A prompt whose text is already rendered text.
    ///
    /// The text carries the raw-byte markers of the render domain, so a
    /// marker in it is not escaped: it is read as the mark of a byte.
    pub(crate) fn marked_text(raw: impl Into<String>) -> Self {
        let raw_string = raw.into();
        Self::build(raw_string.into_bytes(), PromptEscapes::None, true)
    }

    /// Set an optional right-side prompt for the built-in renderer.
    ///
    /// The right prompt is read using the same [`PromptEscapes`] spelling as
    /// this prompt. The built-in renderer draws it only when it can fit on the
    /// active input row without wrapping or overlapping the prompt and line.
    /// Otherwise it is omitted for that redraw. A custom redisplay callback
    /// owns the full frame and must draw any right prompt itself.
    pub fn with_right_prompt(mut self, raw: impl Into<String>) -> Self {
        self.right_prompt = Some(Box::new(Self::with_escapes(raw, self.escapes)));
        self
    }

    /// Set an optional right-side prompt from exact bytes.
    ///
    /// Invalid bytes are retained verbatim like [`Prompt::from_bytes`],
    /// using this prompt's [`PromptEscapes`] spelling.
    pub fn with_right_prompt_bytes(mut self, raw: Vec<u8>) -> Self {
        let escapes = self.escapes;
        self.right_prompt = Some(Box::new(Self::from_bytes_with_escapes(raw, escapes)));
        self
    }

    /// The optional right-side prompt.
    pub fn right_prompt(&self) -> Option<&Prompt> {
        self.right_prompt.as_deref()
    }

    /// The escapes the prompt's text is read as.
    pub fn escapes(&self) -> PromptEscapes {
        self.escapes
    }

    /// Raw prompt text as a lossy UTF-8 view.
    ///
    /// Invalid bytes become U+FFFD; use [`Prompt::raw_bytes`] for exact bytes.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Visible prompt text as a lossy UTF-8 view.
    ///
    /// Invalid bytes become U+FFFD; use [`Prompt::visible_bytes`] for exact bytes.
    pub fn visible(&self) -> &str {
        &self.visible
    }

    /// Exact input bytes of the prompt.
    pub fn raw_bytes(&self) -> &[u8] {
        &self.raw_bytes
    }

    /// Exact visible bytes of the prompt (markers stripped, shell escapes decoded).
    ///
    /// Hidden spans are included; only the markers themselves are removed.
    /// This is what the built-in renderer draws, encoded losslessly.
    pub fn visible_bytes(&self) -> &[u8] {
        &self.visible_bytes
    }

    /// Rendered text (lossless render-domain encoding) of the visible bytes.
    ///
    /// Valid characters are kept, genuine raw-byte markers are escaped, and
    /// invalid bytes are carried as marker-plus-placeholder so
    /// `rendered_string_to_bytes` restores the exact terminal bytes.
    pub(crate) fn visible_rendered(&self) -> String {
        render_visible_bytes(&self.visible_bytes)
    }

    /// The logical visible width of the prompt's last line.
    ///
    /// Valid UTF-8 text uses Unicode grapheme-cluster widths. An unmarked tab
    /// counts as one logical prompt column; redisplay measures its terminal
    /// expansion separately when positioning the cursor. Invalid bytes count
    /// one cell each.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Cell units for horizontal redisplay, retaining explicitly hidden bytes.
    pub(crate) fn horizontal_line(&self) -> crate::display::horizontal::DisplayLine {
        let mut line = crate::display::horizontal::DisplayLine::default();
        if self.marked {
            let mut span = String::new();
            let mut was_hidden = false;
            let flush = |line: &mut crate::display::horizontal::DisplayLine,
                         span: &mut String,
                         hidden: bool| {
                let text = std::mem::take(span);
                span.clear();
                if hidden {
                    line.push_hidden(text);
                } else {
                    line.push_prompt_text(&text);
                }
            };
            parse_prompt(&self.raw, self.escapes, |ch, hidden| {
                if hidden != was_hidden {
                    flush(&mut line, &mut span, was_hidden);
                    was_hidden = hidden;
                }
                span.push(ch);
            });
            flush(&mut line, &mut span, was_hidden);
            return line;
        }
        let units = decode_prompt_bytes(&self.raw_bytes, self.escapes);
        let mut span = String::new();
        let mut was_hidden = false;
        let mut first = true;
        let flush = |line: &mut crate::display::horizontal::DisplayLine,
                     span: &mut String,
                     hidden: bool| {
            if span.is_empty() {
                return;
            }
            let text = escape_raw_marker(span);
            span.clear();
            if hidden {
                line.push_hidden(text);
            } else {
                line.push_prompt_text(&text);
            }
        };
        for (unit, hidden) in units {
            if first {
                was_hidden = hidden;
                first = false;
            } else if hidden != was_hidden {
                flush(&mut line, &mut span, was_hidden);
                was_hidden = hidden;
            }
            match unit {
                PromptUnit::Char(ch) => span.push(ch),
                PromptUnit::Raw(byte) => {
                    flush(&mut line, &mut span, was_hidden);
                    let text = bytes_lossless(&[byte]);
                    if was_hidden {
                        line.push_hidden(text);
                    } else {
                        line.push_cell(text, 1);
                    }
                }
            }
        }
        flush(&mut line, &mut span, was_hidden);
        line
    }

    /// Width after a mode/operator prefix on the final line.
    ///
    /// A multiline prompt starts its last line after the prefix, so only the
    /// prompt last line counts; otherwise the prefix last-line width applies.
    pub(crate) fn width_after_prefix(&self, prefix_width: usize) -> usize {
        if self.visible.contains('\n') {
            self.width
        } else {
            prefix_width + self.width
        }
    }
}

impl From<&str> for Prompt {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<Vec<u8>> for Prompt {
    /// Keep bytes verbatim; invalid sequences are retained, not replaced.
    fn from(value: Vec<u8>) -> Self {
        Self::from_bytes(value)
    }
}

impl From<&[u8]> for Prompt {
    /// Keep bytes verbatim; invalid sequences are retained, not replaced.
    fn from(value: &[u8]) -> Self {
        Self::from_bytes(value.to_vec())
    }
}

/// One decoded prompt unit: a character the bytes spell out, or a byte that
/// spells out no character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PromptUnit {
    Char(char),
    Raw(u8),
}

fn decode_one(bytes: &[u8], idx: usize) -> (PromptUnit, usize) {
    let first = bytes[idx];
    if first < 0x80 {
        return (PromptUnit::Char(first as char), 1);
    }
    let needed = utf8_sequence_len(first);
    if needed > 1
        && idx + needed <= bytes.len()
        && let Ok(text) = std::str::from_utf8(&bytes[idx..idx + needed])
        && let Some(ch) = text.chars().next()
    {
        return (PromptUnit::Char(ch), needed);
    }
    (PromptUnit::Raw(first), 1)
}

fn decode_prompt_bytes(bytes: &[u8], escapes: PromptEscapes) -> Vec<(PromptUnit, bool)> {
    match escapes {
        PromptEscapes::None => decode_none_bytes(bytes),
        PromptEscapes::Shell => decode_shell_bytes(bytes),
    }
}

fn decode_none_bytes(bytes: &[u8]) -> Vec<(PromptUnit, bool)> {
    let mut out = Vec::new();
    let mut hidden = false;
    let mut idx = 0;
    while idx < bytes.len() {
        let byte = bytes[idx];
        if byte == 0x01 {
            hidden = true;
            idx += 1;
            continue;
        }
        if byte == 0x02 {
            hidden = false;
            idx += 1;
            continue;
        }
        let (unit, len) = decode_one(bytes, idx);
        out.push((unit, hidden));
        idx += len;
    }
    out
}

fn decode_shell_bytes(bytes: &[u8]) -> Vec<(PromptUnit, bool)> {
    // First pass over bytes.
    let mut decoded: Vec<(PromptUnit, bool)> = Vec::new();
    let mut hidden = false;
    let mut idx = 0;
    while idx < bytes.len() {
        let byte = bytes[idx];
        if byte == 0x01 {
            hidden = true;
            idx += 1;
            continue;
        }
        if byte == 0x02 {
            hidden = false;
            idx += 1;
            continue;
        }
        if byte != b'\\' {
            let (unit, len) = decode_one(bytes, idx);
            decoded.push((unit, hidden));
            idx += len;
            continue;
        }
        // Backslash.
        let Some(&next) = bytes.get(idx + 1) else {
            decoded.push((PromptUnit::Char('\\'), hidden));
            idx += 1;
            continue;
        };
        match next {
            b'[' => {
                hidden = true;
                idx += 2;
            }
            b']' => {
                hidden = false;
                idx += 2;
            }
            b'0'..=b'7' => {
                let octal = if idx + 4 <= bytes.len()
                    && bytes[idx + 1..idx + 4]
                        .iter()
                        .all(|d| d.is_ascii_digit() && *d < b'8')
                {
                    Some(idx + 1..idx + 4)
                } else {
                    None
                };
                if let Some(range) = octal {
                    let mut value: u32 = 0;
                    for digit in &bytes[range] {
                        value = value * 8 + u32::from(*digit - b'0');
                    }
                    match (value & 0xff) as u8 {
                        0 => {}
                        0x01 => hidden = true,
                        0x02 => hidden = false,
                        byte => decoded.push((PromptUnit::Char(char::from(byte)), hidden)),
                    }
                    idx += 4;
                } else {
                    decoded.push((PromptUnit::Char('\\'), hidden));
                    idx += 1;
                }
            }
            other => {
                if other < 0x80 {
                    match prompt_escape(other as char) {
                        Some(decoded_char) => {
                            decoded.push((PromptUnit::Char(decoded_char), hidden));
                            idx += 2;
                        }
                        None => {
                            decoded.push((PromptUnit::Char('\\'), hidden));
                            decoded.push((PromptUnit::Char(other as char), hidden));
                            idx += 2;
                        }
                    }
                } else {
                    // Backslash before a non-ASCII byte stays literal.
                    decoded.push((PromptUnit::Char('\\'), hidden));
                    idx += 1;
                }
            }
        }
    }
    // Second pass: quoting the shell's expansion removes.
    let mut quoted: Vec<(PromptUnit, bool)> = Vec::with_capacity(decoded.len());
    let mut i = 0;
    while i < decoded.len() {
        let (unit, h) = decoded[i];
        let next = decoded.get(i + 1).map(|(u, _)| *u);
        match (unit, next) {
            (PromptUnit::Char('\\'), Some(PromptUnit::Char(next_ch))) => {
                match quoted_escape(next_ch) {
                    Some(q) => {
                        quoted.push((PromptUnit::Char(q), h));
                        i += 2;
                    }
                    None => {
                        if next_ch == '\n' {
                            i += 2;
                        } else {
                            quoted.push((unit, h));
                            i += 1;
                        }
                    }
                }
            }
            _ => {
                quoted.push((unit, h));
                i += 1;
            }
        }
    }
    quoted
}

fn visible_bytes_and_width(units: &[(PromptUnit, bool)]) -> (Vec<u8>, usize) {
    let mut visible = Vec::new();
    let mut width = 0usize;
    let mut run = String::new();
    let flush = |run: &mut String, width: &mut usize| {
        *width += text_width(run);
        run.clear();
    };
    for (unit, hidden) in units {
        match *unit {
            PromptUnit::Char(ch) => {
                if ch == '\n' {
                    flush(&mut run, &mut width);
                    width = 0;
                } else if !hidden {
                    if ch.is_control() {
                        flush(&mut run, &mut width);
                        width += if matches!(ch, '\x1b' | '\t') {
                            1
                        } else {
                            char_width(ch)
                        };
                    } else {
                        run.push(ch);
                    }
                } else {
                    flush(&mut run, &mut width);
                }
                let mut buf = [0; 4];
                visible.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
            PromptUnit::Raw(byte) => {
                flush(&mut run, &mut width);
                if !hidden {
                    width += 1;
                }
                visible.push(byte);
            }
        }
    }
    flush(&mut run, &mut width);
    (visible, width)
}

/// Rendered text for exact visible bytes: valid characters kept (genuine
/// markers escaped), invalid bytes carried as marker-plus-placeholder.
fn render_visible_bytes(visible: &[u8]) -> String {
    let mut out = String::new();
    let mut idx = 0;
    while idx < visible.len() {
        let (unit, _) = decode_one(visible, idx);
        match unit {
            PromptUnit::Char(ch) => {
                if ch == '\u{200b}' {
                    out.push('\u{200b}');
                    out.push('\u{200b}');
                } else {
                    out.push(ch);
                }
                idx += ch.len_utf8();
            }
            PromptUnit::Raw(byte) => {
                out.push_str(&bytes_lossless(&[byte]));
                idx += 1;
            }
        }
    }
    out
}

/// The characters the shell's first pass reads.
///
/// The first pass reads the prompt escapes: the control characters and the
/// backslash itself. Every other backslash sequence is left as it was
/// written.
fn prompt_escape(c: char) -> Option<char> {
    match c {
        '\\' => Some('\\'),
        'a' => Some('\x07'),
        'e' => Some('\x1b'),
        'n' => Some('\n'),
        'r' => Some('\r'),
        _ => None,
    }
}

/// The characters the shell's second pass reads.
///
/// The second pass removes the quoting the shell's expansion removes, so a
/// quoted character loses its backslash.
fn quoted_escape(c: char) -> Option<char> {
    match c {
        '\\' => Some('\\'),
        '"' => Some('"'),
        '$' => Some('$'),
        '`' => Some('`'),
        _ => None,
    }
}

/// The prompt as a shell spells it, with the spans the shell marks as
/// non-printing.
fn decode_shell_prompt(raw: &str) -> Vec<(char, bool)> {
    let chars: Vec<char> = raw.chars().collect();
    let mut decoded: Vec<(char, bool)> = Vec::with_capacity(chars.len());
    let mut hidden = false;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\x01' {
            hidden = true;
            i += 1;
            continue;
        }
        if ch == '\x02' {
            hidden = false;
            i += 1;
            continue;
        }
        if ch != '\\' {
            decoded.push((ch, hidden));
            i += 1;
            continue;
        }
        let Some(&next) = chars.get(i + 1) else {
            decoded.push((ch, hidden));
            i += 1;
            continue;
        };
        match next {
            '[' => {
                hidden = true;
                i += 2;
            }
            ']' => {
                hidden = false;
                i += 2;
            }
            '0'..='7' => {
                // The shell reads an octal escape only when three octal
                // digits follow, and the value it produces is one byte.
                let octal = chars.get(i + 1..i + 4).filter(|digits| {
                    digits
                        .iter()
                        .all(|digit| digit.is_ascii_digit() && *digit < '8')
                });
                if let Some(digits) = octal {
                    let value = digits
                        .iter()
                        .fold(0u32, |acc, digit| acc * 8 + u32::from(*digit as u8 - b'0'));
                    match (value & 0xff) as u8 {
                        // A NUL byte cannot be in the shell's prompt.
                        0 => {}
                        // The invisible-region markers.
                        0x01 => hidden = true,
                        0x02 => hidden = false,
                        byte => decoded.push((char::from(byte), hidden)),
                    }
                    i += 4;
                } else {
                    decoded.push((ch, hidden));
                    i += 1;
                }
            }
            other => match prompt_escape(other) {
                Some(decoded_char) => {
                    decoded.push((decoded_char, hidden));
                    i += 2;
                }
                None => {
                    decoded.push((ch, hidden));
                    decoded.push((other, hidden));
                    i += 2;
                }
            },
        }
    }

    // The second pass removes the quoting the shell's expansion removes.
    let mut quoted: Vec<(char, bool)> = Vec::with_capacity(decoded.len());
    let mut i = 0;
    while i < decoded.len() {
        let (ch, hidden) = decoded[i];
        let next = decoded.get(i + 1).map(|(next, _)| *next);
        match (ch, next) {
            ('\\', Some(next)) => match quoted_escape(next) {
                Some(quoted_char) => {
                    quoted.push((quoted_char, hidden));
                    i += 2;
                }
                None => {
                    if next == '\n' {
                        i += 2;
                    } else {
                        quoted.push((ch, hidden));
                        i += 1;
                    }
                }
            },
            _ => {
                quoted.push((ch, hidden));
                i += 1;
            }
        }
    }
    quoted
}

fn parse_prompt(raw: &str, escapes: PromptEscapes, mut push_decoded: impl FnMut(char, bool)) {
    match escapes {
        PromptEscapes::None => {
            let mut hidden = false;
            for ch in raw.chars() {
                if ch == '\x01' {
                    hidden = true;
                    continue;
                }
                if ch == '\x02' {
                    hidden = false;
                    continue;
                }
                push_decoded(ch, hidden);
            }
        }
        PromptEscapes::Shell => {
            for (ch, hidden) in decode_shell_prompt(raw) {
                push_decoded(ch, hidden);
            }
        }
    }
}

#[cfg(test)]
mod tests;
