mod commands;
mod emacs;
mod parse;
mod vi;
use std::borrow::{Borrow, Cow};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Bound::{Excluded, Unbounded};

pub(crate) use commands::{
    BIND_FUNCTION_NAMES, SUSHLINE_VI_REGISTER_COMMAND, bind_function_names,
    canonical_bind_function_name, is_bindable_function_name_with_registers,
};
use parse::{parse_named_keyseq, parse_quoted_keyseq};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
/// Identity of a built-in keymap or an editor-local custom map.
pub enum KeyMapName {
    /// Emacs.
    Emacs,
    /// EmacsStandard.
    EmacsStandard,
    /// EmacsMeta.
    EmacsMeta,
    /// EmacsCtlx.
    EmacsCtlx,
    /// Vi.
    Vi,
    /// ViCommand.
    ViCommand,
    /// ViInsert.
    ViInsert,
    /// A case-sensitive name. Constructing this value does not register it.
    Custom(String),
}

impl KeyMapName {
    /// Parse a built-in name or alias, ignoring ASCII case.
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "emacs" => Some(Self::Emacs),
            "emacs-standard" => Some(Self::EmacsStandard),
            "emacs-meta" => Some(Self::EmacsMeta),
            "emacs-ctlx" => Some(Self::EmacsCtlx),
            "vi" => Some(Self::Vi),
            "vi-move" | "vi-command" => Some(Self::ViCommand),
            "vi-insert" => Some(Self::ViInsert),
            _ => None,
        }
    }

    /// Canonical.
    pub fn canonical(self) -> Self {
        match self {
            Self::Emacs => Self::EmacsStandard,
            Self::Vi => Self::ViCommand,
            other => other,
        }
    }

    // Named Emacs submaps are views into the one standard-map binding store.
    fn storage(&self) -> (&Self, &'static [u8]) {
        match self {
            Self::Emacs => (&Self::EmacsStandard, b""),
            Self::EmacsMeta => (&Self::EmacsStandard, b"\x1b"),
            Self::EmacsCtlx => (&Self::EmacsStandard, b"\x18"),
            Self::Vi => (&Self::ViCommand, b""),
            map => (map, b""),
        }
    }

    /// Return the built-in spelling or registered custom name.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Emacs => "emacs",
            Self::EmacsStandard => "emacs-standard",
            Self::EmacsMeta => "emacs-meta",
            Self::EmacsCtlx => "emacs-ctlx",
            Self::Vi => "vi",
            Self::ViCommand => "vi-command",
            Self::ViInsert => "vi-insert",
            Self::Custom(name) => name,
        }
    }

    /// The name GNU Readline reports for this map in the `keymap` variable.
    pub fn variable_name(&self) -> &str {
        match self {
            Self::Emacs | Self::EmacsStandard => "emacs",
            Self::EmacsMeta => "emacs-meta",
            Self::EmacsCtlx => "emacs-ctlx",
            Self::Vi | Self::ViCommand => "vi",
            Self::ViInsert => "vi-insert",
            Self::Custom(name) => name,
        }
    }
}

/// An invalid custom keymap registration, removal, or reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyMapError {
    /// The name is empty or contains whitespace or control characters.
    InvalidName(String),
    /// The name is a built-in name or alias (case-insensitive).
    ReservedName(String),
    /// This editor already has a custom map with this name.
    DuplicateName(String),
    /// This editor has no custom map with this name.
    UnknownName(String),
    /// Built-in maps cannot be removed.
    CannotRemoveBuiltIn(String),
}

impl fmt::Display for KeyMapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(name) => write!(f, "invalid keymap name {name:?}"),
            Self::ReservedName(name) => write!(f, "reserved keymap name {name:?}"),
            Self::DuplicateName(name) => write!(f, "duplicate keymap name {name:?}"),
            Self::UnknownName(name) => write!(f, "unknown keymap name {name:?}"),
            Self::CannotRemoveBuiltIn(name) => {
                write!(f, "built-in keymap {name:?} cannot be removed")
            }
        }
    }
}

impl std::error::Error for KeyMapError {}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
/// A raw-byte key sequence used as a key-binding identity.
pub struct KeySequence(Vec<u8>);

