use super::{FilenameOptions, LocaleLowercase};

pub(in crate::completion) fn filename_candidate_prefix_len(
    candidate: &[u8],
    prefix: &[u8],
    opts: &FilenameOptions,
) -> Option<usize> {
    let locale_lowercase = if opts.ignore_case && opts.utf8_locale {
        opts.lc_ctype.as_deref().and_then(LocaleLowercase::new)
    } else {
        None
    };
    completion_prefix_len_bytes(candidate, prefix, opts, locale_lowercase.as_ref())
}

pub(super) fn completion_prefix_matches_bytes(
    candidate: &[u8],
    prefix: &[u8],
    opts: &FilenameOptions,
    locale_lowercase: Option<&LocaleLowercase>,
) -> bool {
    completion_prefix_len_bytes(candidate, prefix, opts, locale_lowercase).is_some()
}

fn completion_prefix_len_bytes(
    candidate: &[u8],
    prefix: &[u8],
    opts: &FilenameOptions,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<usize> {
    if candidate.starts_with(prefix) {
        return Some(prefix.len());
    }
    if !opts.ignore_case || candidate.len() < prefix.len() {
        return None;
    }
    if let Some(locale_lowercase) = locale_lowercase {
        return completion_prefix_len_utf8(candidate, prefix, opts.map_case, |character| {
            locale_lowercase.lowercase(character)
        });
    }
    candidate
        .iter()
        .zip(prefix.iter())
        .all(|(candidate, prefix)| completion_byte_eq(*candidate, *prefix, opts.map_case))
        .then_some(prefix.len())
}

#[cfg(test)]
fn completion_prefix_matches_utf8(
    candidate: &[u8],
    prefix: &[u8],
    map_case: bool,
    lowercase: impl FnMut(char) -> char,
) -> bool {
    completion_prefix_len_utf8(candidate, prefix, map_case, lowercase).is_some()
}

fn completion_prefix_len_utf8(
    candidate: &[u8],
    prefix: &[u8],
    map_case: bool,
    mut lowercase: impl FnMut(char) -> char,
) -> Option<usize> {
    let mut offset = 0;
    while offset < prefix.len() {
        match (
            decode_utf8_scalar(candidate, offset),
            decode_utf8_scalar(prefix, offset),
        ) {
            (Some((candidate_char, candidate_width)), Some((prefix_char, _))) => {
                let candidate_char = map_completion_case_char(candidate_char, map_case);
                let prefix_char = map_completion_case_char(prefix_char, map_case);
                if lowercase(candidate_char) != lowercase(prefix_char) {
                    return None;
                }
                offset += candidate_width;
            }
            _ => {
                if !completion_byte_eq(candidate[offset], prefix[offset], map_case) {
                    return None;
                }
                offset += 1;
            }
        }
    }
    (offset == prefix.len()).then_some(offset)
}

fn decode_utf8_scalar(bytes: &[u8], offset: usize) -> Option<(char, usize)> {
    let first = *bytes.get(offset)?;
    let width = match first {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    let end = offset.checked_add(width)?;
    let scalar = std::str::from_utf8(bytes.get(offset..end)?)
        .ok()?
        .chars()
        .next()?;
    Some((scalar, width))
}

fn map_completion_case_char(character: char, map_case: bool) -> char {
    if map_case && character == '-' {
        '_'
    } else {
        character
    }
}

fn completion_byte_eq(candidate: u8, prefix: u8, map_case: bool) -> bool {
    let candidate = map_completion_case_byte(candidate, map_case);
    let prefix = map_completion_case_byte(prefix, map_case);
    completion_tolower_byte(candidate) == completion_tolower_byte(prefix)
}

fn map_completion_case_byte(byte: u8, map_case: bool) -> u8 {
    if map_case && byte == b'-' { b'_' } else { byte }
}

#[cfg(unix)]
fn completion_tolower_byte(byte: u8) -> u8 {
    let lowered = unsafe { libc::tolower(byte as libc::c_uchar as libc::c_int) };
    if (0..=u8::MAX as libc::c_int).contains(&lowered) {
        lowered as u8
    } else {
        byte
    }
}

#[cfg(not(unix))]
fn completion_tolower_byte(byte: u8) -> u8 {
    byte.to_ascii_lowercase()
}

trait GlobUnit: Copy + PartialEq {
    const ESCAPE: Self;
    const STAR: Self;
    const ANY: Self;
    const OPEN_CLASS: Self;

    fn match_class(pattern_after_open: &[Self], value: Self) -> Option<(bool, &[Self])>;
}

impl GlobUnit for char {
    const ESCAPE: Self = '\\';
    const STAR: Self = '*';
    const ANY: Self = '?';
    const OPEN_CLASS: Self = '[';

    fn match_class(pattern_after_open: &[Self], value: Self) -> Option<(bool, &[Self])> {
        match_bracket_class(pattern_after_open, value)
    }
}

impl GlobUnit for u8 {
    const ESCAPE: Self = b'\\';
    const STAR: Self = b'*';
    const ANY: Self = b'?';
    const OPEN_CLASS: Self = b'[';

    fn match_class(pattern_after_open: &[Self], value: Self) -> Option<(bool, &[Self])> {
        match_bracket_class_bytes(pattern_after_open, value)
    }
}

fn glob_match_units<T: GlobUnit>(pattern: &[T], value: &[T]) -> bool {
    // Extend only the latest `*` on a mismatch instead of branching across
    // every possible split of multiple stars.
    let (mut pattern_index, mut value_index) = (0, 0);
    let mut last_star = None;

    while value_index < value.len() {
        if pattern.get(pattern_index) == Some(&T::STAR) {
            pattern_index += 1;
            while pattern.get(pattern_index) == Some(&T::STAR) {
                pattern_index += 1;
            }
            last_star = Some((pattern_index, value_index));
            continue;
        }

        if pattern_index < pattern.len() {
            let unit = pattern[pattern_index];
            let (matches, next_pattern_index) = if unit == T::ESCAPE {
                match pattern.get(pattern_index + 1) {
                    Some(&escaped) => (escaped == value[value_index], pattern_index + 2),
                    None => (value[value_index] == T::ESCAPE, pattern_index + 1),
                }
            } else if unit == T::ANY {
                (true, pattern_index + 1)
            } else if unit == T::OPEN_CLASS {
                let after_open = &pattern[pattern_index + 1..];
                if let Some((class_matches, after_class)) =
                    T::match_class(after_open, value[value_index])
                {
                    let consumed = after_open.len() - after_class.len();
                    (class_matches, pattern_index + 1 + consumed)
                } else {
                    (value[value_index] == T::OPEN_CLASS, pattern_index + 1)
                }
            } else {
                (unit == value[value_index], pattern_index + 1)
            };
            if matches {
                pattern_index = next_pattern_index;
                value_index += 1;
                continue;
            }
        }

        if let Some((star_pattern_index, star_value_index)) = last_star
            && star_value_index < value.len()
        {
            value_index = star_value_index + 1;
            pattern_index = star_pattern_index;
            last_star = Some((star_pattern_index, value_index));
        } else {
            return false;
        }
    }

    while pattern.get(pattern_index) == Some(&T::STAR) {
        pattern_index += 1;
    }
    pattern_index == pattern.len()
}

pub(crate) fn glob_match(pattern: &str, value: &str) -> bool {
    let pattern: Vec<_> = pattern.chars().collect();
    let value: Vec<_> = value.chars().collect();
    glob_match_units(&pattern, &value)
}

#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn glob_match_bytes(pattern: &[u8], value: &[u8]) -> bool {
    glob_match_units(pattern, value)
}

pub(crate) fn glob_match_filename_bytes(pattern: &[u8], value: &[u8], utf8_locale: bool) -> bool {
    // Use character matching for valid UTF-8 patterns and names in UTF-8 locales.
    if utf8_locale
        && let (Ok(pattern), Ok(value)) = (std::str::from_utf8(pattern), std::str::from_utf8(value))
    {
        return glob_match(pattern, value);
    }
    glob_match_bytes(pattern, value)
}

#[cfg_attr(not(unix), allow(dead_code))]
fn match_bracket_class_bytes(pattern_after_open: &[u8], value: u8) -> Option<(bool, &[u8])> {
    let mut idx = 0;
    let mut negated = false;
    if matches!(pattern_after_open.first(), Some(b'!' | b'^')) {
        negated = true;
        idx += 1;
    }
    let mut matched = false;
    let mut saw_member = false;
    while idx < pattern_after_open.len() {
        let ch = pattern_after_open[idx];
        if ch == b'\\'
            && idx + 1 < pattern_after_open.len()
            && matches!(pattern_after_open[idx + 1], b'[' | b']')
        {
            saw_member = true;
            matched |= pattern_after_open[idx + 1] == value;
            idx += 2;
            continue;
        }
        if ch == b']' && saw_member {
            return Some((matched != negated, &pattern_after_open[idx + 1..]));
        }
        if ch == b'['
            && pattern_after_open.get(idx + 1) == Some(&b':')
            && let Some((class_matched, next_idx)) =
                match_posix_character_class_bytes(pattern_after_open, idx, value)
        {
            saw_member = true;
            matched |= class_matched;
            idx = next_idx;
            continue;
        }
        saw_member = true;
        if idx + 2 < pattern_after_open.len()
            && pattern_after_open[idx + 1] == b'-'
            && pattern_after_open[idx + 2] != b']'
        {
            let end = pattern_after_open[idx + 2];
            matched |= ch <= value && value <= end;
            idx += 3;
        } else {
            matched |= ch == value;
            idx += 1;
        }
    }
    None
}

fn match_posix_character_class_bytes(
    pattern: &[u8],
    idx: usize,
    value: u8,
) -> Option<(bool, usize)> {
    let mut end = idx + 2;
    while end + 1 < pattern.len() {
        if pattern[end] == b':' && pattern[end + 1] == b']' {
            let name = &pattern[idx + 2..end];
            let matched = match name {
                b"alnum" => value.is_ascii_alphanumeric(),
                b"alpha" => value.is_ascii_alphabetic(),
                b"ascii" => value.is_ascii(),
                b"blank" => matches!(value, b' ' | b'\t'),
                b"cntrl" => value.is_ascii_control(),
                b"digit" => value.is_ascii_digit(),
                b"graph" => value.is_ascii_graphic(),
                b"lower" => value.is_ascii_lowercase(),
                b"print" => value.is_ascii_graphic() || value == b' ',
                b"punct" => value.is_ascii_punctuation(),
                b"space" => matches!(value, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r'),
                b"upper" => value.is_ascii_uppercase(),
                b"xdigit" => value.is_ascii_hexdigit(),
                _ => return None,
            };
            return Some((matched, end + 2));
        }
        end += 1;
    }
    None
}

fn match_bracket_class(pattern_after_open: &[char], value: char) -> Option<(bool, &[char])> {
    let mut idx = 0;
    let mut negated = false;
    if matches!(pattern_after_open.first(), Some('!' | '^')) {
        negated = true;
        idx += 1;
    }
    let mut matched = false;
    let mut saw_member = false;
    while idx < pattern_after_open.len() {
        let ch = pattern_after_open[idx];
        if ch == '\\'
            && idx + 1 < pattern_after_open.len()
            && matches!(pattern_after_open[idx + 1], '[' | ']')
        {
            saw_member = true;
            matched |= pattern_after_open[idx + 1] == value;
            idx += 2;
            continue;
        }
        if ch == ']' && saw_member {
            return Some((matched != negated, &pattern_after_open[idx + 1..]));
        }
        if ch == '['
            && pattern_after_open.get(idx + 1) == Some(&':')
            && let Some((class_matched, next_idx)) =
                match_posix_character_class(pattern_after_open, idx, value)
        {
            saw_member = true;
            matched |= class_matched;
            idx = next_idx;
            continue;
        }
        saw_member = true;
        if idx + 2 < pattern_after_open.len()
            && pattern_after_open[idx + 1] == '-'
            && pattern_after_open[idx + 2] != ']'
        {
            let end = pattern_after_open[idx + 2];
            if ch <= value && value <= end {
                matched = true;
            }
            idx += 3;
        } else {
            if ch == value {
                matched = true;
            }
            idx += 1;
        }
    }
    None
}

fn match_posix_character_class(chars: &[char], idx: usize, value: char) -> Option<(bool, usize)> {
    let mut end = idx + 2;
    while end + 1 < chars.len() {
        if chars[end] == ':' && chars[end + 1] == ']' {
            let name = chars[idx + 2..end].iter().collect::<String>();
            let matched = match name.as_str() {
                "alnum" => value.is_alphanumeric(),
                "alpha" => value.is_alphabetic(),
                "ascii" => value.is_ascii(),
                "blank" => matches!(value, ' ' | '\t'),
                "cntrl" => value.is_control(),
                "digit" => value.is_ascii_digit(),
                "graph" => !value.is_whitespace() && !value.is_control(),
                "lower" => value.is_lowercase(),
                "print" => !value.is_control(),
                "punct" => value.is_ascii_punctuation(),
                "space" => value.is_whitespace(),
                "upper" => value.is_uppercase(),
                "xdigit" => value.is_ascii_hexdigit(),
                _ => return None,
            };
            return Some((matched, end + 2));
        }
        end += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_prefix_comparison_advances_by_candidate_byte_width() {
        let lowercase = |character: char| character.to_lowercase().next().unwrap_or(character);
        assert!(completion_prefix_matches_utf8(
            "Kelvin".as_bytes(),
            b"kzz",
            false,
            lowercase,
        ));
        assert!(completion_prefix_matches_utf8(
            "Kelvin".as_bytes(),
            b"kzze",
            false,
            lowercase,
        ));
        assert!(!completion_prefix_matches_utf8(
            "Kelvin".as_bytes(),
            b"kzzz",
            false,
            lowercase,
        ));
    }

    #[test]
    fn locale_lowercase_uses_the_owned_utf8_ctype_locale() {
        let Some(locale) = LocaleLowercase::new("C.UTF-8") else {
            return;
        };
        assert_eq!(locale.lowercase('Ä'), 'ä');
        assert!(completion_prefix_matches_utf8(
            "ÄLPHA".as_bytes(),
            "älp".as_bytes(),
            false,
            |character| locale.lowercase(character),
        ));
        if cfg!(target_os = "windows") {
            // Windows NLS mappings beyond `Ä`/`ä` are not assumed to equal
            // POSIX; `C` keeps ASCII-only fallback via `None`.
            assert!(LocaleLowercase::new("C").is_none());
            return;
        }
        assert_eq!(locale.lowercase('K'), 'k');
        assert_eq!(locale.lowercase('Σ'), 'σ');
        assert_eq!(locale.lowercase('ς'), 'ς');
        assert!(!completion_prefix_matches_utf8(
            "İndex".as_bytes(),
            b"i",
            false,
            |character| locale.lowercase(character),
        ));
        assert!(completion_prefix_matches_utf8(
            "İndex".as_bytes(),
            b"in",
            false,
            |character| locale.lowercase(character),
        ));
        assert!(!completion_prefix_matches_utf8(
            "Σigma".as_bytes(),
            "ς".as_bytes(),
            false,
            |character| locale.lowercase(character),
        ));
        assert!(completion_prefix_matches_utf8(
            "Kelvin".as_bytes(),
            b"kzz",
            false,
            |character| locale.lowercase(character),
        ));

        let Some(c_locale) = LocaleLowercase::new("C") else {
            return;
        };
        assert_eq!(c_locale.lowercase('Ä'), 'Ä');
        assert!(!completion_prefix_matches_utf8(
            "ÄLPHA".as_bytes(),
            "älp".as_bytes(),
            false,
            |character| c_locale.lowercase(character),
        ));
    }

    #[test]
    fn utf8_prefix_comparison_falls_back_to_bytewise_matching_for_invalid_units() {
        let lowercase = |character: char| character.to_lowercase().next().unwrap_or(character);
        let candidate = [0xff, b' ', b'A', b'l', b'p', b'h', b'a'];
        assert!(completion_prefix_matches_utf8(
            &candidate,
            &[0xff, b' ', b'a', b'l', b'p'],
            false,
            lowercase,
        ));
        assert!(!completion_prefix_matches_utf8(
            &candidate,
            &[0xfe, b' ', b'a', b'l', b'p'],
            false,
            lowercase,
        ));
    }

    #[test]
    fn glob_bracket_classes_match_escaped_open_and_close_delimiters() {
        assert!(glob_match(r"[\]]", "]"));
        assert!(glob_match(r"[\[]", "["));
        assert!(!glob_match(r"[\]]", "["));
        assert!(!glob_match(r"[\[]", "]"));

        assert!(glob_match_filename_bytes(b"[\\]]", b"]", false));
        assert!(glob_match_filename_bytes(b"[\\[]", b"[", false));
        assert!(glob_match_filename_bytes(b"[\\]]", b"]", true));
        assert!(glob_match_filename_bytes(b"[\\[]", b"[", true));
    }

    #[test]
    fn glob_matching_preserves_byte_and_utf8_semantics() {
        assert!(super::glob_match_filename_bytes(
            b"?clair",
            "éclair".as_bytes(),
            true,
        ));
        assert!(!super::glob_match_filename_bytes(
            b"?clair",
            "éclair".as_bytes(),
            false,
        ));
        assert!(super::glob_match_filename_bytes(
            b"pre\xff*",
            b"pre\xff-match",
            true,
        ));
        assert!(super::glob_match("a*bc*de", "aXXbcYYde"));
        assert!(super::glob_match(r"a\*b", "a*b"));
        let multi_star_pattern = "*a*a*a*a*a*a*a*a*b";
        let near_match = format!("{}c", "a".repeat(20));
        assert!(!super::glob_match(multi_star_pattern, &near_match));
        assert!(!super::glob_match_filename_bytes(
            multi_star_pattern.as_bytes(),
            near_match.as_bytes(),
            false,
        ));
    }
}
