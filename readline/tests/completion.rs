mod common;

use common::MemoryTerminal;
use readline::{
    CompletionAction, CompletionCandidate, CompletionContext, CompletionDisplayContext,
    CompletionFileKind, CompletionOptions, CompletionPickerContext, CompletionQuoteState,
    CompletionRequest, CompletionResponse, CompletionType, CompletionWordScope, Config, Editor,
    History, HookAccess, HookEditor, Hooks, MenuCompletionEntryResult, Prompt, QuoteContext,
    ReadlineResult, TerminalEvent, TerminalSize,
};

fn completion_line(input: &[u8], function: &str, hooks: &mut impl Hooks) -> ReadlineResult {
    completion_line_with_inputrc(input, &format!(r#""\C-o": {function}"#), hooks)
}

fn completion_line_with_inputrc(
    input: &[u8],
    inputrc: &str,
    hooks: &mut impl Hooks,
) -> ReadlineResult {
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes([input, b"\x0f\r"].concat())]);
    completion_line_with_inputrc_and_terminal(inputrc, terminal, hooks)
}

fn completion_line_with_inputrc_and_terminal(
    inputrc: &str,
    terminal: MemoryTerminal,
    hooks: &mut impl Hooks,
) -> ReadlineResult {
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor.load_inputrc_str(inputrc).unwrap();
    editor.read_line(Prompt::new(""), hooks).unwrap()
}

fn complete_line(input: &[u8], hooks: &mut impl Hooks) -> ReadlineResult {
    completion_line(input, "complete", hooks)
}

#[derive(Default)]
struct StaticCompletion {
    expected_type: Option<CompletionType>,
    expected_word: Option<&'static str>,
    filenames: bool,
}

impl Hooks for StaticCompletion {
    fn complete(
        &mut self,
        request: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        if let Some(expected_type) = self.expected_type {
            assert_eq!(request.context.completion_type, expected_type);
        }
        if let Some(expected_word) = self.expected_word {
            assert_eq!(request.context.word.as_slice(), expected_word.as_bytes());
        }
        Some(CompletionResponse {
            common_prefix: None,
            candidates: vec![
                CompletionCandidate::plain(b"alpha".to_vec()),
                CompletionCandidate::plain(b"beta".to_vec()),
            ],
            options: CompletionOptions {
                filenames: self.filenames,
                ..Default::default()
            },
        })
    }
}

struct OptionCompletion {
    options: CompletionOptions,
    candidates: Vec<CompletionCandidate>,
}

impl Hooks for OptionCompletion {
    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        Some(CompletionResponse {
            common_prefix: None,
            candidates: self.candidates.clone(),
            options: self.options.clone(),
        })
    }
}

fn listing_candidates() -> OptionCompletion {
    OptionCompletion {
        options: CompletionOptions::default(),
        candidates: [("az", "zeta"), ("aa", "alpha界"), ("az", "zz-duplicate")]
            .into_iter()
            .map(|(replacement, display)| {
                CompletionCandidate::new(replacement.as_bytes().to_vec(), Some(display.to_string()))
            })
            .collect(),
    }
}

#[path = "completion/context.rs"]
mod context;
#[path = "completion/export.rs"]
mod export;
#[path = "completion/filename.rs"]
mod filename;
#[path = "completion/menu.rs"]
mod menu;
#[path = "completion/picker.rs"]
mod picker;
#[path = "completion/options.rs"]
mod policies;
