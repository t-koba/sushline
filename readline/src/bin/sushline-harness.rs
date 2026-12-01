use readline::{
    Config, Editor, History, HistoryExpansion, HistoryExpansionContext, Hooks, Prompt,
    PromptEscapes, ReadlineResult, SigintPolicy, Terminal, TerminalIo,
    expand_history_with_status_with_state,
};
use std::cell::LazyCell;
use std::ffi::OsString;
use std::process::ExitCode;
use std::{fs, path::Path};

struct HarnessApplication;

impl Hooks for HarnessApplication {
    fn command_names(&mut self) -> Vec<Vec<u8>> {
        let mut names = vec![b"echo".to_vec()];
        for dir in std::env::var_os("PATH")
            .into_iter()
            .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if is_executable_file(&path)
                    && let Some(name) = command_name_bytes(&entry.file_name())
                {
                    names.push(name);
                }
            }
        }
        names.sort();
        names.dedup();
        names
    }

    fn variable_names(&mut self) -> Vec<Vec<u8>> {
        environment_variable_names(std::env::vars_os())
    }

    fn expand_history(
        &mut self,
        context: HistoryExpansionContext<'_>,
    ) -> Result<HistoryExpansion, String> {
        expand_shell_history(context, classify_shell_bangs)
    }
}

fn expand_shell_history(
    context: HistoryExpansionContext<'_>,
    classify: impl FnOnce(&[u8]) -> Vec<Option<ShellBang>>,
) -> Result<HistoryExpansion, String> {
    let line = context.line;
    let inhibitions = LazyCell::new(|| ShellBangInhibitions::new(line, classify(line)));
    expand_history_with_status_with_state(
        line,
        context.history,
        context.histchars,
        context.policy,
        context.expansion_state,
        |idx| inhibitions.inhibits(line, idx),
    )
    .map_err(|err| err.message())
}

// The harness embeds Sushline in a shell-like prompt, so it installs the
// narrow history inhibitions Bash 5.3 uses. Bash's candidate scan suppresses
// `[!...]`, `${!...}` and `$!`. With another ordinary event on the line its
// expansion pass re-checks a bracket or indirect `!` against the output built
// so far plus one byte, so the bang stays literal there only when that byte is
// its closing delimiter. Sushline's single pass approximates those accepted
// lines here. `$!` stays inhibited at its own index.
#[derive(Clone, Copy)]
enum ShellBang {
    Plain,
    Dollar,
    Bracket(u8),
    BareColon,
    Replacement,
    Quoted,
}

enum ShellBangInhibitions {
    All,
    PerBang {
        bangs: Vec<Option<ShellBang>>,
        plain_bounds: Option<(usize, usize)>,
    },
}

impl ShellBangInhibitions {
    fn new(line: &[u8], bangs: Vec<Option<ShellBang>>) -> Self {
        let mut plain_bounds = None;
        for (at, bang) in bangs.iter().enumerate() {
            match bang {
                Some(ShellBang::Plain) if !bang_colon_scan(line, at).0 => {
                    plain_bounds = Some((plain_bounds.map_or(at, |(first, _)| first), at));
                }
                // GNU history_expand fails the whole line on a bare colon.
                Some(ShellBang::BareColon | ShellBang::Plain) => return Self::All,
                _ => {}
            }
        }
        Self::PerBang {
            bangs,
            plain_bounds,
        }
    }

    fn inhibits(&self, line: &[u8], idx: usize) -> bool {
        let Self::PerBang {
            bangs,
            plain_bounds,
        } = self
        else {
            return true;
        };
        // Bash's pre-scan consumes a bang after any backslash run. An even
        // run becomes live in the expansion pass only if another ordinary
        // event triggers it. Checking the endpoints suffices to find an
        // ordinary event more than one byte away.
        if line.get(idx) == Some(&b'!')
            && idx > 0
            && line[idx - 1] == b'\\'
            && (is_escaped(line, idx)
                || !plain_bounds
                    .is_some_and(|(first, last)| first.abs_diff(idx) > 1 || last.abs_diff(idx) > 1))
        {
            return true;
        }
        match bangs.get(idx).copied().flatten() {
            Some(
                ShellBang::Dollar
                | ShellBang::BareColon
                | ShellBang::Replacement
                | ShellBang::Quoted,
            ) => true,
            Some(ShellBang::Bracket(close)) => {
                plain_bounds.is_none() || line.get(idx + 1) == Some(&close)
            }
            Some(ShellBang::Plain) | None => false,
        }
    }
}

const NO_EXPAND: &[u8] = b" \t\n\r=;&|()<>";

