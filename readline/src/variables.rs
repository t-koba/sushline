use crate::config::Config;
use crate::terminal::{DefaultCapabilities, default_capabilities};
use std::collections::BTreeMap;
use std::ops::Index;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoolVariable {
    /// BindTtySpecialChars.
    BindTtySpecialChars,
    /// EnableActiveRegion.
    EnableActiveRegion,
    /// EchoControlCharacters.
    EchoControlCharacters,
    /// OutputMeta.
    OutputMeta,
    /// ByteOriented.
    ByteOriented,
    /// HorizontalScrollMode.
    HorizontalScrollMode,
    /// ShowModeInPrompt.
    ShowModeInPrompt,
    /// MarkModifiedLines.
    MarkModifiedLines,
    /// EnableBracketedPaste.
    EnableBracketedPaste,
    /// EnableMetaKey.
    EnableMetaKey,
    /// EnableKeypad.
    EnableKeypad,
    /// RevertAllAtNewline.
    RevertAllAtNewline,
    /// EraseEmptyLine.
    EraseEmptyLine,
    /// HistoryPreservePoint.
    HistoryPreservePoint,
    /// ShowAllIfAmbiguous.
    ShowAllIfAmbiguous,
    /// ShowAllIfUnmodified.
    ShowAllIfUnmodified,
    /// MenuCompleteDisplayPrefix.
    MenuCompleteDisplayPrefix,
    /// PageCompletions.
    PageCompletions,
    /// ConvertMeta.
    ConvertMeta,
    /// InputMeta.
    InputMeta,
    /// SearchIgnoreCase.
    SearchIgnoreCase,
    /// SushlineViRegisters.
    SushlineViRegisters,
}

impl BoolVariable {
    pub(crate) const COUNT: usize = 22;