impl KeySequence {
    /// Construct a sequence from its raw input bytes.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// Return the raw input bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// Parse an inputrc-style quoted or named key sequence.
    pub fn parse(value: &str) -> Result<Self, String> {
        Self::parse_with_meta(value, true)
    }

    /// Parse a key sequence the way GNU parses `bind -r` arguments.
    ///
    /// Either a double-quoted inputrc key (`"\\C-a"`) or a bare escape
    /// sequence (`\\C-a`) reads as escape sequences; anything else reads as
    /// literal bytes, so key names such as `C-a` never expand here. This
    /// mirrors GNU Readline, where the quoted and bare escape forms of
    /// `bind -r` remove a control binding while key names and other
    /// spellings succeed silently when nothing is bound.
    pub fn parse_keyseq(value: &str) -> Result<Self, String> {
        Self::parse_keyseq_with_meta(value, true)
    }

    /// Parse a key sequence the way GNU parses `bind -r` arguments,
    /// honoring `convert-meta`.
    ///
    /// This shares the `parse_keyseq` grammar (quoted or bare escape
    /// sequences read as escapes, anything else as literal bytes) while
    /// letting the `-r` boundary choose the Meta encoding: `true` keeps
    /// the historical ESC prefix, `false` targets raw high-bit bytes.
    pub fn parse_keyseq_with_meta(value: &str, meta_prefix: bool) -> Result<Self, String> {
        if value.starts_with('"') && value.ends_with('"') && value.len() >= 2 {
            return parse_quoted_keyseq(&value[1..value.len() - 1], meta_prefix).map(Self);
        }
        parse_quoted_keyseq(value, meta_prefix).map(Self)
    }

    /// Parse with meta.
    pub fn parse_with_meta(value: &str, meta_prefix: bool) -> Result<Self, String> {
        if value.starts_with('"') && value.ends_with('"') && value.len() >= 2 {
            return parse_quoted_keyseq(&value[1..value.len() - 1], meta_prefix).map(Self);
        }
        parse_named_keyseq(value, meta_prefix).map(Self)
    }

    /// Display inputrc.
    pub fn display_inputrc(&self) -> String {
        format!("\"{}\"", self.display_inputrc_body())
    }

    /// Display inputrc body.
    pub fn display_inputrc_body(&self) -> String {
        let mut out = String::new();
        for b in &self.0 {
            match *b {
                0x00 => out.push_str("\\C-@"),
                b'\n' => out.push_str("\\C-j"),
                b'\r' => out.push_str("\\C-m"),
                b'\t' => out.push_str("\\C-i"),
                0x1b => out.push_str("\\e"),
                0x1c => out.push_str("\\C-\\\\"),
                0x1d => out.push_str("\\C-]"),
                0x1e => out.push_str("\\C-^"),
                0x1f => out.push_str("\\C-_"),
                0x7f => out.push_str("\\C-?"),
                0x01..=0x1a => {
                    out.push_str("\\C-");
                    out.push((b + b'a' - 1) as char);
                }
                0x80..=0xff => out.push_str(&format!("\\{b:03o}")),
                b'\\' => out.push_str("\\\\"),
                b'"' => out.push_str("\\\""),
                0x20..=0x7e => out.push(*b as char),
            }
        }
        out
    }
}

