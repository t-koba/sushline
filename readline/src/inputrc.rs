use crate::config::{Config, InputrcPath};
use crate::keymap::{
    EditCommand, KeyBinding, KeyMap, KeyMapName, KeySequence, canonical_bind_function_name,
    is_bindable_function_name_with_registers,
};
use crate::variables::Variables;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
/// InputrcError.
pub struct InputrcError {
    /// Line.
    pub line: usize,
    /// Message.
    pub message: String,
}

/// A non-fatal inputrc problem that GNU Readline reports while parsing.
///
/// GNU Readline prints these diagnostics and keeps reading the file, so a
/// typo in one `set` directive does not discard the rest of the inputrc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputrcDiagnostic {
    /// File the directive came from, when the inputrc was read from disk.
    pub path: Option<PathBuf>,
    /// Line number in that file.
    pub line: usize,
    /// Variable or directive name as written in the inputrc line.
    pub variable: String,
    /// Message text, like GNU Readline's diagnostic.
    pub message: String,
    /// True when `message` is the whole text after `line <n>:`, without a
    /// `variable:` prefix, as for GNU's unmatched conditional diagnostics.
    pub directive_message: bool,
}

struct ParseContext<'a> {
    config: &'a Config,
    keymap: &'a mut KeyMap,
    variables: &'a mut Variables,
    binding_map: &'a mut KeyMapName,
    // GNU Readline keeps conditional state for the whole inputrc load, so an
    // include pushes its conditionals onto the same stack as its parent.
    active_stack: Vec<bool>,
    condition_stack: Vec<bool>,
}

impl InputrcError {
    fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

#[derive(Debug)]
/// InputrcParser.
pub struct InputrcParser {
    readline_version: String,
}

impl Default for InputrcParser {
    fn default() -> Self {
        Self::new()
    }
}

fn io_error_reason(error: &std::io::Error) -> String {
    let message = error.to_string();
    match message.rfind(" (os error ") {
        Some(index) if message.ends_with(')') => message[..index].to_string(),
        _ => message,
    }
}

impl InputrcParser {
    /// New.
    pub fn new() -> Self {
        Self {
            readline_version: "8.3".to_string(),
        }
    }

    /// Parse str.
    pub fn parse_str(
        &self,
        source: &str,
        config: &Config,
        keymap: &mut KeyMap,
        variables: &mut Variables,
    ) -> Result<Vec<InputrcDiagnostic>, InputrcError> {
        let mut binding_map = keymap.current_builtin();
        let mut ctx = ParseContext {
            config,
            keymap,
            variables,
            binding_map: &mut binding_map,
            active_stack: vec![true],
            condition_stack: Vec::new(),
        };
        let mut diagnostics = Vec::new();
        self.parse_bytes_inner(source.as_bytes(), &mut ctx, 0, None, &mut diagnostics)?;
        Ok(diagnostics)
    }

    /// Parse bytes.
    ///
    /// Byte-tolerant entry for inputrc content that may contain non-UTF-8
    /// bytes. Blank lines and `#` comments are detected before UTF-8 decoding
    /// so valid lines survive invalid bytes elsewhere. `\\nnn`/`\\xHH`
    /// escapes remain the portable form; the measured raw-byte path accepts a
    /// bare `0xFF` inside a double-quoted binding key. Complete UTF-8
    /// binding keys and command/macro values survive invalid trailing bytes.
    /// Pinned binding-value cases ignore raw `0x80`, `0xFE` or `0xFF` between
    /// `beginning-` and `of-line` and preserve each byte between `he` and
    /// `llo` in a double-quoted macro.
    /// Other invalid-byte forms are not established by those fixtures.
    #[cfg(test)]
    pub fn parse_bytes(
        &self,
        source: &[u8],
        config: &Config,
        keymap: &mut KeyMap,
        variables: &mut Variables,
    ) -> Result<Vec<InputrcDiagnostic>, InputrcError> {
        let mut binding_map = keymap.current_builtin();
        let mut ctx = ParseContext {
            config,
            keymap,
            variables,
            binding_map: &mut binding_map,
            active_stack: vec![true],
            condition_stack: Vec::new(),
        };
        let mut diagnostics = Vec::new();
        self.parse_bytes_inner(source, &mut ctx, 0, None, &mut diagnostics)?;
        Ok(diagnostics)
    }

    /// Parse file.
    pub fn parse_file(
        &self,
        path: &Path,
        config: &Config,
        keymap: &mut KeyMap,
        variables: &mut Variables,
    ) -> Result<Vec<InputrcDiagnostic>, InputrcError> {
        let initial = keymap.current_builtin();
        let (diagnostics, _) =
            self.parse_file_with_initial_binding_map(path, config, keymap, variables, &initial)?;
        Ok(diagnostics)
    }

    /// Parse file with an explicit initial binding map.
    ///
    /// `initial` seeds the starting binding map; in-file `set keymap`
    /// directives still switch maps exactly as in [`Self::parse_file`].
    /// The returned map is the file's final selected binding map, so a
    /// `bind -f` caller can keep later phases of the same invocation on
    /// that map.
    pub fn parse_file_with_initial_binding_map(
        &self,
        path: &Path,
        config: &Config,
        keymap: &mut KeyMap,
        variables: &mut Variables,
        initial: &KeyMapName,
    ) -> Result<(Vec<InputrcDiagnostic>, KeyMapName), InputrcError> {
        let bytes = fs::read(path).map_err(|e| {
            InputrcError::new(
                0,
                format!("{}: cannot read: {}", path.display(), io_error_reason(&e)),
            )
        })?;
        let mut binding_map = initial.clone();
        let mut ctx = ParseContext {
            config,
            keymap,
            variables,
            binding_map: &mut binding_map,
            active_stack: vec![true],
            condition_stack: Vec::new(),
        };
        let mut diagnostics = Vec::new();
        self.parse_bytes_inner(&bytes, &mut ctx, 0, Some(path), &mut diagnostics)?;
        Ok((diagnostics, binding_map))
    }