    #[cfg(test)]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::BindTtySpecialChars => "bind-tty-special-chars",
            Self::EnableActiveRegion => "enable-active-region",
            Self::EchoControlCharacters => "echo-control-characters",
            Self::OutputMeta => "output-meta",
            Self::ByteOriented => "byte-oriented",
            Self::HorizontalScrollMode => "horizontal-scroll-mode",
            Self::ShowModeInPrompt => "show-mode-in-prompt",
            Self::MarkModifiedLines => "mark-modified-lines",
            Self::EnableBracketedPaste => "enable-bracketed-paste",
            Self::EnableMetaKey => "enable-meta-key",
            Self::EnableKeypad => "enable-keypad",
            Self::RevertAllAtNewline => "revert-all-at-newline",
            Self::EraseEmptyLine => "erase-empty-line",
            Self::HistoryPreservePoint => "history-preserve-point",
            Self::ShowAllIfAmbiguous => "show-all-if-ambiguous",
            Self::ShowAllIfUnmodified => "show-all-if-unmodified",
            Self::MenuCompleteDisplayPrefix => "menu-complete-display-prefix",
            Self::PageCompletions => "page-completions",
            Self::ConvertMeta => "convert-meta",
            Self::InputMeta => "input-meta",
            Self::SearchIgnoreCase => "search-ignore-case",
            Self::SushlineViRegisters => "sushline-vi-registers",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "bind-tty-special-chars" => Self::BindTtySpecialChars,
            "enable-active-region" => Self::EnableActiveRegion,
            "echo-control-characters" => Self::EchoControlCharacters,
            "output-meta" => Self::OutputMeta,
            "byte-oriented" => Self::ByteOriented,
            "horizontal-scroll-mode" => Self::HorizontalScrollMode,
            "show-mode-in-prompt" => Self::ShowModeInPrompt,
            "mark-modified-lines" => Self::MarkModifiedLines,
            "enable-bracketed-paste" => Self::EnableBracketedPaste,
            "enable-meta-key" => Self::EnableMetaKey,
            "enable-keypad" => Self::EnableKeypad,
            "revert-all-at-newline" => Self::RevertAllAtNewline,
            "erase-empty-line" => Self::EraseEmptyLine,
            "history-preserve-point" => Self::HistoryPreservePoint,
            "show-all-if-ambiguous" => Self::ShowAllIfAmbiguous,
            "show-all-if-unmodified" => Self::ShowAllIfUnmodified,
            "menu-complete-display-prefix" => Self::MenuCompleteDisplayPrefix,
            "page-completions" => Self::PageCompletions,
            "convert-meta" => Self::ConvertMeta,
            "input-meta" | "meta-flag" => Self::InputMeta,
            "search-ignore-case" => Self::SearchIgnoreCase,
            "sushline-vi-registers" => Self::SushlineViRegisters,
            _ => return None,
        })
    }

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BellPreferenceWriter {
    BellStyle,
    PreferVisibleBell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BellKind {
    None,
    Audible,
    Visible,
}

/// Variables.
pub struct Variables {
    strings: BTreeMap<String, String>,
    bytes: BTreeMap<String, Vec<u8>>,
    flags: [bool; BoolVariable::COUNT],
    utf8_locale: bool,
    lc_ctype: Option<String>,
    bell_preference_writer: Option<BellPreferenceWriter>,
}

impl Variables {
    /// New.
    pub fn new() -> Self {
        Self::from_maps(BTreeMap::new(), BTreeMap::new())
    }

    /// Defaults for the editor configuration and the process's terminal description.
    ///
    /// Active-region and bracketed-paste default on only when terminfo provides
    /// non-empty clear, standout-on, and standout-reset capabilities. Otherwise
    /// both default off and the active-region color variables are omitted.
    /// Values subsequently inserted (including inputrc settings) override these
    /// defaults.
    pub fn default_for_config(config: &Config) -> Self {
        Self::with_terminal_defaults(config, &default_capabilities())
    }

    fn with_terminal_defaults(config: &Config, terminal: &DefaultCapabilities) -> Self {
        let strings = default_variable_strings(config, terminal);
        let mut bytes = strings
            .iter()
            .map(|(key, value)| (key.clone(), value.as_bytes().to_vec()))
            .collect::<BTreeMap<_, _>>();
        if let Some((region_start, region_end)) = &terminal.active_region_colors {
            bytes.insert(
                "active-region-start-color".to_string(),
                region_start.clone(),
            );
            bytes.insert("active-region-end-color".to_string(), region_end.clone());
        }
        Self::from_maps(strings, bytes)
    }

    fn from_maps(strings: BTreeMap<String, String>, bytes: BTreeMap<String, Vec<u8>>) -> Self {
        let lc_ctype = effective_lc_ctype();
        let mut this = Self {
            strings,
            bytes,
            flags: [false; BoolVariable::COUNT],
            utf8_locale: lc_ctype.as_deref().is_some_and(locale_is_utf8),
            lc_ctype,
            bell_preference_writer: None,
        };
        this.rebuild_flags();
        this
    }

    fn rebuild_flags(&mut self) {
        self.flags = [false; BoolVariable::COUNT];
        for (name, value) in &self.strings {
            if let Some(variable) = BoolVariable::from_name(name) {
                self.flags[variable.index()] = bool_value_is_on(value);
            }
        }
    }

    /// The `history-size` cap, when the stored value names a nonnegative size.
    pub(crate) fn history_size_limit(&self) -> Option<usize> {
        self.get("history-size")
            .and_then(|value| value.parse::<isize>().ok())
            .and_then(|value| (value >= 0).then_some(value as usize))
    }

    /// Get the text view of a value.
    ///
    /// Values inserted with [`Self::insert_bytes`] are decoded lossily: invalid
    /// UTF-8 sequences become U+FFFD. Use [`Self::get_bytes`] for exact bytes.
    pub fn get(&self, name: &str) -> Option<&String> {
        self.strings.get(storage_name(name))
    }

    /// Get the exact stored bytes, including invalid UTF-8.
    pub fn get_bytes(&self, name: &str) -> Option<&Vec<u8>> {
        self.bytes.get(storage_name(name))
    }

    /// Insert, returning the previous value even when written through the other alias.
    pub fn insert(&mut self, name: String, value: String) -> Option<String> {
        let name = storage_name(&name).to_owned();
        self.bytes.insert(name.clone(), value.as_bytes().to_vec());
        if let Some(variable) = BoolVariable::from_name(&name) {
            self.flags[variable.index()] = bool_value_is_on(&value);
        }
        let previous = self.strings.insert(name.clone(), value.clone());
        self.note_bell_preference(&name, &value);
        previous
    }

    // GNU Readline derives both bell variable names from one preference: the
    // most recently written name decides what `ding` does. Writing the
    // preference name also updates the derived `bell-style` view.
    fn note_bell_preference(&mut self, name: &str, value: &str) {
        if name == "bell-style" {
            self.bell_preference_writer = Some(BellPreferenceWriter::BellStyle);
        } else if name == "prefer-visible-bell" {
            self.bell_preference_writer = Some(BellPreferenceWriter::PreferVisibleBell);
            let derived = if bool_value_is_on(value) {
                "visible"
            } else {
                "audible"
            };
            self.strings
                .insert("bell-style".to_owned(), derived.to_owned());
            self.bytes
                .insert("bell-style".to_owned(), derived.as_bytes().to_vec());
        }
    }

    /// Remove a variable and its raw-byte view, if present.
    ///
    /// Flags derived from boolean variables are rebuilt so a removed value
    /// stops affecting behavior; other editor state is unchanged.
    pub(crate) fn remove(&mut self, name: &str) {
        let name = storage_name(name).to_owned();
        self.strings.remove(&name);
        self.bytes.remove(&name);
        if BoolVariable::from_name(&name).is_some() {
            self.rebuild_flags();
        }
        if name == "bell-style" || name == "prefer-visible-bell" {
            // Removing an explicit bell choice reverts to the remaining
            // writer, if any; with neither, the default audible applies.
            if self.bell_preference_writer.is_some_and(|writer| {
                matches!(writer, BellPreferenceWriter::BellStyle) && name == "bell-style"
                    || matches!(writer, BellPreferenceWriter::PreferVisibleBell)
                        && name == "prefer-visible-bell"
            }) {
                self.bell_preference_writer = None;
            }
        }
    }

    /// The effective bell behavior after all `set` directives seen so far.
    pub(crate) fn effective_bell(&self) -> BellKind {
        match self.bell_preference_writer {
            Some(BellPreferenceWriter::PreferVisibleBell) => {
                if self.is_on("prefer-visible-bell") {
                    BellKind::Visible
                } else {
                    BellKind::Audible
                }
            }
            _ => match self
                .get("bell-style")
                .map(String::as_str)
                .unwrap_or("audible")
            {
                "none" | "off" => BellKind::None,
                "visible" => BellKind::Visible,
                _ => BellKind::Audible,
            },
        }
    }

    /// Insert exact bytes and update their lossy UTF-8 text view.
    ///
    /// Invalid sequences are replaced with U+FFFD in [`Self::get`];
    /// [`Self::get_bytes`] returns the original bytes.
    pub fn insert_bytes(&mut self, name: String, value: Vec<u8>) {
        let name = storage_name(&name).to_owned();
        let rendered = String::from_utf8_lossy(&value).into_owned();
        if let Some(variable) = BoolVariable::from_name(&name) {
            self.flags[variable.index()] = bool_value_is_on(&rendered);
        }
        self.bytes.insert(name.clone(), value);
        self.strings.insert(name.clone(), rendered.clone());
        self.note_bell_preference(&name, &rendered);
    }

    /// Contains key.
    pub fn contains_key(&self, name: &str) -> bool {
        self.strings.contains_key(storage_name(name))
    }

    /// Iterate in name order, including both names of the input-meta alias.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        use std::ops::Bound::{Excluded, Included, Unbounded};
        self.strings
            .range::<str, _>((Unbounded, Excluded("meta-flag")))
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .chain(
                self.get("input-meta")
                    .map(|value| ("meta-flag", value.as_str())),
            )
            .chain(
                self.strings
                    .range::<str, _>((Included("meta-flag"), Unbounded))
                    .map(|(name, value)| (name.as_str(), value.as_str())),
            )
    }

    /// An owned string snapshot including both alias names.
    /// Mutating this view does not change the variables; use the setters instead.
    pub fn strings(&self) -> BTreeMap<String, String> {
        self.iter()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    }

    /// An owned raw-byte snapshot including both alias names.
    /// Unlike the lossy UTF-8 string view, this preserves inserted bytes exactly.
    pub fn bytes(&self) -> BTreeMap<String, Vec<u8>> {
        let mut view = self.bytes.clone();
        if let Some(value) = self.get_bytes("input-meta") {
            view.insert("meta-flag".to_owned(), value.clone());
        }
        view
    }

    /// Is on.
    pub fn is_on(&self, name: &str) -> bool {
        if let Some(variable) = BoolVariable::from_name(name) {
            return self.flag(variable);
        }
        self.get(name).is_some_and(|value| bool_value_is_on(value))
    }

    pub(crate) fn flag(&self, variable: BoolVariable) -> bool {
        self.flags[variable.index()]
    }

    pub(crate) fn utf8_locale(&self) -> bool {
        self.utf8_locale
    }

    pub(crate) fn use_utf8_io_defaults(&mut self) {
        self.utf8_locale = true;
        for (name, value) in [
            ("input-meta", "on"),
            ("output-meta", "on"),
            ("convert-meta", "off"),
        ] {
            let _ = self.insert(name.to_owned(), value.to_owned());
        }
    }

    pub(crate) fn lc_ctype(&self) -> Option<&str> {
        self.lc_ctype.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn set_lc_ctype_for_test(&mut self, value: &str) {
        self.lc_ctype = Some(value.to_owned());
        self.utf8_locale = locale_is_utf8(value);
    }

    /// Clear the effective locale value without touching UTF-8 semantics, so
    /// tests can simulate an environment with no `LC_ALL`/`LC_CTYPE`/`LANG`.
    #[cfg(all(
        test,
        not(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "dragonfly",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "windows"
        ))
    ))]
    pub(crate) fn clear_lc_ctype_for_test(&mut self) {
        self.lc_ctype = None;
    }
}

