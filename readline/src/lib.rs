//! Pure Rust line-editing foundation for interactive command interpreters.
#![warn(missing_docs)]

mod bind;
mod buffer;
mod command;
mod completion;
mod config;
mod display;
mod editor;
mod home;
mod hooks;
mod input;
mod inputrc;
mod keymap;
mod locale;
mod path_bytes;
mod prompt;
mod redisplay;
mod state;
mod terminal;
mod variables;
mod width;

pub use bind::{BindApi, BindError, BindOutcome, BindQuery};
pub use buffer::{LineBuffer, WordStyle};
pub use completion::{
    CompletionAction, CompletionCandidate, CompletionContext, CompletionDisplayContext,
    CompletionFileKind, CompletionOptions, CompletionPickerContext, CompletionQuoteState,
    CompletionRequest, CompletionResponse, CompletionType, CompletionWordScope,
    MenuCompletionEntryResult, ReadlineCompletionMetadata, SymlinkTargetKind,
};
pub use config::{Config, EditingMode, InputrcPath};
pub use editor::{
    Editor, ReadLineCompletionPrompt, ReadLineRuntimeFlags, ReadLineSearchMode, ReadLineSession,
    ReadLineSnapshot, ReadlineError, ReadlineResult, SavedReadLineState, SuspendedReadLine,
};
pub use history::expansion::{
    HistoryChars, HistoryEvent, HistoryExpansion, HistoryExpansionError, HistoryExpansionPolicy,
    HistoryExpansionState, HistoryWordIndex, expand_history, expand_history_with_state,
    expand_history_with_status, expand_history_with_status_with_state, get_history_event,
    history_arg_extract, history_tokenize,
};
pub use history::{
    History, HistoryBackend, HistoryCursorState, HistoryDirection, HistoryEntry, HistoryMultiline,
    HistorySearchMatch, HistoryState, HistoryUndoEntry,
};
pub use hooks::{
    ActiveReadConfiguration, CommandContext, CommandEditor, Edit, EventEditor, HighlightSpan,
    HistoryExpansionContext, HookAccess, HookEditor, Hooks, LineExpansionContext, LineHint,
    QuoteContext, SpellCorrectionContext, StartupEditor, TimeoutEvent,
};
pub use inputrc::InputrcDiagnostic;
pub use keymap::{EditCommand, KeyBinding, KeyMapError, KeyMapName, KeySequence};
pub use prompt::{Prompt, PromptEscapes, SavedPrompt};
pub use redisplay::{RedisplayContext, RedisplayFrame, RedisplayIo};
pub use state::{ReadLimit, ReadOptions, UndoRecord};
pub use terminal::{
    DisplayStream, SigintPolicy, Terminal, TerminalEvent, TerminalIo, TerminalSize,
};
pub use variables::Variables;
