//! A minimal interactive shell that embeds Sushline.
//!
//! Run it with `cargo run --example mini-shell`. It shows the three things an
//! embedding application usually needs: reading a line with the editor,
//! keeping history, and completing command names from a hook.

use sushline::readline::{
    CompletionCandidate, CompletionOptions, CompletionRequest, CompletionResponse, Config, Editor,
    History, HookEditor, Hooks, Prompt, ReadlineResult, Terminal,
};

/// The commands this toy shell knows, used for completion and `help`.
const COMMANDS: [&str; 6] = ["echo", "exit", "greet", "help", "history", "quit"];

/// Completes command names by byte prefix.
struct CommandCompletion;

impl Hooks for CommandCompletion {
    fn complete(
        &mut self,
        request: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        let candidates = COMMANDS
            .into_iter()
            .filter(|name| name.as_bytes().starts_with(&request.context.word))
            .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
            .collect::<Vec<_>>();

        if candidates.is_empty() {
            return None;
        }

        Some(CompletionResponse {
            candidates,
            options: CompletionOptions {
                suppress_append: true,
                ..CompletionOptions::default()
            },
            ..CompletionResponse::default()
        })
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The editor appends each accepted line to the history itself.
    let config = Config {
        auto_add_history: true,
        ..Config::default()
    };
    let mut editor = Editor::new(config, Terminal::new(), History::new());
    let mut hooks = CommandCompletion;

    loop {
        match editor.read_line(Prompt::new("mini> "), &mut hooks)? {
            ReadlineResult::Line(line) => {
                let line = String::from_utf8_lossy(&line);
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
                match command {
                    "echo" => println!("{rest}"),
                    "greet" => println!("Hello from Sushline!"),
                    "help" => println!("Commands: {}", COMMANDS.join(", ")),
                    "history" => {
                        for (index, entry) in editor.history().entries().iter().enumerate() {
                            println!("{:5}  {}", index + 1, entry.line());
                        }
                    }
                    "exit" | "quit" => break,
                    other => println!("mini-shell: command not found: {other}"),
                }
            }
            // Ctrl-C abandons the current line and starts a new one.
            ReadlineResult::Interrupted => println!(),
            // Ctrl-D on an empty line ends the session.
            ReadlineResult::Eof => break,
            // No deadline is set in this example, so this arm cannot happen.
            ReadlineResult::TimedOut => continue,
        }
    }

    Ok(())
}