    fn parse_bytes_inner(
        &self,
        source: &[u8],
        ctx: &mut ParseContext<'_>,
        include_depth: usize,
        path: Option<&Path>,
        diagnostics: &mut Vec<InputrcDiagnostic>,
    ) -> Result<(), InputrcError> {
        if include_depth > ctx.config.inputrc_max_include_depth {
            return Err(InputrcError::new(0, "inputrc include depth exceeded"));
        }

        for (idx, raw_bytes) in split_inputrc_lines(source).enumerate() {
            let line_no = idx + 1;
            // Byte-level fast path: blank lines and `#` comments survive
            // even when the rest of the line is not valid UTF-8.
            let trimmed_bytes = raw_bytes.trim_ascii();
            if trimmed_bytes.is_empty() || trimmed_bytes.starts_with(b"#") {
                continue;
            }
            let normalized;
            let decoded = match std::str::from_utf8(raw_bytes) {
                Ok(decoded) => decoded,
                Err(_) => {
                    // This fast path runs before directive dispatch, so it
                    // must respect the active conditional itself. A raw byte
                    // inside a double-quoted key binds as that byte (measured
                    // for `0xFF`); value normalization below is separate.
                    if *ctx.active_stack.last().unwrap_or(&true)
                        && try_bind_raw_quoted_key(trimmed_bytes, ctx)
                    {
                        continue;
                    }
                    // GNU accepts a complete binding value and ignores trailing
                    // text. Only binding values take the measured raw-byte path;
                    // directives and invalid keys retain their existing handling.
                    let Some((colon, prefix_end)) = binding_value_prefix_bounds(trimmed_bytes)
                    else {
                        continue;
                    };
                    let prefix = &trimmed_bytes[..prefix_end];
                    if let Ok(decoded) = std::str::from_utf8(prefix) {
                        decoded
                    } else {
                        let Some(value) = normalize_raw_binding_value(prefix, colon) else {
                            continue;
                        };
                        normalized = value;
                        &normalized
                    }
                }
            };
            let line = decoded.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            // A CRLF line ending leaves its CR as the include filename's
            // final byte, measured on the pinned host. Directive names split
            // on whitespace other than CR, so `$else\r` and `$endif\r` keep
            // the CR that GNU reports in their unknown-directive diagnostics.
            if let Some(rest) = decoded.trim_start().strip_prefix('$') {
                let mut parts = rest.split(|c: char| c.is_whitespace() && c != '\r');
                match parts.next() {
                    Some(name) if name.eq_ignore_ascii_case("if") => {
                        // Keep the separation before a variable operator and its raw RHS.
                        let raw_cond = &rest.trim_start()["if".len()..];
                        let cond = trim_condition_spaces_tabs(raw_cond);
                        let matched = match eval_condition_detailed(
                            cond,
                            ctx.config,
                            ctx.keymap,
                            ctx.variables,
                            ctx.binding_map,
                            self.readline_version.as_str(),
                            std::env::var("TERM").ok().as_deref(),
                        ) {
                            Ok(matched) => matched,
                            Err(message) => {
                                diagnostics.push(InputrcDiagnostic {
                                    path: path.map(Path::to_path_buf),
                                    line: line_no,
                                    variable: String::new(),
                                    message,
                                    directive_message: true,
                                });
                                false
                            }
                        };
                        let parent = *ctx.active_stack.last().unwrap_or(&true);
                        ctx.condition_stack.push(matched);
                        ctx.active_stack.push(parent && matched);
                    }
                    Some(name) if name.eq_ignore_ascii_case("else") => {
                        let Some(prev) = ctx.condition_stack.last_mut() else {
                            diagnostics.push(InputrcDiagnostic {
                                path: path.map(Path::to_path_buf),
                                line: line_no,
                                variable: String::new(),
                                message: "$else found without matching $if".to_string(),
                                directive_message: true,
                            });
                            continue;
                        };
                        let parent = ctx.active_stack[ctx.active_stack.len() - 2];
                        *prev = !*prev;
                        if let Some(active) = ctx.active_stack.last_mut() {
                            *active = parent && *prev;
                        }
                    }
                    Some(name) if name.eq_ignore_ascii_case("endif") => {
                        if ctx.condition_stack.pop().is_some() {
                            ctx.active_stack.pop();
                        } else {
                            diagnostics.push(InputrcDiagnostic {
                                path: path.map(Path::to_path_buf),
                                line: line_no,
                                variable: String::new(),
                                message: "$endif without matching $if".to_string(),
                                directive_message: true,
                            });
                        }
                    }
                    Some(name) if name.eq_ignore_ascii_case("include") => {
                        if *ctx.active_stack.last().unwrap_or(&true) {
                            let path = rest.trim_start()["include".len()..].trim_start();
                            let Some(path) = expand_include_path(path) else {
                                continue;
                            };
                            let Ok(included) = fs::read(&path) else {
                                continue;
                            };
                            self.parse_bytes_inner(
                                &included,
                                ctx,
                                include_depth + 1,
                                Some(&path),
                                diagnostics,
                            )?;
                        }
                    }
                    Some(name) => {
                        diagnostics.push(InputrcDiagnostic {
                            path: path.map(Path::to_path_buf),
                            line: line_no,
                            variable: name.to_string(),
                            message: "unknown parser directive".to_string(),
                            directive_message: false,
                        });
                    }
                    None => {}
                }
                continue;
            }

            if !*ctx.active_stack.last().unwrap_or(&true) {
                continue;
            }

            if let Some((name, value)) = split_set_line(line) {
                if let Some(message) = apply_variable(ctx.keymap, ctx.variables, name, value) {
                    diagnostics.push(InputrcDiagnostic {
                        path: path.map(Path::to_path_buf),
                        line: line_no,
                        variable: name.to_string(),
                        message,
                        directive_message: false,
                    });
                }
                if name.eq_ignore_ascii_case("keymap")
                    && let Some(map) = KeyMapName::parse(value)
                {
                    *ctx.binding_map = map.canonical();
                } else if name.eq_ignore_ascii_case("editing-mode") {
                    *ctx.binding_map = ctx.keymap.current_builtin();
                }
                continue;
            }

            if let Err(message) =
                parse_binding_line_in_map(line, ctx.keymap, ctx.binding_map, ctx.variables)
            {
                diagnostics.push(InputrcDiagnostic {
                    path: path.map(Path::to_path_buf),
                    line: line_no,
                    variable: String::new(),
                    message,
                    directive_message: true,
                });
            }
        }

        Ok(())
    }
}

fn trim_condition_spaces_tabs(condition: &str) -> &str {
    condition.trim_matches(|c| c == ' ' || c == '\t')
}

fn trim_start_spaces_tabs(condition: &str) -> &str {
    condition.trim_start_matches([' ', '\t'])
}

fn split_inputrc_lines(source: &[u8]) -> impl Iterator<Item = &[u8]> {
    // Split only on LF, retaining other bytes including a final bare CR for
    // binding parsing. Drop the trailing empty piece after a final LF; empty
    // input has no lines.
    let mut parts: Vec<&[u8]> = source.split(|byte| *byte == b'\n').collect();
    if !source.is_empty()
        && source.ends_with(b"\n")
        && parts.last().is_some_and(|last| last.is_empty())
    {
        parts.pop();
    }
    if source.is_empty() {
        parts.clear();
    }
    parts.into_iter()
}

/// Bind a double-quoted key containing raw non-UTF-8 bytes.
///
/// Normalize non-UTF-8 bytes in a bare double-quoted key to octal escapes and
/// reuse the regular binding parser for command and macro semantics. Keys
/// containing backslash syntax stay on the old skip path.
fn try_bind_raw_quoted_key(line: &[u8], ctx: &mut ParseContext<'_>) -> bool {
    let Some((colon, prefix_end)) = binding_value_prefix_bounds(line) else {
        return false;
    };
    let key = line[..colon].trim_ascii();
    if key.len() < 2 || !key.starts_with(b"\"") || !key.ends_with(b"\"") {
        return false;
    }
    if quoted_value_end(key) != Some(key.len()) {
        return false;
    }
    let inner = &key[1..key.len() - 1];
    if std::str::from_utf8(inner).is_ok() || inner.contains(&b'\\') {
        return false;
    }
    let Ok(value) = std::str::from_utf8(&line[colon..prefix_end]) else {
        return false;
    };

    let mut normalized = String::with_capacity(key.len() + value.len());
    normalized.push('"');
    for byte in inner {
        if byte.is_ascii() {
            normalized.push(*byte as char);
        } else {
            normalized.push('\\');
            normalized.push((b'0' + (byte >> 6)) as char);
            normalized.push((b'0' + ((byte >> 3) & 0x07)) as char);
            normalized.push((b'0' + (byte & 0x07)) as char);
        }
    }
    normalized.push('"');
    normalized.push_str(value);
    parse_binding_line_in_map(&normalized, ctx.keymap, ctx.binding_map, ctx.variables).is_ok()
}

fn binding_value_prefix_bounds(line: &[u8]) -> Option<(usize, usize)> {
    let trimmed = line.trim_ascii();
    if trimmed.starts_with(b"$")
        || (trimmed.len() > 3
            && trimmed[..3].eq_ignore_ascii_case(b"set")
            && trimmed[3].is_ascii_whitespace())
    {
        return None;
    }

    let mut quote = None;
    let mut escaped = false;
    let mut colon = None;
    for (index, byte) in line.iter().copied().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            continue;
        }
        match byte {
            b'"' | b'\'' if quote == Some(byte) => quote = None,
            b'"' | b'\'' if quote.is_none() => quote = Some(byte),
            b'#' if quote.is_none() && (index == 0 || line[index - 1].is_ascii_whitespace()) => {
                return None;
            }
            b':' if quote.is_none() => colon = Some(index),
            _ => {}
        }
        if colon.is_some() {
            break;
        }
    }
    let colon = colon?;
    let after_colon = &line[colon + 1..];
    let leading = after_colon
        .iter()
        .take_while(|byte| byte.is_ascii_whitespace())
        .count();
    let command_start = colon + 1 + leading;
    let value = &line[command_start..];
    if matches!(value.first(), Some(b'"' | b'\'')) {
        return Some((colon, command_start + quoted_value_end(value)?));
    }
    let command_len = value
        .iter()
        .position(|byte| byte.is_ascii_whitespace())
        .unwrap_or(value.len());
    if command_len == 0 {
        return None;
    }
    Some((colon, command_start + command_len))
}