/// A colon right after the event designator with no word designator leaves
/// the leading bang literal in the measured shell prompt. A `!?...?` search
/// designator ends at its closing unescaped `?`, so a colon or whitespace
/// inside the needle is not the selector. The scan stops at whitespace or a
/// quote after the event boundary so it does not reach into later words.
/// A colon followed by a non-whitespace designator or modifier token is
/// consumed and scanning continues, so a trailing bare colon after a measured
/// word designator still fails the whole line. A colon immediately preceded
/// by a backslash is never the selector, whether the run before it is odd or
/// even. An odd backslash run, or an even run not followed by a bang that
/// starts a live event, ends the selector scan; an even run followed by a
/// valid event bang reaches that event, so its trailing bare colon still
/// fails the whole line. A bang followed by a no-expand character, quote or
/// backslash is not such an event.
/// A measured substitution modifier (`s` with
/// an optional `g`/`a`/`G` prefix) consumes its old text to the matching
/// delimiter and an unterminated replacement to end of line, so a colon
/// inside the measured replacement is not the selector; after the measured
/// substitution the scan continues only on a following colon, otherwise the
/// trailing text ends the scan as expandable. A closed measured substitution
/// followed by a bare colon still fails the whole line. In the paired
/// fixture, bare `!$:` and numeric `!$:0` stay literal while plain `!$` and
/// measured alphabetic modifier starts (including `gs`, `as`, and `s`)
/// expand; this is fixture evidence only, not a general modifier grammar
/// claim. The same scan reports the measured substitution extent for bangs
/// that own the colon.
fn bang_colon_scan(line: &[u8], idx: usize) -> (bool, Option<usize>, Vec<usize>) {
    let mut substitution = None;
    let mut quote_positions = Vec::new();
    let mut cursor = idx + 1;
    if line.get(cursor) == Some(&b'?') {
        cursor += 1;
        loop {
            match line.get(cursor) {
                None => return (false, substitution, quote_positions),
                Some(&b'?') if !is_escaped(line, cursor) => {
                    cursor += 1;
                    break;
                }
                _ => cursor += 1,
            }
        }
    }
    if line.get(idx + 1) == Some(&b'$')
        && line.get(idx + 2) == Some(&b':')
        && !line.get(idx + 3).is_some_and(u8::is_ascii_alphabetic)
    {
        return (true, substitution, quote_positions);
    }
    while let Some(&byte) = line.get(cursor) {
        if byte == b'\\' {
            let mut run = cursor;
            while line.get(run) == Some(&b'\\') {
                run += 1;
            }
            let live_bang = line.get(run) == Some(&b'!')
                && line.get(run + 1).is_some_and(|next| {
                    !NO_EXPAND.contains(next) && !matches!(next, b'\'' | b'\"' | b'\\')
                });
            if (run - cursor) % 2 == 1 || !live_bang {
                return (false, substitution, quote_positions);
            }
            cursor = run;
            continue;
        }
        if byte.is_ascii_whitespace() || byte == b'\'' || byte == b'"' {
            return (false, substitution, quote_positions);
        }
        if byte == b':' {
            if line
                .get(cursor + 1)
                .is_none_or(|next| next.is_ascii_whitespace())
            {
                return (true, substitution, quote_positions);
            }
            if let Some((end, quotes)) = substitution_end(line, cursor + 1) {
                substitution = Some(end);
                quote_positions.extend(quotes);
                if line.get(end) == Some(&b':') {
                    cursor = end;
                    continue;
                }
                return (false, substitution, quote_positions);
            }
            cursor += 1;
            continue;
        }
        cursor += 1;
    }
    (false, substitution, quote_positions)
}

fn substitution_end(line: &[u8], start: usize) -> Option<(usize, Vec<usize>)> {
    let mut pos = start;
    if matches!(line.get(pos), Some(b'g' | b'a' | b'G')) && line.get(pos + 1) == Some(&b's') {
        pos += 2;
    } else if line.get(pos) == Some(&b's') {
        pos += 1;
    } else {
        return None;
    }
    let delimiter = line.get(pos).copied()?;
    let mut quote_positions = Vec::new();
    if delimiter == b'\'' {
        quote_positions.push(pos);
    }
    pos += 1;
    loop {
        match line.get(pos).copied() {
            None => return Some((pos, quote_positions)),
            Some(b'\\') => {
                pos += 1;
                if line.get(pos).is_some() {
                    pos += 1;
                }
            }
            Some(byte) if byte == delimiter => {
                if delimiter == b'\'' {
                    quote_positions.push(pos);
                }
                pos += 1;
                break;
            }
            _ => pos += 1,
        }
    }
    loop {
        match line.get(pos).copied() {
            None => return Some((pos, quote_positions)),
            Some(b'\\') => {
                pos += 1;
                if line.get(pos).is_some() {
                    pos += 1;
                }
            }
            Some(byte) if byte == delimiter => {
                if delimiter == b'\'' {
                    quote_positions.push(pos);
                }
                pos += 1;
                break;
            }
            _ => pos += 1,
        }
    }
    Some((pos, quote_positions))
}