impl Borrow<[u8]> for KeySequence {
    fn borrow(&self) -> &[u8] {
        self.bytes()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
/// A built-in editor command that can be bound directly to a key sequence.
///
/// [`Self::as_str`] returns its Readline-style function name.
pub enum EditCommand {
    /// Abort.
    Abort,
    /// AcceptLine.
    AcceptLine,
    /// BackwardChar.
    BackwardChar,
    /// BackwardDeleteChar.
    BackwardDeleteChar,
    /// BackwardKillLine.
    BackwardKillLine,
    /// BackwardKillWord.
    BackwardKillWord,
    /// BackwardWord.
    BackwardWord,
    /// CapitalizeWord.
    CapitalizeWord,
    /// BeginningOfLine.
    BeginningOfLine,
    /// CallLastKbdMacro.
    CallLastKbdMacro,
    /// ClearScreen.
    ClearScreen,
    /// CopyRegionAsKill.
    CopyRegionAsKill,
    /// DeleteChar.
    DeleteChar,
    /// DeleteHorizontalSpace.
    DeleteHorizontalSpace,
    /// DigitArgument.
    DigitArgument,
    /// DowncaseWord.
    DowncaseWord,
    /// EndKbdMacro.
    EndKbdMacro,
    /// EndOfLine.
    EndOfLine,
    /// ExchangePointAndMark.
    ExchangePointAndMark,
    /// ForwardChar.
    ForwardChar,
    /// ForwardWord.
    ForwardWord,
    /// HistoryBeginning.
    HistoryBeginning,
    /// HistoryEnd.
    HistoryEnd,
    /// HistorySearchBackward.
    HistorySearchBackward,
    /// HistorySearchForward.
    HistorySearchForward,
    /// KillLine.
    KillLine,
    /// KillRegion.
    KillRegion,
    /// KillWholeLine.
    KillWholeLine,
    /// KillWord.
    KillWord,
    /// UniversalArgument.
    UniversalArgument,
    /// UnixLineDiscard.
    UnixLineDiscard,
    /// UnixWordRubout.
    UnixWordRubout,
    /// ViAppendEol.
    ViAppendEol,
    /// ViAppendMode.
    ViAppendMode,
    /// ViInsertBeg.
    ViInsertBeg,
    /// ViInsertionMode.
    ViInsertionMode,
    /// ViMovementMode.
    ViMovementMode,
    /// NextHistory.
    NextHistory,
    /// PreviousHistory.
    PreviousHistory,
    /// QuotedInsert.
    QuotedInsert,
    /// ReverseSearchHistory.
    ReverseSearchHistory,
    /// RevertLine.
    RevertLine,
    /// SelfInsert.
    SelfInsert,
    /// SetMark.
    SetMark,
    /// PrintLastKbdMacro.
    PrintLastKbdMacro,
    /// StartKbdMacro.
    StartKbdMacro,
    /// TabComplete.
    TabComplete,
    /// TransposeChars.
    TransposeChars,
    /// TransposeWords.
    TransposeWords,
    /// Undo.
    Undo,
    /// UpcaseWord.
    UpcaseWord,
    /// Yank.
    Yank,
    /// YankPop.
    YankPop,
    /// Eof.
    Eof,
    /// PrefixMeta.
    PrefixMeta,
    /// Unknown.
    Unknown,
}

impl EditCommand {
    /// All built-in editor commands represented by this enum.
    pub const ALL: &'static [Self] = &[
        Self::Abort,
        Self::AcceptLine,
        Self::BackwardChar,
        Self::BackwardDeleteChar,
        Self::BackwardKillLine,
        Self::BackwardKillWord,
        Self::BackwardWord,
        Self::CapitalizeWord,
        Self::BeginningOfLine,
        Self::CallLastKbdMacro,
        Self::ClearScreen,
        Self::CopyRegionAsKill,
        Self::DeleteChar,
        Self::DeleteHorizontalSpace,
        Self::DigitArgument,
        Self::DowncaseWord,
        Self::EndKbdMacro,
        Self::EndOfLine,
        Self::ExchangePointAndMark,
        Self::ForwardChar,
        Self::ForwardWord,
        Self::HistoryBeginning,
        Self::HistoryEnd,
        Self::HistorySearchBackward,
        Self::HistorySearchForward,
        Self::KillLine,
        Self::KillRegion,
        Self::KillWholeLine,
        Self::KillWord,
        Self::UniversalArgument,
        Self::UnixLineDiscard,
        Self::UnixWordRubout,
        Self::ViAppendEol,
        Self::ViAppendMode,
        Self::ViInsertBeg,
        Self::ViInsertionMode,
        Self::ViMovementMode,
        Self::NextHistory,
        Self::PreviousHistory,
        Self::QuotedInsert,
        Self::ReverseSearchHistory,
        Self::RevertLine,
        Self::SelfInsert,
        Self::SetMark,
        Self::PrintLastKbdMacro,
        Self::StartKbdMacro,
        Self::TabComplete,
        Self::TransposeChars,
        Self::TransposeWords,
        Self::Undo,
        Self::UpcaseWord,
        Self::Yank,
        Self::YankPop,
        Self::Eof,
        Self::PrefixMeta,
    ];

    /// Parse.
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "abort" => Self::Abort,
            "accept-line" => Self::AcceptLine,
            "backward-char" => Self::BackwardChar,
            "backward-delete-char" => Self::BackwardDeleteChar,
            "backward-kill-line" => Self::BackwardKillLine,
            "backward-kill-word" => Self::BackwardKillWord,
            "backward-word" => Self::BackwardWord,
            "capitalize-word" => Self::CapitalizeWord,
            "beginning-of-line" => Self::BeginningOfLine,
            "call-last-kbd-macro" => Self::CallLastKbdMacro,
            "clear-screen" => Self::ClearScreen,
            "copy-region-as-kill" => Self::CopyRegionAsKill,
            "delete-char" => Self::DeleteChar,
            "delete-horizontal-space" => Self::DeleteHorizontalSpace,
            "digit-argument" => Self::DigitArgument,
            "downcase-word" => Self::DowncaseWord,
            "end-kbd-macro" => Self::EndKbdMacro,
            "end-of-file" => Self::Eof,
            "end-of-line" => Self::EndOfLine,
            "exchange-point-and-mark" => Self::ExchangePointAndMark,
            "forward-char" => Self::ForwardChar,
            "forward-word" => Self::ForwardWord,
            "beginning-of-history" => Self::HistoryBeginning,
            "end-of-history" => Self::HistoryEnd,
            "history-search-backward" => Self::HistorySearchBackward,
            "history-search-forward" => Self::HistorySearchForward,
            "kill-line" => Self::KillLine,
            "kill-region" => Self::KillRegion,
            "kill-whole-line" => Self::KillWholeLine,
            "kill-word" => Self::KillWord,
            "universal-argument" => Self::UniversalArgument,
            "unix-line-discard" => Self::UnixLineDiscard,
            "unix-word-rubout" => Self::UnixWordRubout,
            "vi-append-eol" => Self::ViAppendEol,
            "vi-append-mode" => Self::ViAppendMode,
            "vi-insert-beg" => Self::ViInsertBeg,
            "vi-insertion-mode" => Self::ViInsertionMode,
            "vi-movement-mode" => Self::ViMovementMode,
            "next-history" => Self::NextHistory,
            "previous-history" => Self::PreviousHistory,
            "quoted-insert" => Self::QuotedInsert,
            "reverse-search-history" => Self::ReverseSearchHistory,
            "revert-line" => Self::RevertLine,
            "self-insert" => Self::SelfInsert,
            "set-mark" => Self::SetMark,
            "print-last-kbd-macro" => Self::PrintLastKbdMacro,
            "prefix-meta" => Self::PrefixMeta,
            "start-kbd-macro" => Self::StartKbdMacro,
            "complete" => Self::TabComplete,
            "transpose-chars" => Self::TransposeChars,
            "transpose-words" => Self::TransposeWords,
            "undo" => Self::Undo,
            "upcase-word" => Self::UpcaseWord,
            "yank" => Self::Yank,
            "yank-pop" => Self::YankPop,
            _ => return None,
        })
    }

    /// As str.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Abort => "abort",
            Self::AcceptLine => "accept-line",
            Self::BackwardChar => "backward-char",
            Self::BackwardDeleteChar => "backward-delete-char",
            Self::BackwardKillLine => "backward-kill-line",
            Self::BackwardKillWord => "backward-kill-word",
            Self::BackwardWord => "backward-word",
            Self::CapitalizeWord => "capitalize-word",
            Self::BeginningOfLine => "beginning-of-line",
            Self::CallLastKbdMacro => "call-last-kbd-macro",
            Self::ClearScreen => "clear-screen",
            Self::CopyRegionAsKill => "copy-region-as-kill",
            Self::DeleteChar => "delete-char",
            Self::DeleteHorizontalSpace => "delete-horizontal-space",
            Self::DigitArgument => "digit-argument",
            Self::DowncaseWord => "downcase-word",
            Self::EndKbdMacro => "end-kbd-macro",
            Self::EndOfLine => "end-of-line",
            Self::ExchangePointAndMark => "exchange-point-and-mark",
            Self::ForwardChar => "forward-char",
            Self::ForwardWord => "forward-word",
            Self::HistoryBeginning => "beginning-of-history",
            Self::HistoryEnd => "end-of-history",
            Self::HistorySearchBackward => "history-search-backward",
            Self::HistorySearchForward => "history-search-forward",
            Self::KillLine => "kill-line",
            Self::KillRegion => "kill-region",
            Self::KillWholeLine => "kill-whole-line",
            Self::KillWord => "kill-word",
            Self::UniversalArgument => "universal-argument",
            Self::UnixLineDiscard => "unix-line-discard",
            Self::UnixWordRubout => "unix-word-rubout",
            Self::ViAppendEol => "vi-append-eol",
            Self::ViAppendMode => "vi-append-mode",
            Self::ViInsertBeg => "vi-insert-beg",
            Self::ViInsertionMode => "vi-insertion-mode",
            Self::ViMovementMode => "vi-movement-mode",
            Self::NextHistory => "next-history",
            Self::PreviousHistory => "previous-history",
            Self::QuotedInsert => "quoted-insert",
            Self::ReverseSearchHistory => "reverse-search-history",
            Self::RevertLine => "revert-line",
            Self::SelfInsert => "self-insert",
            Self::SetMark => "set-mark",
            Self::PrintLastKbdMacro => "print-last-kbd-macro",
            Self::StartKbdMacro => "start-kbd-macro",
            Self::TabComplete => "complete",
            Self::TransposeChars => "transpose-chars",
            Self::TransposeWords => "transpose-words",
            Self::Undo => "undo",
            Self::UpcaseWord => "upcase-word",
            Self::Yank => "yank",
            Self::YankPop => "yank-pop",
            Self::Eof => "end-of-file",
            Self::PrefixMeta => "prefix-meta",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// The target of a key binding.