// Keep measured raw 0x80/0xFE/0xFF out of function-name lookup, but retain each in a
// double-quoted macro via the existing octal decoder. Do not decode invalid
// keys, single-quoted values, or other invalid bytes through this path.
fn normalize_raw_binding_value(prefix: &[u8], colon: usize) -> Option<String> {
    std::str::from_utf8(&prefix[..=colon]).ok()?;
    let value = &prefix[colon + 1..];
    let trimmed = value.trim_ascii();
    if trimmed.starts_with(b"'") {
        return None;
    }
    let quoted = trimmed.starts_with(b"\"");
    let mut normalized = prefix[..=colon].to_vec();
    for chunk in value.utf8_chunks() {
        // Continuation bytes in valid sequences are not raw invalid bytes.
        normalized.extend_from_slice(chunk.valid().as_bytes());
        for byte in chunk.invalid() {
            if !matches!(*byte, 0x80 | 0xfe | 0xff) {
                return None;
            }
            if quoted {
                normalized.extend_from_slice(match *byte {
                    0x80 => b"\\200",
                    0xfe => b"\\376",
                    _ => b"\\377",
                });
            }
        }
    }
    String::from_utf8(normalized).ok()
}

fn quoted_value_end(value: &[u8]) -> Option<usize> {
    let quote = value
        .first()
        .copied()
        .filter(|quote| matches!(quote, b'"' | b'\''))?;
    let mut escaped = false;
    for (offset, byte) in value.iter().copied().enumerate().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            continue;
        }
        if byte == quote {
            return Some(offset + 1);
        }
    }
    None
}

