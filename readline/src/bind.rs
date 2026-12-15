use crate::config::Config;
use crate::inputrc::{
    InputrcDiagnostic, InputrcError, InputrcParser, apply_variable, parse_binding_line_in_map,
    split_set_line,
};
use crate::keymap::{
    BIND_FUNCTION_NAMES, EditCommand, KeyBinding, KeyMap, KeyMapName, KeySequence,
    SUSHLINE_VI_REGISTER_COMMAND, bind_function_names, canonical_bind_function_name,
    is_bindable_function_name_with_registers,
};
use crate::state::shifted_history_index;
use crate::variables::Variables;
use history::HistoryBackend;

#[derive(Debug, Clone, PartialEq, Eq)]
/// BindQuery.
pub enum BindQuery {
    /// ListFunctionNames.
    ListFunctionNames,
    /// PrintReusable.
    PrintReusable,
    /// PrintFunctions.
    PrintFunctions,
    /// PrintVariablesReusable.
    PrintVariablesReusable,
    /// PrintVariables.
    PrintVariables,
    /// PrintMacrosReusable.
    PrintMacrosReusable,
    /// PrintMacros.
    PrintMacros,
    /// PrintApplicationCommandsReusable.
    PrintApplicationCommandsReusable,
    /// PrintApplicationCommands.
    PrintApplicationCommands,
    /// QueryFunction.
    QueryFunction(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// BindError.
pub struct BindError {
    /// Message.
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// BindOutcome.
pub struct BindOutcome {
    /// Output.
    pub output: String,
    /// Diagnostics.
    pub diagnostics: Vec<BindError>,
    /// Success.
    pub success: bool,
}

impl From<String> for BindError {
    fn from(message: String) -> Self {
        Self { message }
    }
}

impl From<InputrcError> for BindError {
    fn from(value: InputrcError) -> Self {
        // Line 0 carries a complete diagnostic (a file that cannot be read);
        // real parse errors name their line.
        let message = if value.line == 0 {
            value.message
        } else {
            format!("line {}: {}", value.line, value.message)
        };
        Self { message }
    }
}

/// Configure and query key bindings and editor variables.
///
/// [`crate::Editor::bind_api_for_keymap`] can set the initial target explicitly.
/// The textual selectors `-m` and `set keymap` still accept only built-in names.
pub struct BindApi<'a> {
    keymap: &'a mut KeyMap,
    variables: &'a mut Variables,
    history: Option<&'a mut dyn HistoryBackend>,
    /// Editor-wide index memory, which follows entries removed from the
    /// front by a `history-size` line.
    persistent_search_match_index: Option<&'a mut Option<usize>>,
    config: Config,
    target_map: KeyMapName,
    target_explicit: bool,
    base_target: KeyMapName,
    invocation_explicit: bool,
}

impl<'a> BindApi<'a> {
    #[cfg(test)]
    pub(crate) fn with_config(
        keymap: &'a mut KeyMap,
        variables: &'a mut Variables,
        config: &Config,
    ) -> Self {
        Self::new(keymap, variables, config, None, None)
    }

    pub(crate) fn with_history(
        keymap: &'a mut KeyMap,
        variables: &'a mut Variables,
        config: &Config,
        history: &'a mut dyn HistoryBackend,
        persistent_search_match_index: &'a mut Option<usize>,
    ) -> Self {
        Self::new(
            keymap,
            variables,
            config,
            Some(history),
            Some(persistent_search_match_index),
        )
    }

    fn new(
        keymap: &'a mut KeyMap,
        variables: &'a mut Variables,
        config: &Config,
        history: Option<&'a mut dyn HistoryBackend>,
        persistent_search_match_index: Option<&'a mut Option<usize>>,
    ) -> Self {
        let target_map = keymap.bind_target().clone();
        let base_target = target_map.clone();
        Self {
            keymap,
            variables,
            history,
            persistent_search_match_index,
            config: config.clone(),
            target_map,
            target_explicit: false,
            base_target,
            invocation_explicit: false,
        }
    }

    pub(crate) fn with_target(mut self, map: KeyMapName) -> Self {
        self.target_map = map.clone();
        self.base_target = map;
        self.target_explicit = true;
        self
    }

    /// Apply line.
    pub fn apply_line(&mut self, line: &str) -> Result<(), BindError> {
        let line = line.trim();
        // Direct operands share the inputrc file grammar for `set` lines:
        // GNU routes both through `rl_parse_and_bind`, so `SET`, extra
        // spaces, and tabs all set the variable, and a bare `set` reports
        // an unknown variable name instead of a binding diagnostic.
        if let Some((name, value)) = split_set_line(line) {
            if let Some(message) = apply_variable(self.keymap, self.variables, name, value) {
                return Err(BindError {
                    message: format!("{name}: {message}"),
                });
            }
            if name.eq_ignore_ascii_case("history-size")
                && let Some(history) = self.history.as_deref_mut()
            {
                let before = history.len();
                history.enforce_max_len_preserving_position(self.variables.history_size_limit());
                let removed = before.saturating_sub(history.len());
                if let Some(index) = self.persistent_search_match_index.as_deref_mut() {
                    *index = shifted_history_index(*index, removed);
                }
            }
            if name.eq_ignore_ascii_case("keymap")
                && let Some(map) = KeyMapName::parse(value)
            {
                self.target_map = map.canonical();
                self.base_target = self.target_map.clone();
            } else if name.eq_ignore_ascii_case("editing-mode") {
                self.target_map = self.keymap.current_builtin();
                self.base_target = self.target_map.clone();
            }
            return Ok(());
        }
        parse_binding_line_in_map(line, self.keymap, &self.target_map, self.variables)
            .map_err(BindError::from)
    }

    /// Bind application command.
    pub fn bind_application_command(
        &mut self,
        key: &str,
        command: impl Into<String>,
    ) -> Result<(), BindError> {
        let seq = KeySequence::parse(key).map_err(BindError::from)?;
        self.keymap.bind_user(
            &self.target_map,
            seq,
            KeyBinding::ApplicationCommand(command.into()),
        );
        Ok(())
    }

    /// Bind application command spec.
    pub fn bind_application_command_spec(&mut self, spec: &str) -> Result<(), BindError> {
        let (key, command) = split_bind_spec(spec).map_err(BindError::from)?;
        self.bind_application_command(key.trim(), unquote_value(command.trim())?)
    }

    /// Unbind application command.
    pub fn unbind_application_command(&mut self, key: &str) -> Result<bool, BindError> {
        let seq = KeySequence::parse(key).map_err(BindError::from)?;
        let removed = matches!(
            self.keymap.unbind_key(&self.target_map, &seq),
            Some(KeyBinding::ApplicationCommand(_))
        );
        Ok(removed)
    }

    /// Apply builtin args.
    pub fn apply_builtin_args(&mut self, args: &[&str]) -> BindOutcome {
        self.target_map = self.base_target.clone();
        self.invocation_explicit = false;
        // An explicit `-m` makes the seeded target temporary context:
        // operand `set keymap`/`set editing-mode` and `-f` file selections
        // govern the rest of this invocation via `target_map`, while
        // `variables` and the editing map (`current`) still update as
        // without `-m`. Only the persistent bind target (`base_target` for
        // this handle, `bind_target` for fresh handles) stays on the
        // pre-invocation map, like Bash. `set editing-mode` reaches
        // `set_current`, which syncs `bind_target` alongside `current`, so
        // both persistent targets are snapshotted up front and restored
        // when the invocation was explicit.
        let saved_base_target = self.base_target.clone();
        let saved_bind_target = self.keymap.bind_target().clone();
        let result = self.apply_builtin_args_inner(args);
        let explicit = self.invocation_explicit;
        self.invocation_explicit = false;
        if explicit {
            self.base_target = saved_base_target;
            self.keymap.set_bind_target(saved_bind_target);
        }
        self.target_map = self.base_target.clone();
        result
    }

    fn apply_builtin_args_inner(&mut self, args: &[&str]) -> BindOutcome {
        let mut show_l = false;
        let mut show_p = false;
        let mut show_cap_p = false;
        let mut show_s = false;
        let mut show_cap_s = false;
        let mut show_v = false;
        let mut show_cap_v = false;
        let mut show_cap_x = false;
        let mut query_name: Option<String> = None;
        let mut last_file: Option<String> = None;
        let mut unbind_commands: Vec<String> = Vec::new();
        let mut bindapp_specs: Vec<String> = Vec::new();
        let mut remove_keys: Vec<String> = Vec::new();
        let mut operands: Vec<String> = Vec::new();
        let mut idx = 0;
        while idx < args.len() {
            let arg = args[idx];
            if arg == "--" {
                idx += 1;
                while idx < args.len() {
                    operands.push(args[idx].to_string());
                    idx += 1;
                }
                break;
            }
            if arg.is_empty() || arg == "-" || !arg.starts_with('-') {
                while idx < args.len() {
                    operands.push(args[idx].to_string());
                    idx += 1;
                }
                break;
            }
            let chars: Vec<(usize, char)> = arg.char_indices().skip(1).collect();
            let mut k = 0;
            while k < chars.len() {
                let c = chars[k].1;
                match c {
                    'l' => {
                        show_l = true;
                        k += 1;
                    }
                    'p' => {
                        show_p = true;
                        k += 1;
                    }
                    'P' => {
                        show_cap_p = true;
                        k += 1;
                    }
                    's' => {
                        show_s = true;
                        k += 1;
                    }
                    'S' => {
                        show_cap_s = true;
                        k += 1;
                    }
                    'v' => {
                        show_v = true;
                        k += 1;
                    }
                    'V' => {
                        show_cap_v = true;
                        k += 1;
                    }
                    'X' => {
                        show_cap_x = true;
                        k += 1;
                    }
                    'f' | 'm' | 'q' | 'u' | 'r' | 'x' => {
                        let next_byte = if k + 1 < chars.len() {
                            chars[k + 1].0
                        } else {
                            arg.len()
                        };
                        let attached = &arg[next_byte..];
                        let value = if !attached.is_empty() {
                            attached.to_string()
                        } else {
                            idx += 1;
                            match args.get(idx) {
                                Some(next) => (*next).to_string(),
                                None => {
                                    return BindOutcome {
                                        output: String::new(),
                                        diagnostics: vec![BindError {
                                            message: format!("-{c}: option requires an argument"),
                                        }],
                                        success: false,
                                    };
                                }
                            }
                        };
                        match c {
                            'f' => last_file = Some(value),
                            'm' => match KeyMapName::parse(&value) {
                                Some(map) => {
                                    self.target_map = map;
                                    self.invocation_explicit = true;
                                }
                                None => {
                                    return BindOutcome {
                                        output: String::new(),
                                        diagnostics: vec![BindError {
                                            message: format!("`{value}': invalid keymap name"),
                                        }],
                                        success: false,
                                    };
                                }
                            },
                            'q' => query_name = Some(value),
                            'u' => unbind_commands.push(value),
                            'r' => remove_keys.push(value),
                            'x' => bindapp_specs.push(value),
                            _ => unreachable!(),
                        }
                        break;
                    }
                    _ => {
                        return BindOutcome {
                            output: String::new(),
                            diagnostics: vec![BindError {
                                message: format!("-{c}: invalid option"),
                            }],
                            success: false,
                        };
                    }
                }
            }
            idx += 1;
        }
        let mut output = String::new();
        if show_l {
            output.push_str(&self.print(BindQuery::ListFunctionNames));
        }
        if show_p {
            if operands.is_empty() {
                output.push_str(&self.print(BindQuery::PrintReusable));
            } else {
                output.push_str(&self.print_filtered_reusable(&operands));
            }
        }
        if show_cap_p {
            if operands.is_empty() {
                output.push_str(&self.print(BindQuery::PrintFunctions));
            } else {
                output.push_str(&self.print_filtered_functions(&operands));
            }
        }
        if show_s {
            output.push_str(&self.print(BindQuery::PrintMacrosReusable));
        }
        if show_cap_s {
            output.push_str(&self.print(BindQuery::PrintMacros));
        }
        if show_v {
            output.push_str(&self.print(BindQuery::PrintVariablesReusable));
        }
        if show_cap_v {
            output.push_str(&self.print(BindQuery::PrintVariables));
        }
        let mut diagnostics: Vec<BindError> = Vec::new();
        let mut success = true;
        if let Some(path) = last_file {
            match self.load_inputrc_file(&path) {
                Err(err) => {
                    diagnostics.push(err);
                    return BindOutcome {
                        output,
                        diagnostics,
                        success: false,
                    };
                }
                Ok(file_diagnostics) => {
                    for diagnostic in &file_diagnostics {
                        diagnostics.push(BindError {
                            message: Self::render_inputrc_diagnostic(diagnostic),
                        });
                    }
                }
            }
        }
        if let Some(name) = query_name {
            // Status and output share one enumeration: the helper renders
            // the query line from the same binding lookup that decides
            // success, so `-q` never materializes the bindings twice.
            // A recognized function with no bindings prints
            // "is not bound to any keys" and fails, like Bash.
            match self.query_function_result(&name) {
                None => {
                    diagnostics.push(BindError {
                        message: format!("`{name}': unknown function name"),
                    });
                    success = false;
                }
                Some((line, bound)) => {
                    output.push_str(&line);
                    success = bound;
                }
            }
        }
        for name in &unbind_commands {
            match self.unbind_command(name) {
                Err(err) => {
                    diagnostics.push(err);
                    success = false;
                }
                Ok(_) => {
                    success = true;
                }
            }
        }
        for spec in &bindapp_specs {
            match self.bind_application_command_spec(spec) {
                Err(err) => {
                    diagnostics.push(err);
                    success = false;
                }
                Ok(_) => {
                    success = true;
                }
            }
        }
        if !show_p && !show_cap_p {
            for spec in &operands {
                if let Err(err) = self.apply_line(spec) {
                    diagnostics.push(err);
                }
            }
        }
        for key in &remove_keys {
            // Bash reports no parse diagnostic and overwrites earlier failures.
            self.unbind_keyseq_operand(key);
            success = true;
        }
        if show_cap_x {
            output.push_str(&self.print(BindQuery::PrintApplicationCommandsReusable));
            success = true;
        }
        BindOutcome {
            output,
            diagnostics,
            success,
        }
    }
    fn print_filtered_reusable(&self, names: &[String]) -> String {
        let mut output = String::new();
        for name in names {
            let lookup_name = self.canonical_function_name(name);
            let mut sequences = self
                .keymap
                .bindings_for_command_name_in_map(&self.target_map, &lookup_name);
            sequences.sort();
            sequences.dedup();
            if sequences.is_empty() {
                output.push_str(&format!("# {name} (not bound)\n"));
            } else {
                for seq in sequences {
                    output.push_str(&format!("{}: {name}\n", seq.display_inputrc()));
                }
            }
        }
        output
    }
    fn print_filtered_functions(&self, names: &[String]) -> String {
        let mut output = String::new();
        for name in names {
            output.push_str(&self.function_binding_line(name, FunctionLineKind::Print));
            output.push('\n');
        }
        output
    }
    fn canonical_function_name(&self, name: &str) -> String {
        // GNU function lookup is case-insensitive; alias-group members
        // resolve to the group's canonical name. Rendering keeps the
        // caller's spelling.
        canonical_bind_function_name(name, self.vi_registers_enabled())
            .map(str::to_string)
            .unwrap_or_else(|| name.to_string())
    }
    fn load_inputrc_file(&mut self, path: &str) -> Result<Vec<InputrcDiagnostic>, BindError> {
        if path.is_empty() {
            return Ok(Vec::new());
        }
        let initial = self.target_map.clone();
        let (diagnostics, final_map) = InputrcParser::new()
            .parse_file_with_initial_binding_map(
                std::path::Path::new(path),
                &self.config,
                self.keymap,
                self.variables,
                &initial,
            )
            .map_err(BindError::from)?;
        // An in-file `set keymap` governs the rest of this invocation, as
        // in Bash: later phases (-q/-u/-x/operands/-r) run on the file's
        // final map. Without `-m` the file's selection becomes the
        // subsequent target for this and fresh handles; with `-m` the
        // seeded target is temporary context, so the wrapper restores the
        // persistent bind target on return. The editing map (`current`)
        // still follows `set editing-mode`, as before: only the bind target
        // is restored.
        self.target_map = final_map.clone();
        if !self.invocation_explicit {
            self.base_target = final_map.clone();
            self.keymap.set_bind_target(final_map);
        }
        Ok(diagnostics)
    }

    fn render_inputrc_diagnostic(diagnostic: &InputrcDiagnostic) -> String {
        let detail = if diagnostic.directive_message || diagnostic.variable.is_empty() {
            diagnostic.message.clone()
        } else {
            format!("{}: {}", diagnostic.variable, diagnostic.message)
        };
        match &diagnostic.path {
            Some(path) => format!("{}: line {}: {}", path.display(), diagnostic.line, detail),
            None => format!("line {}: {}", diagnostic.line, detail),
        }
    }

    /// Return the binding assigned to a raw key sequence in this map.
    ///
    /// `None` means the sequence is unbound. Key sequences remain byte-oriented;
    /// no text decoding or inputrc parsing is performed.
    pub fn binding_for_key_sequence(&self, sequence: &KeySequence) -> Option<&KeyBinding> {
        self.keymap.lookup(&self.target_map, sequence.bytes())
    }

    /// Return the key sequences that invoke a named editor function in this map.
    ///
    /// The result is sorted by raw sequence bytes. An unknown or unavailable
    /// function name is an error; a known but unbound function returns an empty
    /// vector.
    pub fn key_sequences_for_function(
        &self,
        function: &str,
    ) -> Result<Vec<KeySequence>, BindError> {
        let canonical = self.canonical_function_name(function);
        if !is_bindable_function_name_with_registers(&canonical, self.vi_registers_enabled()) {
            return Err(BindError {
                message: format!("`{function}': unknown function name"),
            });
        }
        let mut sequences = self
            .keymap
            .bindings_for_command_name_in_map(&self.target_map, &canonical);
        sequences.sort();
        sequences.dedup();
        Ok(sequences)
    }

    /// Print.
    pub fn print(&self, query: BindQuery) -> String {
        match query {
            BindQuery::ListFunctionNames => self.list_function_names(),
            BindQuery::PrintReusable => self.print_reusable_bindings(None),
            BindQuery::PrintFunctions => self.print_functions(),
            BindQuery::PrintVariablesReusable => self.print_variables(true),
            BindQuery::PrintVariables => self.print_variables(false),
            BindQuery::PrintMacrosReusable => self.print_macros(true),
            BindQuery::PrintMacros => self.print_macros(false),
            BindQuery::PrintApplicationCommandsReusable => self.print_application_commands(true),
            BindQuery::PrintApplicationCommands => self.print_application_commands(false),
            BindQuery::QueryFunction(name) => self.print_query_function(&name),
        }
    }

    /// Unbind key.
    pub fn unbind_key(&mut self, key: &str) -> Result<bool, BindError> {
        let seq = KeySequence::parse(key).map_err(BindError::from)?;
        Ok(self.keymap.unbind_key(&self.target_map, &seq).is_some())
    }

    fn unbind_keyseq_operand(&mut self, key: &str) {
        // Detect incomplete modifiers before parsing: the strict parser
        // otherwise consumes the backslash in \C-\M- as control-backslash.
        let quoted = key.starts_with('"') && key.ends_with('"') && key.len() >= 2;
        let body = if quoted { &key[1..key.len() - 1] } else { key };
        let mut prefix = body.strip_suffix('\\').unwrap_or(body);
        let slash = prefix != body;
        let (mut meta, mut control) = (false, false);
        while let [.., b'\\', modifier @ (b'M' | b'm' | b'C' | b'c'), b'-'] = prefix.as_bytes() {
            meta |= modifier.eq_ignore_ascii_case(&b'M');
            control |= modifier.eq_ignore_ascii_case(&b'C');
            prefix = &prefix[..prefix.len() - 3];
        }
        let escaped = prefix.bytes().rev().take_while(|&b| b == b'\\').count() % 2 != 0;
        let convert_meta = self.variables.is_on("convert-meta");
        let seq = if prefix == body || escaped {
            KeySequence::parse_keyseq_with_meta(key, convert_meta)
        } else {
            // GNU treats the surrounding quotes as data on recovery. A
            // missing target produces a raw byte (even Meta-NUL with
            // convert-meta on); a real target uses normal Meta conversion.
            let lead = if quoted { "\"" } else { "" };
            let modifier = if meta && (quoted || slash) {
                r"\M-"
            } else {
                ""
            };
            let target = match (quoted, slash, control) {
                (false, false, _) if meta => r"\200",
                (false, false, _) => r"\000",
                (true, _, true) => r"\002", // Control-quote
                (true, _, false) => r#"\""#,
                (_, true, true) => r"\034", // Control-backslash
                (_, true, false) => r"\\",
            };
            KeySequence::parse_with_meta(
                &format!(r#""{lead}{prefix}{modifier}{target}""#),
                convert_meta,
            )
        };
        if let Ok(seq) = seq {
            self.keymap.unbind_key(&self.target_map, &seq);
        }
    }

    /// Unbind command.
    pub fn unbind_command(&mut self, command: &str) -> Result<usize, BindError> {
        let canonical = self.canonical_function_name(command);
        if !is_bindable_function_name_with_registers(&canonical, self.vi_registers_enabled()) {
            return Err(BindError {
                message: format!("`{command}': unknown function name"),
            });
        }
        Ok(self
            .keymap
            .unbind_command_in_map(&self.target_map, &canonical))
    }

    fn vi_registers_enabled(&self) -> bool {
        self.variables.is_on("sushline-vi-registers")
    }

    fn list_function_names(&self) -> String {
        bind_function_names(self.vi_registers_enabled()).join("\n") + "\n"
    }

    fn print_reusable_bindings(&self, filter: Option<EditCommand>) -> String {
        if filter.is_none() {
            return self.print_reusable_keymap();
        }
        let mut lines = Vec::new();
        for (seq, binding) in self.keymap.iter_map(&self.target_map) {
            match binding {
                KeyBinding::Command(command) if filter.is_none_or(|f| f == *command) => {
                    lines.push((
                        seq.clone(),
                        format!("{}: {}", seq.display_inputrc(), command.as_str()),
                    ));
                }
                KeyBinding::NamedCommand(command)
                    if filter.is_none()
                        && (command != SUSHLINE_VI_REGISTER_COMMAND
                            || self.vi_registers_enabled()) =>
                {
                    lines.push((seq.clone(), format!("{}: {command}", seq.display_inputrc())));
                }
                KeyBinding::ApplicationCommand(command) if filter.is_none() => {
                    lines.push((
                        seq.clone(),
                        format!("{}: \"{}\"", seq.display_inputrc(), escape(command)),
                    ));
                }
                _ => {}
            }
        }
        // GNU lists keys in raw-byte order, not formatted-text order.
        lines.sort_by(|left, right| left.0.cmp(&right.0));
        let lines: Vec<String> = lines.into_iter().map(|(_, line)| line).collect();
        lines.join("\n") + optional_newline(!lines.is_empty())
    }

    fn print_reusable_keymap(&self) -> String {
        let mut lines = Vec::new();
        for command in bind_function_names(self.vi_registers_enabled()) {
            let mut sequences = self
                .keymap
                .bindings_for_command_name_in_map(&self.target_map, command);
            sequences.sort();
            sequences.dedup();
            let bindings: Vec<String> = sequences.iter().map(|seq| seq.display_inputrc()).collect();
            if bindings.is_empty() {
                lines.push(format!("# {command} (not bound)"));
            } else {
                for seq in bindings {
                    lines.push(format!("{seq}: {command}"));
                }
            }
        }
        for (seq, binding) in self.keymap.iter_map(&self.target_map) {
            match binding {
                KeyBinding::NamedCommand(command)
                    if !BIND_FUNCTION_NAMES.contains(&command.as_str())
                        && command != SUSHLINE_VI_REGISTER_COMMAND =>
                {
                    lines.push(format!("{}: {command}", seq.display_inputrc()));
                }
                _ => {}
            }
        }
        // GNU `bind -p` begins its full listing with a blank line.
        format!("\n{}\n", lines.join("\n"))
    }

    fn print_functions(&self) -> String {
        let mut lines = Vec::new();
        for command in bind_function_names(self.vi_registers_enabled()) {
            lines.push(self.function_binding_line(command, FunctionLineKind::Print));
        }
        // GNU `bind -P` begins its listing with a blank line.
        format!("\n{}\n", lines.join("\n"))
    }

    fn query_function_result(&self, name: &str) -> Option<(String, bool)> {
        // One enumeration yields both the rendered `-q` line and the bound
        // flag: a single normalization, validation, and binding lookup.
        // `None` means the name is not a bindable function.
        let canonical = self.canonical_function_name(name);
        if !is_bindable_function_name_with_registers(&canonical, self.vi_registers_enabled()) {
            return None;
        }
        let mut sequences = self
            .keymap
            .bindings_for_command_name_in_map(&self.target_map, &canonical);
        sequences.sort();
        sequences.dedup();
        let bound = !sequences.is_empty();
        let line = format_function_binding_line(name, &sequences, FunctionLineKind::Query) + "\n";
        Some((line, bound))
    }

    fn print_query_function(&self, name: &str) -> String {
        match self.query_function_result(name) {
            Some((line, _)) => line,
            None => format!("{name} is not a function\n"),
        }
    }

    fn function_binding_line(&self, command: &str, kind: FunctionLineKind) -> String {
        let lookup_name = self.canonical_function_name(command);
        let mut sequences = self
            .keymap
            .bindings_for_command_name_in_map(&self.target_map, &lookup_name);
        sequences.sort();
        sequences.dedup();
        format_function_binding_line(command, &sequences, kind)
    }

    fn print_variables(&self, reusable: bool) -> String {
        let mut lines = Vec::new();
        for name in READLINE_VARIABLE_NAMES {
            if let Some(value) = self.variables.get(name) {
                if *name == "keymap" && (self.target_explicit || self.invocation_explicit) {
                    lines.push(format_variable(
                        name,
                        self.target_map.variable_name(),
                        reusable,
                    ));
                } else {
                    lines.push(format_variable(name, value, reusable));
                }
            }
        }
        for (name, value) in self.variables.iter().filter(|(name, _)| {
            !READLINE_VARIABLE_NAMES.contains(name)
                && !HIDDEN_READLINE_VARIABLE_NAMES.contains(name)
        }) {
            lines.push(format_variable(name, value, reusable));
        }
        lines.join("\n") + optional_newline(!lines.is_empty())
    }

    fn print_macros(&self, reusable: bool) -> String {
        let mut lines = Vec::new();
        let mut fallback = None;
        for (seq, binding) in self.keymap.iter_map(&self.target_map) {
            if let KeyBinding::Macro(value) = binding {
                let line = if reusable {
                    format!("{}: \"{}\"", seq.display_inputrc(), escape_bytes(value))
                } else {
                    format!(
                        "{} outputs {}",
                        seq.display_inputrc_body(),
                        escape_bytes(value)
                    )
                };
                // A submap's empty sequence represents its prefix fallback.
                // Print it last without changing storage or dispatch order.
                let entry = (seq, line);
                if entry.0.bytes().is_empty() {
                    fallback = Some(entry);
                } else {
                    lines.push(entry);
                }
            }
        }
        // Both `bind -s` and `bind -S` order keys by their underlying bytes.
        lines.sort_by(|left, right| left.0.cmp(&right.0));
        let mut lines = lines.into_iter().map(|(_, line)| line).collect::<Vec<_>>();
        lines.extend(fallback.map(|(_, line)| line));
        lines.join("\n") + optional_newline(!lines.is_empty())
    }

    fn print_application_commands(&self, reusable: bool) -> String {
        let mut lines = Vec::new();
        for (seq, binding) in self.keymap.iter_map(&self.target_map) {
            if let KeyBinding::ApplicationCommand(command) = binding {
                let line = if reusable {
                    format!("{} \"{}\"", seq.display_inputrc(), escape(command))
                } else {
                    format!("{} executes `{}`", seq.display_inputrc(), escape(command))
                };
                lines.push((seq.clone(), line));
            }
        }
        // GNU lists keys in raw-byte order, not formatted-text order.
        lines.sort_by(|left, right| left.0.cmp(&right.0));
        let lines: Vec<String> = lines.into_iter().map(|(_, line)| line).collect();
        lines.join("\n") + optional_newline(!lines.is_empty())
    }
}

fn format_function_binding_line(
    command: &str,
    sequences: &[KeySequence],
    kind: FunctionLineKind,
) -> String {
    // GNU lists a function's keys in raw-byte order, showing at most
    // five before ", ..." (with no final period) when more are bound.
    if sequences.is_empty() {
        let suffix = match kind {
            FunctionLineKind::Print => "",
            FunctionLineKind::Query => ".",
        };
        format!("{command} is not bound to any keys{suffix}")
    } else {
        let phrase = match kind {
            FunctionLineKind::Print => "can be found on",
            FunctionLineKind::Query => "can be invoked via",
        };
        let shown: Vec<String> = sequences
            .iter()
            .take(5)
            .map(|seq| seq.display_inputrc())
            .collect();
        if sequences.len() > shown.len() {
            format!("{command} {phrase} {}, ...", shown.join(", "))
        } else {
            format!("{command} {phrase} {}.", shown.join(", "))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FunctionLineKind {
    /// Print.
    Print,
    /// Query.
    Query,
}

fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn escape_bytes(value: &[u8]) -> String {
    let mut out = String::new();
    for byte in value {
        match *byte {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x1b => out.push_str("\\e"),
            0x7f => out.push_str("\\C-?"),
            0x00..=0x1f => {
                out.push_str("\\C-");
                out.push((*byte + 0x40) as char);
            }
            0x20..=0x7e => out.push(*byte as char),
            _ => out.push_str(&format!("\\x{byte:02x}")),
        }
    }
    out
}

fn split_bind_spec(spec: &str) -> Result<(&str, &str), String> {
    let mut in_quote = None;
    let mut escaped = false;
    for (idx, ch) in spec.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(quote) = in_quote {
            if ch == quote {
                in_quote = None;
            }
            continue;
        }
        if matches!(ch, '\'' | '"') {
            in_quote = Some(ch);
            continue;
        }
        if ch == ':' {
            let key = spec[..idx].trim();
            if key.is_empty() {
                return Err("missing key sequence in application command binding".to_string());
            }
            return Ok((key, &spec[idx + 1..]));
        }
    }
    if let Some((key, command)) = split_bind_x_reusable_spec(spec) {
        return Ok((key, command));
    }
    if !spec.trim_start().starts_with('"') {
        Err(format!(
            "{}: first non-whitespace character is not `\"'",
            spec.trim()
        ))
    } else {
        Err("missing ':' in application command binding".to_string())
    }
}

fn split_bind_x_reusable_spec(spec: &str) -> Option<(&str, &str)> {
    let spec = spec.trim();
    if !spec.starts_with('"') {
        return None;
    }
    let mut escaped = false;
    for (idx, ch) in spec.char_indices().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            let rest = spec[idx + 1..].trim_start();
            if rest.is_empty() {
                return None;
            }
            return Some((&spec[..=idx], rest));
        }
    }
    None
}

fn unquote_value(value: &str) -> Result<String, BindError> {
    if !(value.starts_with('"') && value.ends_with('"') && value.len() >= 2) {
        return Ok(value.to_string());
    }
    let mut out = String::new();
    let mut escaped = false;
    for ch in value[1..value.len() - 1].chars() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else {
            out.push(ch);
        }
    }
    if escaped {
        return Err(BindError {
            message: "trailing escape in quoted application command".to_string(),
        });
    }
    Ok(out)
}

fn optional_newline(non_empty: bool) -> &'static str {
    if non_empty { "\n" } else { "" }
}

fn format_variable(name: &str, value: &str, reusable: bool) -> String {
    let value = format_variable_value(name, value);
    if reusable {
        format!("set {name} {value}")
    } else {
        format!("{name} is set to `{value}'")
    }
}

const READLINE_VARIABLE_NAMES: &[&str] = &[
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
    "visible-stats",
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
    "keymap",
    "keyseq-timeout",
    "vi-cmd-mode-string",
    "vi-ins-mode-string",
];

fn format_variable_value(name: &str, value: &str) -> String {
    if matches!(
        name,
        "emacs-mode-string" | "vi-cmd-mode-string" | "vi-ins-mode-string"
    ) {
        return value.to_string();
    }
    if value
        .as_bytes()
        .iter()
        .any(|byte| matches!(*byte, b'\\' | 0x00..=0x1f | 0x7f))
    {
        escape_bytes(value.as_bytes())
    } else {
        value.to_string()
    }
}

const HIDDEN_READLINE_VARIABLE_NAMES: &[&str] = &["isearch-terminators", "erase-empty-line"];

#[cfg(test)]
mod tests;
