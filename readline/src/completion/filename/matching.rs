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

pub(crate) fn glob_match(pattern: &str, value: &str) -> bool {
    glob_match_units(pattern.as_bytes(), value.as_bytes(), true)
}

pub(crate) fn glob_match_bytes(pattern: &[u8], value: &[u8]) -> bool {
    glob_match_units(pattern, value, false)
}

pub(crate) fn glob_match_filename_bytes(pattern: &[u8], value: &[u8], utf8_locale: bool) -> bool {
    // A single invalid unit switches the entire match to raw bytes.
    if utf8_locale
        && let (Ok(pattern), Ok(value)) = (std::str::from_utf8(pattern), std::str::from_utf8(value))
    {
        return glob_match(pattern, value);
    }
    glob_match_bytes(pattern, value)
}

// Glob syntax is ASCII in either mode. Only literals, ranges and the amount
// consumed by a wildcard depend on how we read the next unit.
fn split_unit(bytes: &[u8], utf8: bool) -> Option<(char, &[u8])> {
    let (&first, rest) = bytes.split_first()?;
    if !utf8 || first.is_ascii() {
        return Some((char::from(first), rest));
    }
    let (ch, width) = decode_utf8_scalar(bytes, 0)?;
    Some((ch, &bytes[width..]))
}

fn glob_match_units(mut pattern: &[u8], mut value: &[u8], utf8: bool) -> bool {
    let mut last_star = None;
    while let Some((ch, tail)) = split_unit(value, utf8) {
        if pattern.starts_with(b"*") {
            while let Some(rest) = pattern.strip_prefix(b"*") {
                pattern = rest;
            }
            if pattern.is_empty() {
                return true;
            }
            last_star = Some((pattern, value));
        }
        let matched = match pattern {
            [b'?', rest @ ..] => Some(rest),
            [b'[', rest @ ..] => {
                let (matches, after) =
                    match_bracket_class(rest, ch, utf8).unwrap_or((ch == '[', rest));
                matches.then_some(after)
            }
            _ => {
                let literal = pattern
                    .strip_prefix(b"\\")
                    .filter(|rest| !rest.is_empty())
                    .unwrap_or(pattern);
                split_unit(literal, utf8).and_then(|(unit, rest)| (unit == ch).then_some(rest))
            }
        };
        if let Some(rest) = matched {
            pattern = rest;
            value = tail;
        } else if let Some((retry, start)) = last_star {
            // Extend only the most recent star by one complete unit.
            pattern = retry;
            value = split_unit(start, utf8).unwrap().1;
            last_star = Some((pattern, value));
        } else {
            return false;
        }
    }
    pattern.iter().all(|&byte| byte == b'*')
}

fn match_bracket_class(mut pattern: &[u8], value: char, utf8: bool) -> Option<(bool, &[u8])> {
    let negated = matches!(pattern.first(), Some(b'!' | b'^'));
    if negated {
        pattern = &pattern[1..];
    }
    let mut matched = false;
    let mut saw_member = false;
    while let Some((ch, rest)) = split_unit(pattern, utf8) {
        if ch == ']' && saw_member {
            return Some((matched != negated, rest));
        }
        saw_member = true;
        if ch == '\\' && matches!(rest.first(), Some(b'[' | b']')) {
            matched |= char::from(rest[0]) == value;
            pattern = &rest[1..];
        } else if let Some(class) = pattern.strip_prefix(b"[:")
            && let Some(end) = class.windows(2).position(|pair| pair == b":]")
            && let Some(hit) = match_posix_character_class(&class[..end], value, utf8)
        {
            matched |= hit;
            pattern = &class[end + 2..];
        } else if let Some(range) = rest.strip_prefix(b"-")
            && let Some((end, after)) = split_unit(range, utf8)
            && end != ']'
        {
            matched |= (ch..=end).contains(&value);
            pattern = after;
        } else {
            matched |= ch == value;
            pattern = rest;
        }
    }
    None
}

fn match_posix_character_class(name: &[u8], value: char, utf8: bool) -> Option<bool> {
    let matched = match name {
        b"alnum" => value.is_alphanumeric(),
        b"alpha" => value.is_alphabetic(),
        b"ascii" => value.is_ascii(),
        b"blank" => matches!(value, ' ' | '\t'),
        b"cntrl" => value.is_control(),
        b"digit" => value.is_ascii_digit(),
        b"graph" => !value.is_whitespace() && !value.is_control(),
        b"lower" => value.is_lowercase(),
        b"print" => !value.is_control(),
        b"punct" => value.is_ascii_punctuation(),
        b"space" => value.is_whitespace(),
        b"upper" => value.is_uppercase(),
        b"xdigit" => value.is_ascii_hexdigit(),
        _ => return None,
    };
    Some((utf8 || value.is_ascii()) && matched)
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
        assert!(glob_match("*[α-ω][[:alpha:]]", "λxβé"));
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