// Only input-meta owns storage and a typed flag. meta-flag is another public
// name for that same value, including raw bytes and lossy string rendering.
fn storage_name(name: &str) -> &str {
    if name == "meta-flag" {
        "input-meta"
    } else {
        name
    }
}

pub(crate) fn bool_value_is_on(value: &str) -> bool {
    value.is_empty() || value.eq_ignore_ascii_case("on") || value == "1"
}

impl Index<&str> for Variables {
    type Output = String;

    fn index(&self, index: &str) -> &Self::Output {
        &self.strings[storage_name(index)]
    }
}

impl Default for Variables {
    fn default() -> Self {
        Self::new()
    }
}

fn default_variable_strings(
    config: &Config,
    terminal: &DefaultCapabilities,
) -> BTreeMap<String, String> {
    let mut variables = BTreeMap::new();
    let locale_meta = locale_uses_meta();
    variables.insert("bind-tty-special-chars".to_string(), "on".to_string());
    if let Some((active_start, active_end)) = &terminal.active_region_colors {
        variables.insert(
            "active-region-start-color".to_string(),
            String::from_utf8_lossy(active_start).into_owned(),
        );
        variables.insert(
            "active-region-end-color".to_string(),
            String::from_utf8_lossy(active_end).into_owned(),
        );
    }
    variables.insert("blink-matching-paren".to_string(), "off".to_string());
    variables.insert("byte-oriented".to_string(), "off".to_string());
    variables.insert("colored-completion-prefix".to_string(), "off".to_string());
    variables.insert("colored-stats".to_string(), "off".to_string());
    variables.insert("completion-ignore-case".to_string(), "off".to_string());
    variables.insert("completion-map-case".to_string(), "off".to_string());
    variables.insert(
        "completion-prefix-display-length".to_string(),
        "0".to_string(),
    );
    variables.insert("disable-completion".to_string(), "off".to_string());
    variables.insert("echo-control-characters".to_string(), "on".to_string());
    variables.insert("erase-empty-line".to_string(), "off".to_string());
    variables.insert(
        "enable-active-region".to_string(),
        if terminal.active_region_colors.is_some() {
            "on"
        } else {
            "off"
        }
        .to_string(),
    );
    variables.insert(
        "enable-bracketed-paste".to_string(),
        if terminal.bracketed_paste {
            "on"
        } else {
            "off"
        }
        .to_string(),
    );
    variables.insert("enable-keypad".to_string(), "off".to_string());
    variables.insert("enable-meta-key".to_string(), "on".to_string());
    variables.insert("expand-tilde".to_string(), "off".to_string());
    variables.insert("force-meta-prefix".to_string(), "off".to_string());
    variables.insert("history-preserve-point".to_string(), "off".to_string());
    variables.insert("horizontal-scroll-mode".to_string(), "off".to_string());
    variables.insert(
        "input-meta".to_string(),
        if locale_meta { "on" } else { "off" }.to_string(),
    );
    variables.insert("mark-directories".to_string(), "on".to_string());
    variables.insert("mark-modified-lines".to_string(), "off".to_string());
    variables.insert("mark-symlinked-directories".to_string(), "off".to_string());
    variables.insert("match-hidden-files".to_string(), "on".to_string());
    variables.insert(
        "menu-complete-display-prefix".to_string(),
        "off".to_string(),
    );
    variables.insert(
        "output-meta".to_string(),
        if locale_meta { "on" } else { "off" }.to_string(),
    );
    variables.insert(
        "print-completions-horizontally".to_string(),
        "off".to_string(),
    );
    variables.insert("page-completions".to_string(), "on".to_string());
    variables.insert("prefer-visible-bell".to_string(), "on".to_string());
    variables.insert("revert-all-at-newline".to_string(), "off".to_string());
    variables.insert("search-ignore-case".to_string(), "off".to_string());
    variables.insert("show-all-if-ambiguous".to_string(), "off".to_string());
    variables.insert("show-all-if-unmodified".to_string(), "off".to_string());
    variables.insert("show-mode-in-prompt".to_string(), "off".to_string());
    variables.insert("skip-completed-text".to_string(), "off".to_string());
    variables.insert("visible-stats".to_string(), "off".to_string());
    variables.insert("bell-style".to_string(), "audible".to_string());
    variables.insert("comment-begin".to_string(), "#".to_string());
    variables.insert("completion-display-width".to_string(), "-1".to_string());
    variables.insert("completion-query-items".to_string(), "100".to_string());
    variables.insert(
        "convert-meta".to_string(),
        if locale_meta { "off" } else { "on" }.to_string(),
    );
    variables.insert(
        "editing-mode".to_string(),
        match config.editing_mode {
            crate::config::EditingMode::Emacs => "emacs",
            crate::config::EditingMode::Vi => "vi",
        }
        .to_string(),
    );
    variables.insert("emacs-mode-string".to_string(), "@".to_string());
    variables.insert("history-size".to_string(), "-1".to_string());
    variables.insert("isearch-terminators".to_string(), "\x1b\n".to_string());
    variables.insert(
        "keymap".to_string(),
        match config.editing_mode {
            crate::config::EditingMode::Emacs => "emacs",
            crate::config::EditingMode::Vi => "vi",
        }
        .to_string(),
    );
    variables.insert(
        "keyseq-timeout".to_string(),
        config.keyseq_timeout_ms.to_string(),
    );
    variables.insert("vi-cmd-mode-string".to_string(), "(cmd)".to_string());
    variables.insert("vi-ins-mode-string".to_string(), "(ins)".to_string());
    variables
}