/// Parse binding line in map.
///
/// GNU `rl_parse_and_bind` (Readline 8.3 `bind.c`) grammar: space/tab and
/// `:` terminate the key token, unquoted keys decode through the gleaned
/// byte with `control-`/`c-`/`ctrl-` and `meta`/`m-` modifiers, unknown or
/// empty functions unbind, `:=` is an equivalency no-op, and every
/// malformed line reports GNU's diagnostic without stopping the file.
pub fn parse_binding_line_in_map(
    line: &str,
    keymap: &mut KeyMap,
    map: &KeyMapName,
    variables: &Variables,
) -> Result<(), String> {
    // Skip leading space/tab. The caller already handles blank, comment,
    // `$` and `set` lines.
    let bytes = line.as_bytes();
    let mut start = 0;
    while start < bytes.len() && (bytes[start] == b' ' || bytes[start] == b'\t') {
        start += 1;
    }
    let line_nb = &line[start..];
    if line_nb.is_empty() {
        return Ok(());
    }
    let nb = line_nb.as_bytes();

    // Quoted key: escape-aware scan for the closing `"`.
    let quoted = nb[0] == b'"';
    let quote_end = if quoted {
        Some(
            quoted_value_end(nb)
                .ok_or_else(|| format!("{line_nb}: no closing `\"' in key binding"))?,
        )
    } else {
        None
    };

    // Separator scan from after the quoted key, or from the line start.
    let scan_start = quote_end.unwrap_or(0);
    let mut sep = scan_start;
    while sep < nb.len() && nb[sep] != b':' && nb[sep] != b' ' && nb[sep] != b'\t' {
        sep += 1;
    }
    if sep == 0 {
        return Err(format!(
            "`{line_nb}': invalid key binding: missing key sequence"
        ));
    }
    let key_token = &line_nb[..sep];

    let meta_prefix =
        variable_is_on(variables, "force-meta-prefix") || variable_is_on(variables, "convert-meta");
    let seq = if quoted {
        let end = quote_end.expect("quoted key has a closing quote");
        let quoted_prefix = &line_nb[..end];
        KeySequence::parse_with_meta(quoted_prefix, meta_prefix)?
    } else {
        decode_unquoted_key(key_token, meta_prefix)?
    };
    // No separator: the key token runs to end of line.
    if sep >= nb.len() {
        return Err(format!("{key_token}: no key sequence terminator"));
    }

    // The separator is a single ':' or whitespace run; '=' right after a
    // ':' separator is GNU's equivalency marker. CR is not whitespace
    // here, so a CRLF function name keeps its CR and unbinds like GNU.
    let equiv = nb[sep] == b':' && nb.get(sep + 1) == Some(&b'=');
    let mut vstart = sep + 1 + usize::from(equiv);
    while vstart < nb.len() && (nb[vstart] == b' ' || nb[vstart] == b'\t') {
        vstart += 1;
    }
    let value_str = &line_nb[vstart..];

    // GNU diagnoses an unterminated macro before binding anything (even
    // before the equivalency no-op and the empty-keyseq no-op).
    if let Some(quote) = value_str
        .as_bytes()
        .first()
        .copied()
        .filter(|q| *q == b'"' || *q == b'\'')
    {
        let end = quoted_value_end(value_str.as_bytes())
            .ok_or_else(|| format!("`{value_str}': missing closing quote for macro"))?;
        if seq.bytes().is_empty() || equiv {
            return Ok(());
        }
        let token_end = value_str[end..]
            .find([' ', '\t'])
            .map(|offset| offset + end)
            .unwrap_or(value_str.len());
        let token = &value_str[..token_end];
        let macro_bytes = if token.as_bytes().last() == Some(&quote) {
            decode_inputrc_bytes(token, meta_prefix)?
        } else {
            // Junk follows the closing quote without intervening
            // whitespace (`"echo hi"junk` binds `echo hi"junk`); the CR of
            // a CRLF macro travels the same path, preserving the measured
            // `TRUE"\r` bytes.
            let inner_raw = &value_str[1..token_end];
            let wrapped = format!("\"{inner_raw}\"");
            KeySequence::parse_with_meta(&wrapped, meta_prefix)?
                .bytes()
                .to_vec()
        };
        // Preserve the measured double-quoted CRLF and final-bare-CR
        // construction when the normal token path trimmed the CR.
        let mut macro_bytes = macro_bytes;
        if value_str.starts_with('"') && token.as_bytes().last() == Some(&quote) && {
            let trimmed = value_str.trim_end();
            trimmed.len() < value_str.len()
                && value_str.as_bytes().get(trimmed.len()) == Some(&b'\r')
                && quoted_value_end(trimmed.as_bytes()) == Some(trimmed.len())
                && !macro_bytes.ends_with(b"\"\r")
        } {
            macro_bytes.extend_from_slice(b"\"\r");
        }
        keymap.bind_user(map, seq, KeyBinding::Macro(macro_bytes));
        return Ok(());
    }

    if seq.bytes().is_empty() {
        return Ok(());
    }

    if equiv {
        return Ok(());
    }

    // Function token: first token on space/tab, keeping a trailing CR so
    // CRLF names stay unknown like GNU.
    let command_raw = value_str.split([' ', '\t']).next().unwrap_or("");
    let vi_registers = variables.is_on("sushline-vi-registers");
    let command_canon =
        canonical_bind_function_name(command_raw, vi_registers).unwrap_or(command_raw);
    if let Some(command) = EditCommand::parse(command_canon) {
        keymap.bind_user(map, seq, KeyBinding::Command(command));
        return Ok(());
    }
    if is_bindable_function_name_with_registers(command_canon, vi_registers) {
        keymap.bind_user(
            map,
            seq,
            KeyBinding::NamedCommand(command_canon.to_string()),
        );
        return Ok(());
    }
    keymap.unbind_key(map, &seq);
    Ok(())
}

