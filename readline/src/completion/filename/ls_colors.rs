use std::borrow::Cow;
use std::collections::HashMap;

pub(super) fn ls_color_suffix_key(key: &str) -> (Option<Cow<'_, [u8]>>, &str) {
    let mut bytes = key.as_bytes().iter();
    let mut decoded = None;
    while let Some(&byte) = bytes.as_slice().first() {
        if matches!(byte, b':' | b'=') {
            break;
        }
        bytes.next();
        let byte = if matches!(byte, b'\\' | b'^') {
            let prefix_len = key.len() - bytes.len() - 1;
            decoded.get_or_insert_with(|| key.as_bytes()[..prefix_len].to_vec());
            let Some(byte) = ls_color_key_escape(byte, &mut bytes) else {
                return (None, &key[key.len() - bytes.len()..]);
            };
            byte
        } else {
            byte
        };
        if let Some(suffix) = &mut decoded {
            suffix.push(byte);
        }
    }
    let (literal, tail) = key.split_at(key.len() - bytes.len());
    let suffix = decoded.map_or(Cow::Borrowed(literal.as_bytes()), Cow::Owned);
    (Some(suffix), tail)
}

fn ls_color_key_escape(prefix: u8, bytes: &mut std::slice::Iter<'_, u8>) -> Option<u8> {
    if prefix == b'^' {
        let value = match *bytes.as_slice().first()? {
            b'?' => 0x7f,
            byte @ b'@'..=b'~' => byte & 0x1f,
            _ => return None,
        };
        bytes.next();
        return Some(value);
    }

    let (radix, mut value) = match *bytes.next()? {
        digit @ b'0'..=b'7' => (8, digit - b'0'),
        b'x' | b'X' => (16, 0),
        byte => {
            return Some(match byte {
                b'a' => 0x07,
                b'b' => 0x08,
                b'e' => 0x1b,
                b'f' => 0x0c,
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                b'v' => 0x0b,
                b'?' => 0x7f,
                b'_' => b' ',
                _ => byte,
            });
        }
    };
    while let Some(digit) = bytes
        .as_slice()
        .first()
        .and_then(|&byte| char::from(byte).to_digit(radix))
    {
        value = value.wrapping_mul(radix as u8).wrapping_add(digit as u8);
        bytes.next();
    }
    Some(value)
}

pub(super) fn ls_color_entry(colors: &str) -> (&str, &str) {
    let bytes = colors.as_bytes();
    let mut index = 0;
    let equal = loop {
        match bytes.get(index) {
            Some(b'\\') => index = (index + 2).min(bytes.len()),
            Some(b':') => return (&colors[..index], &colors[index + 1..]),
            Some(b'=') => break Some(index),
            Some(_) => index += 1,
            None => break None,
        }
    };
    let Some(equal) = equal else {
        return (colors, "");
    };
    let value_start = equal + 1;
    let Some(end) = ls_color_class_value_separator(&colors[value_start..]) else {
        return (colors, "");
    };
    let (entry, rest) = colors.split_at(value_start + end);
    (entry, &rest[1..])
}

pub(super) fn ls_color_class_value_separator(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' && index + 1 < bytes.len() {
            index += 2;
        } else if bytes[index] == b':' {
            return Some(index);
        } else {
            index += 1;
        }
    }
    None
}