fn locale_uses_meta() -> bool {
    effective_lc_ctype().as_deref().is_some_and(locale_is_utf8)
}

fn effective_lc_ctype() -> Option<String> {
    let lc_all = std::env::var("LC_ALL").ok();
    let lc_ctype = std::env::var("LC_CTYPE").ok();
    let lang = std::env::var("LANG").ok();
    select_lc_ctype(lc_all.as_deref(), lc_ctype.as_deref(), lang.as_deref()).map(str::to_owned)
}

/// Effective LC_CTYPE value by POSIX precedence: first non-empty of
/// LC_ALL, LC_CTYPE, LANG. Pure helper so precedence is unit-testable
/// without mutating the process environment.
fn select_lc_ctype<'a>(
    lc_all: Option<&'a str>,
    lc_ctype: Option<&'a str>,
    lang: Option<&'a str>,
) -> Option<&'a str> {
    [lc_all, lc_ctype, lang]
        .into_iter()
        .flatten()
        .find(|value| !value.is_empty())
}

fn locale_value_uses_meta(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("utf-8") || lower.contains("utf8")
}

fn locale_is_utf8(value: &str) -> bool {
    locale_value_uses_meta(value) && locale_name_is_available(value)
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd"
))]
fn locale_name_is_available(name: &str) -> bool {
    use std::ffi::CString;
    let Ok(name) = CString::new(name) else {
        return false;
    };
    // Validate the requested locale without changing process-global locale
    // state. If it is unavailable, use the conservative byte path.
    let locale =
        unsafe { libc::newlocale(libc::LC_CTYPE_MASK, name.as_ptr(), std::ptr::null_mut()) };
    if locale.is_null() {
        return false;
    }
    unsafe { libc::freelocale(locale) };
    true
}