fn decode_unquoted_key(token: &str, meta_prefix: bool) -> Result<KeySequence, String> {
    let lower = token.to_ascii_lowercase();
    let has_ctrl = lower.contains("control-") || lower.contains("c-") || lower.contains("ctrl-");
    let has_meta = lower.contains("meta") || lower.contains("m-");
    if token.contains('-') && !has_ctrl && !has_meta {
        return Err(format!("{token}: unknown key modifier"));
    }
    let kname = token.rsplit('-').next().unwrap_or(token);
    let mut key: u8 = if kname.is_empty() {
        0x00
    } else {
        match kname.to_ascii_lowercase().as_str() {
            "del" => 0x7f,
            "esc" | "escape" => 0x1b,
            "lfd" | "newline" => 0x0a,
            "ret" | "return" => 0x0d,
            "rubout" => 0x7f,
            "spc" | "space" => 0x20,
            "tab" => 0x09,
            _ => kname.as_bytes()[0],
        }
    };
    if has_ctrl {
        key = key.to_ascii_uppercase() & 0x1f;
    }
    if has_meta {
        if meta_prefix {
            return Ok(KeySequence::new(vec![0x1b, key]));
        }
        key |= 0x80;
    }
    Ok(KeySequence::new(vec![key]))
}

fn variable_is_on(variables: &Variables, name: &str) -> bool {
    variables.is_on(name)
}

/// Apply variable.
/// Apply a `set` directive.
///
/// Returns GNU Readline's diagnostic when the directive names an unknown
/// variable or an invalid value for a variable that GNU validates; the
/// directive is then ignored like GNU ignores it.
pub fn apply_variable(
    keymap: &mut KeyMap,
    variables: &mut Variables,
    name: &str,
    value: &str,
) -> Option<String> {
    let canonical_name = name.to_ascii_lowercase();
    if !is_known_set_variable(&canonical_name) {
        return Some("unknown variable name".to_string());
    }
    if let Some(message) = invalid_set_value(&canonical_name, value) {
        return Some(message);
    }
    let normalized = normalize_variable_value(&canonical_name, value)?;
    let byte_value = normalize_variable_value_bytes(&canonical_name, value);
    if canonical_name == "editing-mode" {
        keymap.set_current(match normalized.as_str() {
            "vi" => KeyMapName::ViInsert,
            _ => KeyMapName::EmacsStandard,
        });
        // GNU derives the keymap variable from the editing mode.
        variables.insert(
            "keymap".to_string(),
            match normalized.as_str() {
                "vi" => "vi-insert".to_string(),
                _ => "emacs".to_string(),
            },
        );
    } else if canonical_name == "keymap" && KeyMapName::parse(&normalized).is_none() {
        return None;
    }
    variables.insert(canonical_name.clone(), normalized);
    if let Some(bytes) = byte_value {
        variables.insert_bytes(canonical_name, bytes);
    }
    None
}

/// True when GNU Readline 8.3 accepts the variable in a `set` directive.
fn is_known_set_variable(name: &str) -> bool {
    READLINE_BOOLEAN_VARIABLES.contains(&name) || SET_VARIABLE_NAMES.contains(&name)
}

/// GNU Readline's diagnostic for a value that its variable rejects.
///
/// GNU validates the value of `bell-style`, `comment-begin`, `editing-mode`,
/// and `keymap`; the other variables accept any value.
fn invalid_set_value(name: &str, value: &str) -> Option<String> {
    let value = unquote_set_value(value);
    let normalized = value.to_ascii_lowercase();
    let invalid = match name {
        "bell-style" => !matches!(
            normalized.as_str(),
            "" | "none" | "visible" | "audible" | "on" | "off"
        ),
        "comment-begin" => value.is_empty(),
        "editing-mode" => canonical_editing_mode(value).is_none(),
        "keymap" => KeyMapName::parse(value).is_none(),
        _ => false,
    };
    invalid.then(|| format!("could not set value to `{value}'"))
}

/// The `set` value GNU Readline reads for numeric and validated variables.
///
/// GNU removes surrounding double quotes before validating, storing, and
/// reporting `bell-style`, `comment-begin`, `editing-mode`, and `keymap`.
/// Numeric settings use their own finite token scan below. Single quotes and
/// other value families are not canonicalized by this path.
fn unquote_set_value(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}

/// The `editing-mode` value GNU Readline derives from an inputrc value.
///
/// GNU accepts any value that starts with `vi` or `emacs`, selects the mode
/// that prefix names, and reports the mode it selected.
fn canonical_editing_mode(value: &str) -> Option<&'static str> {
    let normalized = value.to_ascii_lowercase();
    if normalized.starts_with("vi") {
        Some("vi")
    } else if normalized.starts_with("emacs") {
        Some("emacs")
    } else {
        None
    }
}

#[cfg(test)]
fn eval_condition(
    cond: &str,
    config: &Config,
    keymap: &KeyMap,
    variables: &Variables,
    binding_map: &KeyMapName,
    readline_version: &str,
    terminal_name: Option<&str>,
) -> bool {
    eval_condition_detailed(
        cond,
        config,
        keymap,
        variables,
        binding_map,
        readline_version,
        terminal_name,
    )
    .unwrap_or(false)
}

fn eval_condition_detailed(
    cond: &str,
    config: &Config,
    keymap: &KeyMap,
    variables: &Variables,
    binding_map: &KeyMapName,
    readline_version: &str,
    terminal_name: Option<&str>,
) -> Result<bool, String> {
    if cond.eq_ignore_ascii_case(&config.application_name) {
        return Ok(true);
    }
    if cond
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("mode="))
    {
        let remainder = &cond[5..];
        let token = remainder.split([' ', '\t']).next().unwrap_or("");
        let matched = match keymap.current_builtin() {
            KeyMapName::ViCommand | KeyMapName::ViInsert => token.eq_ignore_ascii_case("vi"),
            KeyMapName::EmacsStandard | KeyMapName::EmacsMeta | KeyMapName::EmacsCtlx => {
                token.eq_ignore_ascii_case("emacs")
            }
            _ => false,
        };
        return Ok(matched);
    }
    if cond
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("term="))
    {
        let arg = &cond[5..];
        let matched = terminal_name.is_some_and(|value| {
            let base = value.split_once('-').map_or(value, |(base, _)| base);
            value.eq_ignore_ascii_case(arg) || base.eq_ignore_ascii_case(arg)
        });
        return Ok(matched);
    }
    let (name_end, remainder) = match split_condition_name(cond) {
        Some((name_end, remainder)) => (name_end, remainder),
        None => (cond.len(), ""),
    };
    let name = &cond[..name_end];
    if name.eq_ignore_ascii_case("version") {
        return eval_version_condition(remainder, readline_version);
    }
    eval_variable_condition(cond, keymap, variables, binding_map)
}