const WORD_DELIMITERS: &[u8] = b" \t\n;&()|<>";

/// Quote state before each byte. Quotes consumed as substitution delimiters
/// are skipped, so a shell quote is not opened for the substitution syntax.
fn shell_quote_states(line: &[u8], substitution_quotes: &[usize]) -> Vec<Option<u8>> {
    let mut quote = None;
    let mut states = vec![None; line.len()];
    let mut at_word_start = true;
    for (i, byte) in line.iter().enumerate() {
        states[i] = quote;
        if substitution_quotes.contains(&i) {
            // A delimiter quote is syntax: it does not open a shell quote,
            // but it can close a real quote that was already open.
            if quote == Some(*byte) && !is_escaped(line, i) {
                quote = None;
            }
            continue;
        }
        if quote.is_none() && *byte == b'#' && at_word_start {
            break;
        }
        match quote {
            Some(open @ (b'\'' | b'"')) => {
                if *byte == open && !is_escaped(line, i) {
                    quote = None;
                }
            }
            None => {
                if (*byte == b'\'' || *byte == b'"') && !is_escaped(line, i) {
                    quote = Some(*byte);
                }
            }
            _ => unreachable!(),
        }
        at_word_start = WORD_DELIMITERS.contains(byte);
    }
    states
}

fn bang_is_candidate(line: &[u8], idx: usize, quotes: &[Option<u8>]) -> bool {
    line.get(idx) == Some(&b'!')
        && idx + 1 < line.len()
        && !(idx > 0 && line[idx - 1] == b'\\')
        && !line
            .get(idx + 1)
            .is_some_and(|next| NO_EXPAND.contains(next))
        && !(quotes[idx] == Some(b'"') && line.get(idx + 1) == Some(&b'"'))
}

/// Bangs inside a measured substitution replacement are literal replacement
/// text: each stays inhibited at its own index but is not a candidate for the
/// whole-line bare-colon failure. The extent is anchored to a bang that owns
/// the colon, using the same scan as the bare-colon check, so a literal
/// `:s/...` in ordinary text cannot swallow a later history event. A bang
/// inside a single quote stays literal at its own index, including a quote
/// opened inside a measured substitution; a quote consumed as the
/// substitution delimiter does not open shell quote state, but it closes a
/// real single quote already open before it.
fn classify_shell_bangs(line: &[u8]) -> Vec<Option<ShellBang>> {
    let preliminary = shell_quote_states(line, &[]);
    let mut substitution_quotes = Vec::new();
    for idx in 0..line.len() {
        if bang_is_candidate(line, idx, &preliminary) {
            substitution_quotes.extend(bang_colon_scan(line, idx).2);
        }
    }
    let quotes = shell_quote_states(line, &substitution_quotes);
    let mut bangs = vec![None; line.len()];
    let mut at_word_start = true;
    for (i, byte) in line.iter().enumerate() {
        let quote = quotes[i];
        if quote == Some(b'\'') {
            // A delimiter quote that closed an earlier real quote still
            // reports that earlier quote state at its own index; it is not
            // an opening quote and cannot contain a bang.
            if *byte != b'\'' && *byte == b'!' {
                bangs[i] = Some(ShellBang::Quoted);
            }
            at_word_start = false;
            continue;
        }
        if quote.is_none() && *byte == b'#' && at_word_start {
            break;
        }
        if bang_is_candidate(line, i, &quotes) {
            bangs[i] = Some(if idx_is_dollar_bang(line, i) {
                ShellBang::Dollar
            } else if let Some(close) = bracket_bang_delimiter(line, i) {
                ShellBang::Bracket(close)
            } else if line.get(i + 1) == Some(&b':')
                && line.get(i + 2).is_none_or(|next| b" \t\n\r".contains(next))
            {
                ShellBang::BareColon
            } else {
                ShellBang::Plain
            });
        }
        at_word_start = WORD_DELIMITERS.contains(byte);
    }
    let candidates: Vec<usize> = bangs
        .iter()
        .enumerate()
        .filter_map(|(at, bang)| match bang {
            Some(ShellBang::Replacement | ShellBang::Quoted) => None,
            Some(_) => Some(at),
            None => None,
        })
        .collect();
    let mut covered_until = 0;
    for at in candidates {
        if at < covered_until {
            continue;
        }
        if let Some(end) = bang_colon_scan(line, at).1 {
            for bang in bangs.iter_mut().take(end).skip(at + 1) {
                if bang.is_some() {
                    *bang = Some(ShellBang::Replacement);
                }
            }
            covered_until = covered_until.max(end);
        }
    }
    bangs
}

