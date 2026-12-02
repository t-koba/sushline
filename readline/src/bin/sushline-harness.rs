use readline::{
    CompletionCandidate, CompletionOptions, CompletionRequest, CompletionResponse, Config, Editor,
    History, HistoryExpansion, HistoryExpansionContext, Hooks, Prompt, PromptEscapes,
    ReadlineResult, SigintPolicy, Terminal, TerminalIo, expand_history_with_status_with_state,
};
use std::cell::LazyCell;
use std::ffi::OsString;
use std::process::ExitCode;
use std::{fs, path::Path};

struct HarnessApplication;

impl Hooks for HarnessApplication {
    fn complete(&mut self, _request: CompletionRequest) -> Option<CompletionResponse> {
        // The export oracle supplies newline-separated raw filename candidates.
        let candidates = std::env::var_os("SUSHLINE_FILENAME_COMPLETIONS")?;
        Some(CompletionResponse {
            candidates: candidates
                .as_encoded_bytes()
                .split(|&byte| byte == b'\n')
                .map(|replacement| CompletionCandidate {
                    replacement: replacement.to_vec(),
                    display: None,
                })
                .collect(),
            options: CompletionOptions {
                filenames: true,
                ..Default::default()
            },
        })
    }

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
    classify: impl FnOnce(&[u8]) -> ShellBangInhibitions,
) -> Result<HistoryExpansion, String> {
    let line = context.line;
    let inhibitions = LazyCell::new(|| classify(line));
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
    fn new(bangs: Vec<Option<ShellBang>>, scans: &BangScans<'_>) -> Self {
        let mut plain_bounds = None;
        for (at, bang) in bangs.iter().enumerate() {
            match bang {
                Some(ShellBang::Plain) if !scans.for_bang(at).bare_colon => {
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

#[derive(Clone, Copy, Default)]
struct ColonScan {
    bare_colon: bool,
    // Zero means no substitution or no single-quote delimiter, respectively.
    substitution_end: usize,
    first_quote: usize,
}

/// Index the measured colon scan from right to left so bangs that reach the
/// same suffix reuse its result. Search and substitution delimiters jump to
/// the next unescaped occurrence instead of revisiting their bodies.
struct BangScans<'a> {
    line: &'a [u8],
    next_same: Vec<usize>, // line.len() is the end-of-line sentinel
    suffixes: Vec<ColonScan>,
    last_bracket: usize,
    last_brace: usize,
}

impl<'a> BangScans<'a> {
    fn new(line: &'a [u8]) -> Self {
        let len = line.len();
        let mut scans = Self {
            line,
            next_same: vec![len; len + 1],
            suffixes: vec![ColonScan::default(); len + 1],
            last_bracket: 0,
            last_brace: 0,
        };
        let mut last = [len; 256];
        let mut escaped = false;
        for (idx, &byte) in line.iter().enumerate() {
            #[cfg(test)]
            tests::count_suffix_work();
            match byte {
                b']' => scans.last_bracket = idx,
                b'}' => scans.last_brace = idx,
                _ => {}
            }
            // Backslash always escapes in a substitution body, even if
            // backslash itself was chosen as the delimiter.
            if !escaped && byte != b'\\' {
                let prev = &mut last[usize::from(byte)];
                if *prev != len {
                    scans.next_same[*prev] = idx;
                }
                *prev = idx;
            }
            escaped = !escaped && byte == b'\\';
        }

        let mut run_end = len;
        for (idx, &byte) in line.iter().enumerate().rev() {
            #[cfg(test)]
            tests::count_suffix_work();
            if byte != b'\\' {
                run_end = idx;
            }
            scans.suffixes[idx] = match byte {
                b'\\' => {
                    // Only an even run followed by a live bang can reach
                    // another colon; an escaped colon is never a selector.
                    let live_bang = line.get(run_end) == Some(&b'!')
                        && line.get(run_end + 1).is_some_and(|next| {
                            !NO_EXPAND.contains(next) && !matches!(next, b'\'' | b'"' | b'\\')
                        });
                    if (run_end - idx).is_multiple_of(2) && live_bang {
                        scans.suffixes[run_end]
                    } else {
                        ColonScan::default()
                    }
                }
                b'\'' | b'"' => ColonScan::default(),
                byte if byte.is_ascii_whitespace() => ColonScan::default(),
                b':' if line.get(idx + 1).is_none_or(u8::is_ascii_whitespace) => ColonScan {
                    bare_colon: true,
                    ..ColonScan::default()
                },
                b':' => {
                    if let Some(delimiter) = substitution_delimiter(line, idx + 1) {
                        let (_, _, end) = scans.substitution_extent(delimiter);
                        let mut tail = scans.after_substitution(end);
                        // Keep the last substitution reached through a
                        // following colon, not just the first one.
                        tail.substitution_end = tail.substitution_end.max(end);
                        if line[delimiter] == b'\'' {
                            tail.first_quote = delimiter;
                        }
                        tail
                    } else {
                        scans.suffixes[idx + 1]
                    }
                }
                _ => scans.suffixes[idx + 1],
            };
        }
        scans
    }

    fn for_bang(&self, idx: usize) -> ColonScan {
        #[cfg(test)]
        tests::count_suffix_work();
        let cursor = idx + 1;
        match self.line.get(cursor) {
            // A search needle can contain colons and whitespace.
            Some(b'?') => self.suffixes[(self.next_same[cursor] + 1).min(self.line.len())],
            // The measured !$: and !$:0 stay literal, unlike !$:s/old/new/.
            Some(b'$')
                if self.line.get(cursor + 1) == Some(&b':')
                    && !self
                        .line
                        .get(cursor + 2)
                        .is_some_and(u8::is_ascii_alphabetic) =>
            {
                ColonScan {
                    bare_colon: true,
                    ..ColonScan::default()
                }
            }
            _ => self.suffixes[cursor],
        }
    }

    /// Closing delimiters (or EOF), and the first byte beyond the substitution.
    fn substitution_extent(&self, delimiter: usize) -> (usize, usize, usize) {
        let old_end = self.next_same[delimiter];
        let new_end = self.next_same[old_end];
        (old_end, new_end, (new_end + 1).min(self.line.len()))
    }

    fn after_substitution(&self, end: usize) -> ColonScan {
        if self.line.get(end) == Some(&b':') {
            self.suffixes[end]
        } else {
            ColonScan::default()
        }
    }

    fn bracket_delimiter(&self, idx: usize) -> Option<u8> {
        if idx > 0 && self.line[idx - 1] == b'[' && idx < self.last_bracket {
            Some(b']')
        } else if idx > 1 && self.line[idx - 2..idx] == *b"${" && idx < self.last_brace {
            Some(b'}')
        } else {
            None
        }
    }

    fn substitution_quotes(&self, preliminary: &[Option<u8>]) -> Vec<bool> {
        let len = self.line.len();
        let mut starts = vec![false; len];
        let mut quotes = vec![false; len];
        for idx in 0..len {
            if bang_is_candidate(self.line, idx, preliminary) {
                let first = self.for_bang(idx).first_quote;
                if first != 0 {
                    starts[first] = true;
                }
            }
            // All starts are reached from earlier indices, so each quote
            // chain node is processed once even when several bangs reach it.
            if starts[idx] {
                #[cfg(test)]
                tests::count_suffix_work();
                let (old_end, new_end, end) = self.substitution_extent(idx);
                for mark in [idx, old_end, new_end].into_iter().filter(|&at| at < len) {
                    quotes[mark] = true;
                }
                let next = self.after_substitution(end).first_quote;
                if next != 0 {
                    starts[next] = true;
                }
            }
        }
        quotes
    }
}

fn substitution_delimiter(line: &[u8], start: usize) -> Option<usize> {
    let pos = if matches!(line.get(start), Some(b'g' | b'a' | b'G'))
        && line.get(start + 1) == Some(&b's')
    {
        start + 2
    } else if line.get(start) == Some(&b's') {
        start + 1
    } else {
        return None;
    };
    (pos < line.len()).then_some(pos)
}

const WORD_DELIMITERS: &[u8] = b" \t\n;&()|<>";

/// Quote state before each byte. Quotes consumed as substitution delimiters
/// are skipped, so a shell quote is not opened for the substitution syntax.
fn shell_quote_states(line: &[u8], substitution_quotes: &[bool]) -> Vec<Option<u8>> {
    let mut quote = None;
    let mut states = vec![None; line.len()];
    let mut at_word_start = true;
    for (i, byte) in line.iter().enumerate() {
        states[i] = quote;
        if substitution_quotes.get(i) == Some(&true) {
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
fn classify_shell_bangs(line: &[u8]) -> ShellBangInhibitions {
    let scans = BangScans::new(line);
    let preliminary = shell_quote_states(line, &[]);
    let quotes = shell_quote_states(line, &scans.substitution_quotes(&preliminary));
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
            } else if let Some(close) = scans.bracket_delimiter(i) {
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
    let mut covered_until = 0;
    for at in 0..bangs.len() {
        // Dollar bangs are inhibited at their own index and cannot own a
        // substitution span that would suppress later events.
        if at < covered_until
            || matches!(
                bangs[at],
                None | Some(ShellBang::Dollar | ShellBang::Quoted)
            )
        {
            continue;
        }
        let end = scans.for_bang(at).substitution_end;
        if end != 0 {
            for bang in &mut bangs[at + 1..end] {
                if bang.is_some() {
                    *bang = Some(ShellBang::Replacement);
                }
            }
            covered_until = end;
        }
    }
    ShellBangInhibitions::new(bangs, &scans)
}

fn idx_is_dollar_bang(line: &[u8], idx: usize) -> bool {
    idx > 1 && line[idx - 1] == b'$' && line[idx] == b'!'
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

    std::thread_local! {
        static SUFFIX_WORK: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn count_suffix_work() {
        SUFFIX_WORK.set(SUFFIX_WORK.get() + 1);
    }

    #[test]
    fn shell_bang_suffix_work_scales_linearly() {
        let mut history = History::new();
        history.push("x matched");
        // Work units: indexed bytes in each construction pass, bang queries,
        // and visited substitution quote-chain nodes (none in this fixture).
        // Inhibited dollar bangs are classified but do not query substitution ownership.
        for repeats in [128, 256, 512] {
            let expected = 7 * repeats + 2;
            let mut line = vec![b'x'];
            line.extend(b"$!x".repeat(repeats));
            SUFFIX_WORK.set(0);
            let result = expand_shell_history(
                HistoryExpansionContext {
                    line: &line,
                    history: &history,
                    histchars: HistoryChars::parse("!^#"),
                    policy: &HistoryExpansionPolicy::default(),
                    expansion_state: &mut Default::default(),
                },
                classify_shell_bangs,
            )
            .unwrap();
            assert_eq!(result.line, line);
            let work = SUFFIX_WORK.get();
            println!("{repeats} repetitions: {work} suffix work units");
            assert_eq!(work, expected);
        }
    }

    #[test]
    fn classifies_shell_bangs_only_once_and_only_when_needed() {
        let mut history = History::new();
        history.push("cmd");
        let plain = b"cmd ".repeat(128);
        let marked = b"!! ".repeat(128);
        for (line, expected, passes) in [
            (marked.as_slice(), plain.as_slice(), 1),
            (&plain, &plain, 0),
            // The second modifier's delimiter quotes must not hide !cmd.
            (b"!!:s/d/a/:s'a'b' !cmd", b"cmb cmd", 1),
        ] {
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
            assert_eq!(result.line, expected);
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