///
/// `BindApi` returns this value for typed binding inspection. An unbound key
/// has no `KeyBinding` and is represented by `None`.
pub enum KeyBinding {
    /// Invoke a built-in editor command.
    Command(EditCommand),
    /// Invoke a named Readline-style command.
    NamedCommand(String),
    /// Insert the macro's raw bytes as input.
    Macro(Vec<u8>),
    /// Invoke an application command registered by the embedder.
    ApplicationCommand(String),
}

#[derive(Debug, Clone)]
/// Key bindings with named Emacs submap views.
///
/// `EmacsMeta` and `EmacsCtlx` address standard-map bindings after an ESC or
/// C-x prefix. Binding, querying, or removing through either view changes the
/// same binding; user-override protection also uses that single identity.
pub struct KeyMap {
    maps: BTreeMap<KeyMapName, MapBindings>,
    current: KeyMapName,
    bind_target: KeyMapName,
}

#[derive(Debug, Clone)]
struct MapBindings {
    // Always a built-in root, even when the map has a custom identity.
    base: KeyMapName,
    bindings: BTreeMap<KeySequence, KeyBinding>,
    user_keys: BTreeSet<KeySequence>,
}

impl MapBindings {
    fn empty(base: KeyMapName) -> Self {
        Self {
            base,
            bindings: BTreeMap::new(),
            user_keys: BTreeSet::new(),
        }
    }