fn idx_is_dollar_bang(line: &[u8], idx: usize) -> bool {
    idx > 1 && line[idx - 1] == b'$' && line[idx] == b'!'
}

fn bracket_bang_delimiter(line: &[u8], idx: usize) -> Option<u8> {
    if idx > 0 && line[idx - 1] == b'[' && line[idx + 1..].contains(&b']') {
        Some(b']')
    } else if idx > 1
        && line[idx - 1] == b'{'
        && line[idx - 2] == b'$'
        && line[idx + 1..].contains(&b'}')
    {
        Some(b'}')
    } else {
        None
    }
}

fn is_escaped(line: &[u8], idx: usize) -> bool {
    let mut start = idx;
    while start > 0 && line[start - 1] == b'\\' {
        start -= 1;
    }
    (idx - start) % 2 == 1
}

fn command_name_bytes(name: &std::ffi::OsStr) -> Option<Vec<u8>> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(name.as_bytes().to_vec())
    }
    #[cfg(not(unix))]
    {
        name.to_str().map(|name| name.as_bytes().to_vec())
    }
}

fn environment_variable_names(
    variables: impl Iterator<Item = (OsString, OsString)>,
) -> Vec<Vec<u8>> {
    let mut names = variables
        .filter_map(|(name, _)| name.into_string().ok().map(String::into_bytes))
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    names
}

fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Writes the current history projection before a status marker, so a PTY
/// caller can read a complete file as soon as it observes the marker.
fn write_history_projection<T: TerminalIo>(line: &Editor<T>) -> bool {
    if let Some(path) = std::env::var_os("SUSHLINE_HISTORY_OUT")
        && let Err(err) = line.history().write_file(Path::new(&path))
    {
        eprintln!("SUSHLINE_HISTORY_OUT_ERROR:{err:?}");
        return false;
    }
    true
}