#[cfg(target_os = "windows")]
fn locale_name_is_available(name: &str) -> bool {
    crate::locale::LocaleLowercase::new(name).is_some()
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "windows"
)))]
fn locale_name_is_available(_name: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    const BOOL_VARIABLES: &[BoolVariable] = &[
        BoolVariable::BindTtySpecialChars,
        BoolVariable::EnableActiveRegion,
        BoolVariable::EchoControlCharacters,
        BoolVariable::OutputMeta,
        BoolVariable::ByteOriented,
        BoolVariable::HorizontalScrollMode,
        BoolVariable::ShowModeInPrompt,
        BoolVariable::MarkModifiedLines,
        BoolVariable::EnableBracketedPaste,
        BoolVariable::EnableMetaKey,
        BoolVariable::EnableKeypad,
        BoolVariable::RevertAllAtNewline,
        BoolVariable::EraseEmptyLine,
        BoolVariable::HistoryPreservePoint,
        BoolVariable::ShowAllIfAmbiguous,
        BoolVariable::ShowAllIfUnmodified,
        BoolVariable::MenuCompleteDisplayPrefix,
        BoolVariable::PageCompletions,
        BoolVariable::ConvertMeta,
        BoolVariable::InputMeta,
        BoolVariable::SearchIgnoreCase,
        BoolVariable::SushlineViRegisters,
    ];

    #[test]
    fn meta_alias_has_one_storage_key_and_flag() {
        let mut variables =
            Variables::with_terminal_defaults(&Config::default(), &DefaultCapabilities::default());
        assert!(variables.strings.contains_key("input-meta"));
        assert!(variables.bytes.contains_key("input-meta"));
        assert!(!variables.strings.contains_key("meta-flag"));
        assert!(!variables.bytes.contains_key("meta-flag"));
        assert_eq!(
            BoolVariable::from_name("meta-flag"),
            Some(BoolVariable::InputMeta)
        );
        for name in ["input-meta", "meta-flag"] {
            variables.insert(name.into(), "on".into());
            assert!(variables.flag(BoolVariable::InputMeta));
            variables.insert_bytes(name.into(), b"off".to_vec());
            assert!(!variables.flag(BoolVariable::InputMeta));
            variables.rebuild_flags();
            assert!(!variables.flag(BoolVariable::InputMeta));
            assert!(!variables.strings.contains_key("meta-flag"));
            assert!(!variables.bytes.contains_key("meta-flag"));
        }
    }

    #[test]
    fn terminal_capabilities_control_active_region_and_paste_defaults() {
        let config = Config::default();
        let unavailable =
            Variables::with_terminal_defaults(&config, &DefaultCapabilities::default());
        assert!(!unavailable.is_on("enable-active-region"));
        assert!(!unavailable.is_on("enable-bracketed-paste"));
        assert!(!unavailable.contains_key("active-region-start-color"));
        assert!(!unavailable.contains_key("active-region-end-color"));
        assert!(unavailable.get_bytes("active-region-start-color").is_none());
        assert!(unavailable.get_bytes("active-region-end-color").is_none());

        let available = Variables::with_terminal_defaults(
            &config,
            &DefaultCapabilities {
                bracketed_paste: true,
                active_region_colors: Some((b"<standout>".to_vec(), b"<reset>".to_vec())),
                auto_wrap: true,
            },
        );
        assert!(available.is_on("enable-active-region"));
        assert!(available.is_on("enable-bracketed-paste"));
        assert_eq!(
            available
                .get("active-region-start-color")
                .map(String::as_str),
            Some("<standout>")
        );
        assert_eq!(
            available.get("active-region-end-color").map(String::as_str),
            Some("<reset>")
        );
        assert_eq!(
            available.get_bytes("active-region-start-color"),
            Some(&b"<standout>".to_vec())
        );
        assert_eq!(
            available.get_bytes("active-region-end-color"),
            Some(&b"<reset>".to_vec())
        );
    }

    #[test]
    fn explicit_terminal_variable_overrides_survive_capability_defaults() {
        let config = Config::default();
        let mut unavailable =
            Variables::with_terminal_defaults(&config, &DefaultCapabilities::default());
        unavailable.insert("enable-active-region".to_string(), "on".to_string());
        unavailable.insert("enable-bracketed-paste".to_string(), "on".to_string());
        unavailable.insert("active-region-start-color".to_string(), "start".to_string());
        unavailable.insert("active-region-end-color".to_string(), "end".to_string());
        assert!(unavailable.is_on("enable-active-region"));
        assert!(unavailable.is_on("enable-bracketed-paste"));
        assert_eq!(
            unavailable.get_bytes("active-region-start-color"),
            Some(&b"start".to_vec())
        );
        assert_eq!(
            unavailable.get_bytes("active-region-end-color"),
            Some(&b"end".to_vec())
        );

        unavailable.insert("enable-active-region".to_string(), "off".to_string());
        unavailable.insert("enable-bracketed-paste".to_string(), "off".to_string());
        assert!(!unavailable.is_on("enable-active-region"));
        assert!(!unavailable.is_on("enable-bracketed-paste"));
    }

    #[test]
    fn bool_flags_match_string_lookup_and_update_on_insert() {
        let mut variables = Variables::default_for_config(&Config::default());
        for variable in BOOL_VARIABLES {
            assert_eq!(
                variables.flag(*variable),
                variables.is_on(variable.name()),
                "{}",
                variable.name()
            );
        }

        for variable in BOOL_VARIABLES {
            variables.insert(variable.name().to_string(), "on".to_string());
            assert!(variables.flag(*variable), "{}", variable.name());
            assert_eq!(variables.flag(*variable), variables.is_on(variable.name()));

            variables.insert(variable.name().to_string(), "off".to_string());
            assert!(!variables.flag(*variable), "{}", variable.name());
            assert_eq!(variables.flag(*variable), variables.is_on(variable.name()));

            variables.insert(variable.name().to_string(), "1".to_string());
            assert!(variables.flag(*variable), "{}", variable.name());
            assert_eq!(variables.flag(*variable), variables.is_on(variable.name()));
        }
    }

    #[test]
    fn bool_truth_is_unified_and_insert_bytes_converges() {
        let mut variables = Variables::default_for_config(&Config::default());
        // Direct-insert truth must match the inputrc normalize rule
        // (empty/ON/1 are on, anything else is off).
        for (value, expected) in [
            ("on", true),
            ("ON", true),
            ("On", true),
            ("1", true),
            ("", true),
            ("off", false),
            ("OFF", false),
            ("0", false),
            ("maybe", false),
        ] {
            variables.insert(
                BoolVariable::SearchIgnoreCase.name().to_string(),
                value.to_string(),
            );
            assert_eq!(
                variables.is_on(BoolVariable::SearchIgnoreCase.name()),
                expected,
                "insert({value:?})"
            );
            assert_eq!(
                variables.flag(BoolVariable::SearchIgnoreCase),
                expected,
                "flag({value:?})"
            );
            // Strings and bytes views stay converged through insert.
            assert_eq!(
                variables.get_bytes(BoolVariable::SearchIgnoreCase.name()),
                Some(&value.as_bytes().to_vec()),
                "bytes({value:?})"
            );
        }
        // Non-cached booleans share the same predicate via is_on.
        variables.insert("blink-matching-paren".to_string(), "ON".to_string());
        assert!(variables.is_on("blink-matching-paren"));
        variables.insert("blink-matching-paren".to_string(), String::new());
        assert!(variables.is_on("blink-matching-paren"));

        // insert_bytes must converge strings, bytes, and flags together.
        variables.insert_bytes(
            BoolVariable::SearchIgnoreCase.name().to_string(),
            b"on".to_vec(),
        );
        assert!(variables.is_on(BoolVariable::SearchIgnoreCase.name()));
        assert!(variables.flag(BoolVariable::SearchIgnoreCase));
        assert_eq!(
            variables.get(BoolVariable::SearchIgnoreCase.name()),
            Some(&"on".to_string())
        );
        assert_eq!(
            variables.get_bytes(BoolVariable::SearchIgnoreCase.name()),
            Some(&b"on".to_vec())
        );
        variables.insert_bytes(
            BoolVariable::SearchIgnoreCase.name().to_string(),
            b"off".to_vec(),
        );
        assert!(!variables.is_on(BoolVariable::SearchIgnoreCase.name()));
        // Byte-backed variables stay visible to both maps.
        variables.insert_bytes("isearch-terminators".to_string(), b"z".to_vec());
        assert_eq!(variables.get("isearch-terminators"), Some(&"z".to_string()));
        assert_eq!(
            variables.get_bytes("isearch-terminators"),
            Some(&b"z".to_vec())
        );
    }

    #[test]
    fn unavailable_utf8_named_locale_does_not_enable_utf8_semantics() {
        let unavailable = format!("sushline-invalid-{}.UTF-8", std::process::id());
        assert!(!locale_is_utf8(&unavailable));
        if locale_name_is_available("C.UTF-8") {
            assert!(locale_is_utf8("C.UTF-8"));
        }
    }

    #[test]
    fn lc_all_c_wins_over_lang_utf8_for_meta_defaults() {
        let selected = select_lc_ctype(Some("C"), None, Some("en_US.UTF-8"));
        assert_eq!(selected, Some("C"));
        assert!(!selected.map(locale_value_uses_meta).unwrap_or(false));
    }

    #[test]
    fn empty_lc_all_falls_through_to_lang_utf8_for_meta_defaults() {
        let selected = select_lc_ctype(Some(""), None, Some("en_US.UTF-8"));
        assert_eq!(selected, Some("en_US.UTF-8"));
        assert!(selected.map(locale_value_uses_meta).unwrap_or(false));
    }
}