/// Decode GNU Readline `LS_COLORS` value escapes.
///
/// Host PTY probes (directory/suffix color listings) show class and suffix
/// values decoding the same escape set: `\a \b \e \f \n \r \t \v \\ \' \"`
/// `\?` map to single bytes, `\_` maps to a space, `\x` consumes all
/// following hex digits (value mod 256, zero digits yield NUL), `\0`-`\7`
/// consumes all following octal digits (mod 256), any other `\c` is `c`
/// itself, and a trailing lone `\` contributes nothing. GNU caret notation
/// applies too: `^@`-`^_` (either case) emit `toupper(c) & 0x1f` consuming both
/// bytes, `^?` emits DEL without consuming the `?` (it stays literal), and `^`
/// before any other byte — or at the end of the value — truncates the decoded
/// value there. Escapes decode to raw bytes, so adjacent escapes spelling
/// valid UTF-8 decode to that text (e.g. `\xC3\xA9` yields `"\u{e9}"`);
/// decoded bytes are encoded losslessly (marker scheme) so emission reproduces
/// them verbatim, including isolated `\x80`-`\xFF` bytes. The scan is a
/// single pass over the raw value bytes: a `^` byte produced by an escape
/// (e.g. `\x5e`) is emitted directly and never rescanned as a caret start,
/// while a caret operand is the next raw byte even when it is `\` (operand
/// `\` yields `0x1c`). Ordinary chars pass through as their UTF-8 bytes.
/// Literal marker chars are escaped (marker scheme) so emission reproduces
/// them verbatim like their escaped spelling.
/// This deliberately differs from the suffix-key caret parser
/// (`ls_color_key_escape`), where `^?` consumes the `?`, the operand range is
/// wider, and an invalid operand rejects the key instead of truncating.
pub(in crate::completion) fn ls_color_value_decode(value: &str) -> Cow<'_, str> {
    if !value.contains('\\') && !value.contains('^') {
        if !value.contains(crate::buffer::RAW_BYTE_MARKER) {
            return Cow::Borrowed(value);
        }
        return Cow::Owned(crate::buffer::escape_raw_marker(value));
    }
    let bytes = value.as_bytes();
    let mut decoded: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'^' {
            // GNU caret notation over the next raw byte.
            let Some(&operand) = bytes.get(index + 1) else {
                // A trailing lone caret truncates the value.
                break;
            };
            if operand == b'?' {
                // DEL is emitted but `?` stays literal for the next step.
                decoded.push(0x7f);
                index += 1;
                continue;
            }
            if matches!(operand, b'@'..=b'_' | b'a'..=b'z') {
                decoded.push(operand.to_ascii_uppercase() & 0x1f);
                index += 2;
                continue;
            }
            // Any other operand truncates the value at the caret.
            break;
        }
        if bytes[index] != b'\\' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        let Some(&next) = bytes.get(index + 1) else {
            // A trailing lone backslash contributes nothing on the host.
            break;
        };
        match next {
            b'a' => {
                decoded.push(7);
                index += 2;
            }
            b'b' => {
                decoded.push(8);
                index += 2;
            }
            b'e' => {
                decoded.push(27);
                index += 2;
            }
            b'f' => {
                decoded.push(12);
                index += 2;
            }
            b'n' => {
                decoded.push(b'\n');
                index += 2;
            }
            b'r' => {
                decoded.push(b'\r');
                index += 2;
            }
            b't' => {
                decoded.push(b'\t');
                index += 2;
            }
            b'v' => {
                decoded.push(11);
                index += 2;
            }
            b'?' => {
                decoded.push(127);
                index += 2;
            }
            b'_' => {
                decoded.push(b' ');
                index += 2;
            }
            b'x' | b'X' => {
                index += 2;
                let mut byte: u8 = 0;
                while let Some(&hex) = bytes.get(index) {
                    let Some(digit) = char::from(hex).to_digit(16) else {
                        break;
                    };
                    index += 1;
                    byte = byte.wrapping_mul(16).wrapping_add(digit as u8);
                }
                decoded.push(byte);
            }
            b'0'..=b'7' => {
                index += 1; // Step past the backslash; the loop takes the digits.
                let mut byte: u8 = 0;
                while let Some(&digit) = bytes.get(index) {
                    if !matches!(digit, b'0'..=b'7') {
                        break;
                    }
                    index += 1;
                    byte = byte.wrapping_mul(8).wrapping_add(digit - b'0');
                }
                decoded.push(byte);
            }
            _ => {
                let tail = &value[index + 1..];
                let escaped = tail.chars().next().expect("byte index follows `\\`");
                let mut buf = [0u8; 4];
                decoded.extend_from_slice(escaped.encode_utf8(&mut buf).as_bytes());
                index += 1 + escaped.len_utf8();
            }
        }
    }
    Cow::Owned(crate::buffer::bytes_lossless(&decoded))
}