fn split_condition_name(cond: &str) -> Option<(usize, &str)> {
    let index = cond.find([' ', '\t', '<', '>', '=', '!'])?;
    Some((index, &cond[index..]))
}

fn eval_version_condition(remainder: &str, readline_version: &str) -> Result<bool, String> {
    let rest = trim_start_spaces_tabs(remainder);
    if rest.is_empty() {
        return Err("comparison operator expected, found `end-of-line'".to_string());
    }
    let op = if rest.starts_with("<=") {
        "<="
    } else if rest.starts_with(">=") {
        ">="
    } else if rest.starts_with("==") {
        "=="
    } else if rest.starts_with("!=") {
        "!="
    } else if rest.starts_with('<') {
        "<"
    } else if rest.starts_with('>') {
        ">"
    } else if rest.starts_with('=') {
        "="
    } else {
        return Err(format!("comparison operator expected, found `{rest}'"));
    };
    let arg = trim_start_spaces_tabs(&rest[op.len()..]);
    if arg.is_empty() || !arg.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return Err(format!("numeric argument expected, found `{arg}'"));
    }
    let major_len = arg.bytes().take_while(u8::is_ascii_digit).count();
    let major: u64 = arg[..major_len].parse().unwrap_or(0);
    let mut leftover = &arg[major_len..];
    let minor: u64;
    if leftover.starts_with('.') {
        let after = &leftover[1..];
        if after.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            let minor_len = after.bytes().take_while(u8::is_ascii_digit).count();
            minor = after[..minor_len].parse().unwrap_or(0);
            leftover = &after[minor_len..];
        } else if after.chars().all(|c| c == ' ' || c == '\t') {
            minor = 0;
            leftover = after;
        } else {
            return Err(format!("numeric argument expected, found `{arg}'"));
        }
    } else {
        minor = 0;
    }
    if leftover.chars().any(|c| c != ' ' && c != '\t') {
        return Err(format!("trailing garbage on line: `{leftover}'"));
    }
    let (want_major, want_minor) = parse_two_component_version(readline_version);
    let ordering = (want_major, want_minor).cmp(&(major, minor));
    Ok(comparison_matches(ordering, op))
}

fn parse_two_component_version(value: &str) -> (u64, u64) {
    let mut parts = value.split('.');
    let major = parts
        .next()
        .and_then(|part| part.parse::<u64>().ok())
        .unwrap_or(0);
    let minor = parts
        .next()
        .and_then(|part| part.parse::<u64>().ok())
        .unwrap_or(0);
    (major, minor)
}

fn eval_variable_condition(
    cond: &str,
    keymap: &KeyMap,
    variables: &Variables,
    binding_map: &KeyMapName,
) -> Result<bool, String> {
    let name_end = cond.find([' ', '\t']).unwrap_or(cond.len());
    let name = &cond[..name_end];
    let remainder = &cond[name_end..];
    let lower = name.to_ascii_lowercase();
    if !is_known_set_variable(&lower) {
        return Ok(false);
    }
    let rest = trim_start_spaces_tabs(remainder);
    if rest.is_empty() {
        return Err("equality comparison operator expected, found `end-of-line'".to_string());
    }
    let (op, after) = if let Some(after) = rest.strip_prefix("==") {
        ("==", after)
    } else if let Some(after) = rest.strip_prefix("!=") {
        ("!=", after)
    } else if let Some(after) = rest.strip_prefix('=') {
        ("=", after)
    } else {
        return Err(format!(
            "equality comparison operator expected, found `{rest}'"
        ));
    };
    let arg = trim_start_spaces_tabs(after);
    if arg.is_empty() {
        return Err("argument expected, found `'".to_string());
    }
    let token = arg.split([' ', '\t']).next().unwrap_or("");
    let value = match lower.as_str() {
        "editing-mode" => Some(match keymap.current_builtin() {
            KeyMapName::ViCommand | KeyMapName::ViInsert => "vi",
            _ => "emacs",
        }),
        "keymap" => Some(match binding_map {
            KeyMapName::EmacsStandard | KeyMapName::Emacs => "emacs",
            KeyMapName::ViCommand | KeyMapName::Vi => "vi",
            map => map.as_str(),
        }),
        _ => variables.get(&lower).map(String::as_str),
    };
    Ok(value.is_some_and(|value| {
        let matched = value.eq_ignore_ascii_case(token);
        if op == "!=" { !matched } else { matched }
    }))
}

fn comparison_matches(ordering: std::cmp::Ordering, op: &str) -> bool {
    match op {
        "<" => ordering.is_lt(),
        "<=" => !ordering.is_gt(),
        ">" => ordering.is_gt(),
        ">=" => !ordering.is_lt(),
        "=" | "==" => ordering.is_eq(),
        "!=" => !ordering.is_eq(),
        _ => false,
    }
}

fn expand_include_path(path: &str) -> Option<PathBuf> {
    expand_include_path_with_home(
        path,
        crate::home::env_home().as_deref(),
        crate::home::passwd_home_dir,
    )
}

fn expand_include_path_with_home(
    path: &str,
    home: Option<&std::ffi::OsStr>,
    lookup_home: impl FnOnce(Option<&[u8]>) -> Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = crate::home::resolve(home, None, lookup_home).map(PathBuf::from) {
            if home.as_os_str().is_empty() {
                return Some(Path::new("/").join(rest));
            }
            return Some(home.join(rest));
        }
        return Some(PathBuf::from(path));
    }
    if let Some(rest) = path.strip_prefix('~') {
        let (user, suffix) = rest.split_once('/').unwrap_or((rest, ""));
        if !user.is_empty()
            && let Some(home) =
                crate::home::resolve(home, Some(user.as_bytes()), lookup_home).map(PathBuf::from)
        {
            if home.as_os_str().is_empty() {
                return None;
            }
            return Some(if suffix.is_empty() {
                home
            } else {
                home.join(suffix)
            });
        }
    }
    Some(PathBuf::from(path))
}