fn main() -> ExitCode {
    let prompt = std::env::var("SUSHLINE_PROMPT").unwrap_or_default();
    let mut history = History::new();
    if let Ok(lines) = std::env::var("SUSHLINE_HISTORY") {
        for entry in lines.split('\n').filter(|entry| !entry.is_empty()) {
            history.push(entry);
        }
    }
    // The harness models a shell prompt after history initialization; raw
    // pushes preserve their measured cursor, so position this fixture at end.
    history.reset_cursor();

    let mut hooks = HarnessApplication;
    let mut terminal = Terminal::new();
    if std::env::var("SUSHLINE_RERAISE_SIGINT_DEFAULT").as_deref() == Ok("false") {
        terminal.set_reraise_sigint_default(false);
    }
    let mut line = Editor::new(Config::default(), terminal, history);
    if std::env::var("SUSHLINE_SIGINT_POLICY").as_deref() == Ok("interrupted") {
        line.set_sigint_policy(SigintPolicy::Interrupted);
    }
    if let Ok(inputrc) = std::env::var("SUSHLINE_INPUTRC")
        && let Err(err) = line.load_inputrc_str(&inputrc)
    {
        eprintln!("SUSHLINE_INPUTRC_ERROR:{err:?}");
        return ExitCode::from(1);
    }
    if let Some(path) = std::env::var_os("SUSHLINE_INPUTRC_FILE")
        && let Err(err) = line.load_inputrc_file(Path::new(&path))
    {
        eprintln!("SUSHLINE_INPUTRC_FILE_ERROR:{err:?}");
        return ExitCode::from(1);
    }
    // Oracle fixtures apply bind API lines after history is seeded, matching
    // `bind 'set ...'` run by the shell before its readline prompt.
    for setting in std::env::var("SUSHLINE_BIND_LINES")
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
    {
        if let Err(err) = line.bind_api().apply_line(setting) {
            eprintln!("SUSHLINE_BIND_ERROR:{err:?}");
            return ExitCode::from(1);
        }
    }

    let reads = std::env::var("SUSHLINE_READS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1)
        .max(1);
    let continue_on_interrupt = std::env::var_os("SUSHLINE_CONTINUE_ON_INTERRUPT").is_some();
    // Opt in to a distinct readiness marker for each read. A redisplay repeats
    // the current prompt, so a shared prompt cannot frame batched PTY input.
    let numbered_prompts = std::env::var_os("SUSHLINE_NUMBERED_PROMPTS").is_some();
    let shell_escapes = std::env::var_os("SUSHLINE_PROMPT_SHELL_ESCAPES").is_some();
    if let Ok(prelude) = std::env::var("SUSHLINE_PRELUDE") {
        print!("{prelude}");
        let _ = std::io::Write::flush(&mut std::io::stdout());
    }
    for read_idx in 1..=reads {
        let read_prompt = if numbered_prompts {
            format!("{prompt}{read_idx}:")
        } else {
            prompt.clone()
        };
        // The prompt is drawn as it is given; a caller that wants the
        // shell's spelling of it asks for it.
        let read_prompt = if shell_escapes {
            Prompt::with_escapes(read_prompt, PromptEscapes::Shell)
        } else {
            Prompt::new(read_prompt)
        };
        match line.read_line(read_prompt, &mut hooks) {
            Ok(ReadlineResult::Line(bytes)) => {
                if !write_history_projection(&line) {
                    return ExitCode::from(1);
                }
                if reads == 1 {
                    println!("SUSHLINE_ACCEPTED:{}", String::from_utf8_lossy(&bytes));
                } else {
                    println!(
                        "SUSHLINE_ACCEPTED_{read_idx}:{}",
                        String::from_utf8_lossy(&bytes)
                    );
                }
                if std::env::var_os("SUSHLINE_ACCEPTED_HEX").is_some() {
                    const HEX: &[u8; 16] = b"0123456789abcdef";
                    let mut hex = String::with_capacity(bytes.len() * 2);
                    for byte in bytes {
                        hex.push(HEX[(byte >> 4) as usize] as char);
                        hex.push(HEX[(byte & 0x0f) as usize] as char);
                    }
                    println!("SUSHLINE_ACCEPTED_HEX:{hex}");
                }
            }
            Ok(ReadlineResult::Interrupted) => {
                if !write_history_projection(&line) {
                    return ExitCode::from(1);
                }
                println!("SUSHLINE_INTERRUPTED");
                if !continue_on_interrupt {
                    return ExitCode::from(130);
                }
            }
            Ok(ReadlineResult::Eof) => {
                println!("SUSHLINE_EOF");
                return ExitCode::SUCCESS;
            }
            Err(err) => {
                eprintln!("SUSHLINE_ERROR:{err:?}");
                return ExitCode::from(1);
            }
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::{OsString, environment_variable_names};
    use super::{classify_shell_bangs, expand_shell_history};
    use readline::{History, HistoryChars, HistoryExpansionContext, HistoryExpansionPolicy};
    use std::cell::Cell;

    #[test]
    fn classifies_shell_bangs_only_once_and_only_when_needed() {
        let mut history = History::new();
        history.push("cmd");
        let plain = b"cmd ".repeat(128);
        let marked = b"!! ".repeat(128);
        for (line, passes) in [(&marked, 1), (&plain, 0)] {
            let classifications = Cell::new(0);
            let result = expand_shell_history(
                HistoryExpansionContext {
                    line,
                    history: &history,
                    histchars: HistoryChars::parse("!^#"),
                    policy: &HistoryExpansionPolicy::default(),
                    expansion_state: &mut Default::default(),
                },
                |line| {
                    classifications.set(classifications.get() + 1);
                    classify_shell_bangs(line)
                },
            )
            .unwrap();
            assert_eq!(result.line, plain);
            assert_eq!(classifications.get(), passes);
        }
    }

    #[cfg(unix)]
    #[test]
    fn command_names_preserve_non_utf8_bytes() {
        use std::os::unix::ffi::OsStringExt;

        let name = OsString::from_vec(b"cmd-\xff".to_vec());
        assert_eq!(super::command_name_bytes(&name), Some(b"cmd-\xff".to_vec()));
    }

    #[cfg(unix)]
    #[test]
    fn invalid_environment_values_do_not_hide_names() {
        use std::os::unix::ffi::OsStringExt;

        let variables = [
            (
                OsString::from("SUSHLINE_VALID_NAME"),
                OsString::from_vec(vec![0xff]),
            ),
            (
                OsString::from_vec(vec![0xfe]),
                OsString::from("valid value"),
            ),
        ]
        .into_iter();
        assert_eq!(
            environment_variable_names(variables),
            vec![b"SUSHLINE_VALID_NAME".to_vec()]
        );
    }
}