fn ls_color_spec_entry_is_valid(entry: &[u8]) -> bool {
    if entry.is_empty() {
        return true;
    }
    let Some(equal) = entry.iter().position(|&byte| byte == b'=') else {
        return false;
    };
    let key = &entry[..equal];
    if key.first() == Some(&b'*') {
        return true;
    }
    key.len() == 2
}

pub(super) fn ls_color_spec_is_valid(colors: &str) -> bool {
    // Measured GNU Readline 8.3 p6 disables all coloring when any entry is
    // malformed: entries split at unescaped `:`, empty entries are tolerated,
    // and each non-empty entry needs `=` with a key that starts with `*` or
    // is exactly two bytes long.
    let bytes = colors.as_bytes();
    let mut index = 0;
    let mut start = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index = (index + 2).min(bytes.len());
            continue;
        }
        if bytes[index] == b':' {
            if !ls_color_spec_entry_is_valid(&bytes[start..index]) {
                return false;
            }
            index += 1;
            start = index;
            continue;
        }
        index += 1;
    }
    ls_color_spec_entry_is_valid(&bytes[start..])
}

pub(super) struct LsColorSuffix<'a> {
    pub(super) raw_pattern: &'a str,
    // Invalid escapes do not match filesystem paths, but annotated entries
    // retain their literal-pattern matching behavior.
    pub(super) pattern: Option<Cow<'a, [u8]>>,
    pub(super) style: String,
}

pub(in crate::completion) struct LsColorSpec<'a> {
    // Replacing a duplicate preserves last-class-entry precedence.
    class_styles: HashMap<&'a str, String>,
    // Keep source order: filesystem matching prefers the last hit, annotations
    // the first.
    suffix_styles: Vec<LsColorSuffix<'a>>,
}

impl<'a> LsColorSpec<'a> {
    // Validate and decode once per listing; the caller reuses this spec for
    // every candidate in that listing.
    pub(in crate::completion) fn parse(mut colors: &'a str) -> Option<Self> {
        if !ls_color_spec_is_valid(colors) {
            return None;
        }
        let mut class_styles = HashMap::new();
        let mut suffix_styles = Vec::new();
        while !colors.is_empty() {
            if let Some(key) = colors.strip_prefix('*') {
                let (pattern, tail) = ls_color_suffix_key(key);
                let (entry, rest) = match tail.strip_prefix('=') {
                    Some(value) => match ls_color_class_value_separator(value) {
                        Some(end) => {
                            let (entry, rest) = tail.split_at(1 + end);
                            (entry, &rest[1..])
                        }
                        None => (tail, ""),
                    },
                    None => tail.split_once(':').unwrap_or((tail, "")),
                };
                if let Some(value) = entry.strip_prefix('=') {
                    let raw_pattern = &key[..key.len() - tail.len()];
                    suffix_styles.push(LsColorSuffix {
                        raw_pattern,
                        pattern,
                        style: ls_color_value_decode(value).into_owned(),
                    });
                }
                colors = rest;
            } else {
                let (entry, rest) = ls_color_entry(colors);
                if let Some((key, value)) = entry.split_once('=') {
                    class_styles.insert(key, ls_color_value_decode(value).into_owned());
                }
                colors = rest;
            }
        }
        Some(Self {
            class_styles,
            suffix_styles,
        })
    }

    pub(super) fn class_code(&self, kind: &str) -> Option<String> {
        self.class_styles.get(kind).cloned()
    }

    pub(super) fn suffix_code(&self, path: &[u8]) -> Option<String> {
        self.suffix_styles
            .iter()
            .rev()
            .find(|entry| {
                entry
                    .pattern
                    .as_ref()
                    .is_some_and(|pattern| path.ends_with(pattern.as_ref()))
            })
            .map(|entry| entry.style.clone())
    }

    pub(super) fn suffix_styles(&self) -> &[LsColorSuffix<'a>] {
        &self.suffix_styles
    }
}