fn is_quoted(value: &str) -> bool {
    quoted_value_end(value.as_bytes()) == Some(value.len())
}

fn is_double_quoted(value: &str) -> bool {
    value.starts_with('"') && is_quoted(value)
}

fn is_single_quoted(value: &str) -> bool {
    value.starts_with('\'') && is_quoted(value)
}

/// Split a `set` line into its variable name and value.
///
/// Shared by the inputrc file parser and [`crate::bind::BindApi::apply_line`],
/// so a direct `bind` operand accepts the same `set` grammar as a file line:
/// GNU routes both through `rl_parse_and_bind`. The first three bytes spell
/// `set` case-insensitively, followed by the end of the line or whitespace;
/// the name is the first whitespace-separated token after that and the value
/// is the remainder trimmed like file lines (see [`trim_set_value`]). A bare
/// `set` yields an empty name, which [`apply_variable`] reports as an unknown
/// variable name, matching GNU. Returns `None` when the line is not a `set`
/// directive. Leading whitespace is tolerated; both call sites pass a line
/// with it already removed.
pub(crate) fn split_set_line(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    let after = line
        .get(..3)
        .filter(|prefix| prefix.eq_ignore_ascii_case("set"))
        .and_then(|_| line.get(3..))
        .filter(|after| after.is_empty() || after.starts_with(char::is_whitespace))?;
    let rest = after.trim_start_matches(char::is_whitespace);
    let mut parts = rest.splitn(2, char::is_whitespace);
    let name = parts.next().unwrap_or("");
    let value = trim_set_value(name, parts.next().unwrap_or(""));
    Some((name, value))
}

fn trim_set_value<'a>(name: &str, value: &'a str) -> &'a str {
    // The pinned 8.3-p6 matrix keeps CR in boolean values and bell-style's enum.
    let preserve_cr = READLINE_BOOLEAN_VARIABLES
        .iter()
        .any(|variable| name.eq_ignore_ascii_case(variable))
        || name.eq_ignore_ascii_case("bell-style");
    value.trim_matches(|c: char| c.is_whitespace() && !(c == '\r' && preserve_cr))
}

fn normalize_variable_value(name: &str, value: &str) -> Option<String> {
    let value = trim_set_value(name, value);
    if matches!(
        name,
        "completion-display-width"
            | "completion-prefix-display-length"
            | "completion-query-items"
            | "history-size"
            | "keyseq-timeout"
    ) {
        // The finite Bash 5.3/Readline 8.3 matrix in inputrc/tests.rs matches
        // a signed decimal prefix, saturation to i64, then conversion to i32.
        // In particular, +/-40-digit overflow becomes -1/0 before the
        // setting-specific clamps. This is not a general C numeric grammar
        // or cross-architecture compatibility claim. The measured scan drops
        // one leading double quote, skips ASCII whitespace, and stops at the
        // first non-digit after an optional sign; single quotes are not read.
        let value = value.strip_prefix('"').unwrap_or(value);
        let padding = value.bytes().take_while(u8::is_ascii_whitespace).count();
        let value = &value[padding..];
        let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
        let digits = unsigned.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return Some("0".to_string());
        }
        let sign = value.len() - unsigned.len();
        let mut number = value[..sign + digits].parse::<i64>().unwrap_or_else(|_| {
            if value.starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            }
        }) as i32;
        if name == "history-size" {
            number = number.max(-1);
        }
        if matches!(
            name,
            "completion-prefix-display-length" | "completion-query-items" | "keyseq-timeout"
        ) {
            number = number.max(0);
        }
        return Some(number.to_string());
    }
    if name == "editing-mode" {
        return canonical_editing_mode(unquote_set_value(value)).map(str::to_string);
    }
    if name == "keymap" {
        let unquoted = unquote_set_value(value);
        if let Some(map) = KeyMapName::parse(unquoted) {
            return Some(map.variable_name().to_string());
        }
        return Some(unquoted.to_ascii_lowercase());
    }
    if matches!(
        name,
        "active-region-start-color"
            | "active-region-end-color"
            | "emacs-mode-string"
            | "vi-cmd-mode-string"
            | "vi-ins-mode-string"
    ) {
        return Some(if is_quoted(value) {
            decode_inputrc_string(value, true).unwrap_or_else(|_| value.to_string())
        } else {
            value.to_string()
        });
    }
    if name == "comment-begin" {
        return Some(if is_double_quoted(value) {
            value[1..value.len() - 1].to_string()
        } else {
            value.to_string()
        });
    }
    if name == "isearch-terminators" {
        return Some(if is_quoted(value) {
            decode_inputrc_string(value, false).unwrap_or_else(|_| value.to_string())
        } else {
            value.to_string()
        });
    }
    if name == "bell-style" {
        // GNU Readline 8.3's sv_bell_style selects audible for an empty
        // value and canonicalizes `on` and `off` to `audible` and `none`.
        return match unquote_set_value(value).to_ascii_lowercase().as_str() {
            "" | "on" => Some("audible".to_string()),
            "off" => Some("none".to_string()),
            other => Some(other.to_string()),
        };
    }
    if !READLINE_BOOLEAN_VARIABLES.contains(&name) {
        return None;
    }
    if value.is_empty() || value.eq_ignore_ascii_case("on") || value == "1" {
        Some("on".to_string())
    } else {
        Some("off".to_string())
    }
}

fn normalize_variable_value_bytes(name: &str, value: &str) -> Option<Vec<u8>> {
    if matches!(
        name,
        "active-region-start-color"
            | "active-region-end-color"
            | "isearch-terminators"
            | "emacs-mode-string"
            | "vi-cmd-mode-string"
            | "vi-ins-mode-string"
    ) {
        return Some(if is_quoted(value) {
            let preserve_single_quotes = name != "isearch-terminators";
            decode_inputrc_value_bytes(value, preserve_single_quotes).ok()?
        } else {
            value.as_bytes().to_vec()
        });
    }
    normalize_variable_value(name, value).map(String::into_bytes)
}