    fn copy_view(&self, prefix: &[u8]) -> Self {
        if prefix.is_empty() {
            return self.clone();
        }
        let relative = |seq: &KeySequence| {
            seq.bytes()
                .strip_prefix(prefix)
                .map(|bytes| KeySequence::new(bytes.to_vec()))
        };
        Self {
            base: self.base.clone(),
            bindings: self
                .bindings
                .iter()
                .filter_map(|(seq, binding)| relative(seq).map(|seq| (seq, binding.clone())))
                .collect(),
            user_keys: self.user_keys.iter().filter_map(relative).collect(),
        }
    }
}

impl Default for KeyMap {
    fn default() -> Self {
        Self {
            maps: [
                KeyMapName::EmacsStandard,
                KeyMapName::ViInsert,
                KeyMapName::ViCommand,
            ]
            .into_iter()
            .map(|name| (name.clone(), MapBindings::empty(name)))
            .collect(),
            current: KeyMapName::EmacsStandard,
            bind_target: KeyMapName::EmacsStandard,
        }
    }
}

impl KeyMap {
    pub(crate) fn register(
        &mut self,
        name: String,
        source: Option<&KeyMapName>,
    ) -> Result<KeyMapName, KeyMapError> {
        validate_custom_name(&name)?;
        let name = KeyMapName::Custom(name);
        if self.maps.contains_key(&name) {
            return Err(KeyMapError::DuplicateName(name.as_str().to_owned()));
        }
        let map = if let Some(source) = source {
            self.validate(source)?;
            let (root, prefix) = source.storage();
            self.maps[root].copy_view(prefix)
        } else {
            MapBindings::empty(KeyMapName::EmacsStandard)
        };
        self.maps.insert(name.clone(), map);
        Ok(name)
    }

