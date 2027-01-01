mod common;

use common::MemoryTerminal;
use readline::{
    CommandContext, CommandEditor, Config, Edit, EditingMode, Editor, History, HookAccess,
    HookEditor, Hooks, InputrcPath, KeyMapName, LineExpansionContext, Prompt, ReadlineResult,
    SpellCorrectionContext, StartupEditor, TerminalEvent,
};

fn isolated_config() -> Config {
    Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    }
}

struct EditingHook;

impl Hooks for EditingHook {
    fn version(&mut self, _editor: &mut HookEditor<'_>) -> Option<String> {
        Some("GNU bash, version test".to_string())
    }

    fn edit_and_execute(&mut self, line: &[u8], _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        let mut out = line.to_vec();
        out.extend_from_slice(b" edited");
        Some(out)
    }

    fn expand_line(
        &mut self,
        context: LineExpansionContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<Edit> {
        let mut out = b"expanded ".to_vec();
        out.extend_from_slice(context.line);
        Some(Edit {
            line: Some(out),
            point: None,
            mark: None,
        })
    }

    fn tty_status(&mut self, _editor: &mut HookEditor<'_>) -> Option<String> {
        Some("speed 9600 baud".to_string())
    }

    fn spell_correct(
        &mut self,
        context: SpellCorrectionContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        (context.word == b"teh").then(|| b"the".to_vec())
    }
}

#[path = "editing/commands.rs"]
mod commands;
#[path = "editing/history_search.rs"]
mod history_search;
#[path = "editing/hooks.rs"]
mod hooks;
#[path = "editing/input_sequences.rs"]
mod input_sequences;
#[path = "editing/tilde.rs"]
mod tilde;