/// Decode an inputrc string value, optionally retaining single quotes.
///
/// GNU's color and mode-string variables keep the single quotes in the
/// stored value but decode escapes inside them; `isearch-terminators` drops
/// either kind of surrounding quote. No broader quoting grammar is claimed.
fn decode_inputrc_value_bytes(
    value: &str,
    preserve_single_quotes: bool,
) -> Result<Vec<u8>, String> {
    let decoded = decode_inputrc_bytes(value, true)?;
    if preserve_single_quotes && is_single_quoted(value) {
        let mut bytes = Vec::with_capacity(decoded.len() + 2);
        bytes.push(b'\'');
        bytes.extend_from_slice(&decoded);
        bytes.push(b'\'');
        Ok(bytes)
    } else {
        Ok(decoded)
    }
}

fn decode_inputrc_string(value: &str, preserve_single_quotes: bool) -> Result<String, String> {
    if !is_quoted(value) {
        return Err("expected quoted string".to_string());
    }
    let bytes = decode_inputrc_value_bytes(value, preserve_single_quotes)?;
    String::from_utf8(bytes).map_err(|_| "decoded string is not valid utf-8".to_string())
}

fn decode_inputrc_bytes(value: &str, meta_prefix: bool) -> Result<Vec<u8>, String> {
    let quote = value
        .as_bytes()
        .first()
        .copied()
        .filter(|quote| matches!(quote, b'"' | b'\''))
        .ok_or_else(|| "expected quoted string".to_string())? as char;
    let inner = value
        .strip_prefix(quote)
        .and_then(|value| value.strip_suffix(quote))
        .ok_or_else(|| "expected quoted string".to_string())?;
    let keyseq = KeySequence::parse_with_meta(&format!("\"{inner}\""), meta_prefix)?;
    Ok(keyseq.bytes().to_vec())
}

/// Non-boolean variables GNU Readline 8.3 accepts in a `set` directive,
/// plus Sushline's own string variables.
const SET_VARIABLE_NAMES: &[&str] = &[
    "active-region-end-color",
    "active-region-start-color",
    "bell-style",
    "comment-begin",
    "completion-display-width",
    "completion-prefix-display-length",
    "completion-query-items",
    "editing-mode",
    "emacs-mode-string",
    "history-size",
    "isearch-terminators",
    "keymap",
    "keyseq-timeout",
    "vi-cmd-mode-string",
    "vi-ins-mode-string",
];

const READLINE_BOOLEAN_VARIABLES: &[&str] = &[
    "bind-tty-special-chars",
    "blink-matching-paren",
    "byte-oriented",
    "colored-completion-prefix",
    "colored-stats",
    "completion-ignore-case",
    "completion-map-case",
    "convert-meta",
    "disable-completion",
    "echo-control-characters",
    "enable-active-region",
    "enable-bracketed-paste",
    "enable-keypad",
    "enable-meta-key",
    "expand-tilde",
    "force-meta-prefix",
    "history-preserve-point",
    "horizontal-scroll-mode",
    "input-meta",
    "mark-directories",
    "mark-modified-lines",
    "mark-symlinked-directories",
    "match-hidden-files",
    "menu-complete-display-prefix",
    "meta-flag",
    "output-meta",
    "page-completions",
    "prefer-visible-bell",
    "print-completions-horizontally",
    "revert-all-at-newline",
    "search-ignore-case",
    "show-all-if-ambiguous",
    "show-all-if-unmodified",
    "show-mode-in-prompt",
    "skip-completed-text",
    "sushline-vi-registers",
    "visible-stats",
];

#[cfg(test)]
mod tests;

pub(crate) fn discover_inputrc_path() -> Option<PathBuf> {
    let inputrc = std::env::var_os("INPUTRC");
    let home = crate::home::env_home();
    let xdg_config_home = std::env::var_os("XDG_CONFIG_HOME");
    discover_inputrc_path_from_env(
        inputrc.as_deref(),
        home.as_deref(),
        xdg_config_home.as_deref(),
        Path::new("/etc/inputrc"),
    )
}

pub(crate) fn inputrc_path_for_reload(inputrc_path: &InputrcPath) -> Option<PathBuf> {
    match inputrc_path {
        InputrcPath::Disabled => None,
        InputrcPath::Path(path) => Some(path.clone()),
        InputrcPath::Discover => discover_inputrc_path(),
    }
}

/// Whether `path` is a regular file that can be opened for reading.
///
/// Metadata is checked first so a non-regular file (a directory, or a FIFO
/// that would block on open) is rejected without opening it.
fn readable_file(path: &Path) -> bool {
    fs::metadata(path)
        .map(|metadata| metadata.is_file())
        .unwrap_or(false)
        && fs::File::open(path).is_ok()
}

/// GNU's init-file lookup order: `INPUTRC` when non-empty, then a readable
/// `~/.inputrc`, the XDG location, and `/etc/inputrc`. When discovery selects
/// no file, built-in defaults remain in effect; explicitly selected paths are
/// still loaded and report errors normally.
///
/// The XDG step is `$XDG_CONFIG_HOME/readline/inputrc`; an unset, empty or
/// relative `XDG_CONFIG_HOME` selects `~/.config/readline/inputrc`, as the XDG
/// Base Directory Specification requires ignoring relative values. Each
/// earlier file is skipped when it cannot be read, not only when it is absent.
fn discover_inputrc_path_from_env(
    inputrc: Option<&OsStr>,
    home: Option<&OsStr>,
    xdg_config_home: Option<&OsStr>,
    system_inputrc: &Path,
) -> Option<PathBuf> {
    if let Some(path) = inputrc.filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let home_dir = home
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let user_inputrc = home_dir.join(".inputrc");
    if readable_file(&user_inputrc) {
        return Some(user_inputrc);
    }
    let xdg_dir =
        match xdg_config_home.filter(|path| !path.is_empty() && Path::new(*path).is_absolute()) {
            Some(path) => PathBuf::from(path),
            None => home_dir.join(".config"),
        };
    let xdg_inputrc = xdg_dir.join("readline").join("inputrc");
    if readable_file(&xdg_inputrc) {
        return Some(xdg_inputrc);
    }
    match fs::metadata(system_inputrc) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        _ => Some(system_inputrc.to_path_buf()),
    }
}