    pub(crate) fn validate(&self, name: &KeyMapName) -> Result<(), KeyMapError> {
        if let KeyMapName::Custom(text) = name {
            validate_custom_name(text)?;
            if !self.maps.contains_key(name) {
                return Err(KeyMapError::UnknownName(text.clone()));
            }
        }
        Ok(())
    }

    pub(crate) fn remove_custom(&mut self, name: &KeyMapName) -> Result<KeyMapName, KeyMapError> {
        self.validate(name)?;
        let KeyMapName::Custom(_) = name else {
            return Err(KeyMapError::CannotRemoveBuiltIn(name.as_str().to_owned()));
        };
        let removed = self.maps.remove(name).expect("validated custom keymap");
        let fallback = removed.base;
        if self.current == *name {
            self.current = fallback.clone();
        }
        if self.bind_target == *name {
            self.bind_target = fallback.clone();
        }
        Ok(fallback)
    }

    pub fn current(&self) -> &KeyMapName {
        &self.current
    }

    pub fn set_current(&mut self, name: KeyMapName) {
        let canonical = name.canonical();
        self.current = canonical.clone();
        self.bind_target = canonical;
    }

    pub(crate) fn bind_target(&self) -> &KeyMapName {
        &self.bind_target
    }

    pub(crate) fn set_bind_target(&mut self, name: KeyMapName) {
        self.bind_target = name.canonical();
    }

    /// The built-in identity for compatibility configuration and mode checks.
    pub fn builtin_map(&self, name: &KeyMapName) -> KeyMapName {
        match name {
            KeyMapName::Custom(_) => self.maps[name].base.clone(),
            other => other.clone().canonical(),
        }
    }

    pub fn current_builtin(&self) -> KeyMapName {
        self.builtin_map(self.current())
    }

    /// Low-level binding used for built-in defaults and terminal-special refreshes.
    pub fn bind(&mut self, map: &KeyMapName, key: KeySequence, binding: KeyBinding) {
        self.write_binding(map, key, binding, false);
    }

    pub(crate) fn bind_user(&mut self, map: &KeyMapName, key: KeySequence, binding: KeyBinding) {
        self.write_binding(map, key, binding, true);
    }

    fn write_binding(
        &mut self,
        map: &KeyMapName,
        key: KeySequence,
        binding: KeyBinding,
        user: bool,
    ) {
        let (root, prefix) = map.storage();
        let map = self.maps.get_mut(root).expect("registered keymap");
        let key = if prefix.is_empty() {
            key
        } else {
            KeySequence::new([prefix, key.bytes()].concat())
        };
        if user {
            map.user_keys.insert(key.clone());
        }
        map.bindings.insert(key, binding);
    }

    /// Whether the key was explicitly bound or unbound by the user in this map.
    pub(crate) fn is_user_binding(&self, map: &KeyMapName, key: &KeySequence) -> bool {
        let (root, prefix) = map.storage();
        self.maps[root]
            .user_keys
            .contains(prefixed_key(prefix, key.bytes()).as_ref())
    }

    pub fn lookup(&self, map: &KeyMapName, key: &[u8]) -> Option<&KeyBinding> {
        let (root, prefix) = map.storage();
        self.maps[root]
            .bindings
            .get(prefixed_key(prefix, key).as_ref())
    }

    pub fn has_prefix(&self, map: &KeyMapName, bytes: &[u8]) -> bool {
        let (root, prefix) = map.storage();
        let key = prefixed_key(prefix, bytes);
        self.maps[root]
            .bindings
            .range::<[u8], _>((Excluded(key.as_ref()), Unbounded))
            .next()
            .is_some_and(|(seq, _)| seq.bytes().starts_with(key.as_ref()))
    }

    /// Longest matching nonempty prefix, with a length relative to the requested map.
    /// An empty binding (including a submap root fallback) consumes no input.
    pub fn longest_matching_prefix(
        &self,
        map: &KeyMapName,
        bytes: &[u8],
    ) -> Option<(usize, &KeyBinding)> {
        let (root, prefix) = map.storage();
        let key = prefixed_key(prefix, bytes);
        let bindings = &self.maps[root].bindings;
        (prefix.len() + 1..=key.len()).rev().find_map(|len| {
            bindings
                .get(&key[..len])
                .map(|binding| (len - prefix.len(), binding))
        })
    }

    pub fn bindings_for_command_name_in_map(
        &self,
        map: &KeyMapName,
        command: &str,
    ) -> Vec<KeySequence> {
        self.iter_map(map)
            .filter_map(|(seq, binding)| binding_matches(binding, command).then_some(seq))
            .collect()
    }

    /// Explicit removal, protected from terminal-special refreshes even if absent.
    pub fn unbind_key(&mut self, map: &KeyMapName, key: &KeySequence) -> Option<KeyBinding> {
        let (root, prefix) = map.storage();
        let map = self.maps.get_mut(root).expect("registered keymap");
        let key = prefixed_key(prefix, key.bytes());
        let removed = map.bindings.remove(key.as_ref());
        map.user_keys.insert(KeySequence::new(key.into_owned()));
        removed
    }

    pub fn unbind_command_in_map(&mut self, map: &KeyMapName, command: &str) -> usize {
        let (root, prefix) = map.storage();
        let map = self.maps.get_mut(root).expect("registered keymap");
        let before = map.bindings.len();
        map.bindings.retain(|seq, binding| {
            let remove = seq.bytes().starts_with(prefix) && binding_matches(binding, command);
            if remove {
                map.user_keys.insert(seq.clone());
            }
            !remove
        });
        before - map.bindings.len()
    }

    #[cfg(test)]
    fn iter(&self) -> impl Iterator<Item = (&KeyMapName, &KeySequence, &KeyBinding)> {
        self.maps.iter().flat_map(|(name, map)| {
            map.bindings
                .iter()
                .map(move |(seq, binding)| (name, seq, binding))
        })
    }

    /// Iterate a map view. The prefix's own fallback appears as an empty sequence.
    pub fn iter_map(&self, map: &KeyMapName) -> impl Iterator<Item = (KeySequence, &KeyBinding)> {
        let (root, prefix) = map.storage();
        self.maps[root]
            .bindings
            .iter()
            .filter_map(move |(seq, binding)| {
                seq.bytes()
                    .strip_prefix(prefix)
                    .map(|bytes| (KeySequence::new(bytes.to_vec()), binding))
            })
    }
}

fn validate_custom_name(name: &str) -> Result<(), KeyMapError> {
    if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        Err(KeyMapError::InvalidName(name.to_owned()))
    } else if KeyMapName::parse(name).is_some() {
        Err(KeyMapError::ReservedName(name.to_owned()))
    } else {
        Ok(())
    }
}

fn prefixed_key<'a>(prefix: &[u8], key: &'a [u8]) -> Cow<'a, [u8]> {
    if prefix.is_empty() {
        key.into()
    } else {
        [prefix, key].concat().into()
    }
}

fn binding_matches(binding: &KeyBinding, command: &str) -> bool {
    match binding {
        KeyBinding::Command(bound) => command_name_matches(bound.as_str(), command),
        KeyBinding::NamedCommand(bound) => command_name_matches(bound, command),
        _ => false,
    }
}

fn command_name_matches(bound: &str, query: &str) -> bool {
    bound.eq_ignore_ascii_case(query)
        || commands::FUNCTION_ALIAS_GROUPS.iter().any(|group| {
            group.iter().any(|name| name.eq_ignore_ascii_case(bound))
                && group.iter().any(|name| name.eq_ignore_ascii_case(query))
        })
}

impl fmt::Display for EditCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests;
