#![cfg_attr(not(unix), allow(dead_code))]

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::OnceLock;

#[cfg(unix)]
pub(super) fn terminfo_keypad_sequence(enabled: bool) -> Option<Vec<u8>> {
    let cap = if enabled { "smkx" } else { "rmkx" };
    terminfo_sequence(cap)
}

#[cfg(unix)]
pub(super) fn terminfo_meta_key_sequence(
    currently_enabled: bool,
    enabled: bool,
) -> Option<Vec<u8>> {
    meta_key_sequence(terminfo_capabilities()?, currently_enabled, enabled)
}

fn meta_key_sequence(
    capabilities: &TerminfoCapabilities,
    currently_enabled: bool,
    enabled: bool,
) -> Option<Vec<u8>> {
    if !capabilities.has_meta_key || currently_enabled == enabled {
        return None;
    }
    let mode_sequence = |capability| {
        capabilities
            .strings
            .get(capability)
            .filter(|sequence| !sequence.is_empty())
    };
    let enable = mode_sequence("smm")?;
    let disable = mode_sequence("rmm")?;
    Some(if enabled {
        enable.clone()
    } else {
        disable.clone()
    })
}

#[cfg(unix)]
pub(super) fn terminfo_sequence(cap: &str) -> Option<Vec<u8>> {
    terminfo_capabilities()
        .and_then(|caps| caps.strings.get(cap).cloned())
        .or_else(|| hardcoded_terminfo_fallback(cap))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DefaultCapabilities {
    pub(crate) bracketed_paste: bool,
    pub(crate) active_region_colors: Option<(Vec<u8>, Vec<u8>)>,
    /// Whether the terminal defers a wrap until the next printable cell,
    /// as xterm does with both `am` and `xenl`. Defaults to true when no
    /// terminfo entry is available, preserving Sushline's existing policy.
    pub(crate) auto_wrap: bool,
}

impl Default for DefaultCapabilities {
    fn default() -> Self {
        Self {
            bracketed_paste: false,
            active_region_colors: None,
            auto_wrap: true,
        }
    }
}

pub(crate) fn default_capabilities() -> DefaultCapabilities {
    #[cfg(unix)]
    {
        default_capabilities_from_terminfo(terminfo_capabilities())
    }
    #[cfg(not(unix))]
    {
        DefaultCapabilities::default()
    }
}

fn default_capabilities_from_terminfo(
    capabilities: Option<&TerminfoCapabilities>,
) -> DefaultCapabilities {
    let Some(capabilities) = capabilities else {
        return DefaultCapabilities::default();
    };
    let strings = &capabilities.strings;
    let capability = |name: &str| {
        strings
            .get(name)
            .map(Vec::as_slice)
            .filter(|sequence| !sequence.is_empty())
    };
    // Both defaults require clear and a complete standout pair. Clear alone
    // is insufficient: Bash also leaves bracketed paste off for vt52/adm3a.
    // This is Sushline's capability policy, not GNU's source-level mechanism.
    let active_region_colors = capability("clear").and_then(|_| {
        capability("smso")
            .zip(capability("rmso").or_else(|| capability("sgr0")))
            .map(|(start, end)| (start.to_vec(), end.to_vec()))
    });
    DefaultCapabilities {
        bracketed_paste: active_region_colors.is_some(),
        active_region_colors,
        auto_wrap: capabilities.am && capabilities.xenl,
    }
}

fn hardcoded_terminfo_fallback(cap: &str) -> Option<Vec<u8>> {
    match cap {
        "clear" => Some(b"\x1b[H\x1b[2J".to_vec()),
        "flash" => Some(b"\x1b[?5h\x1b[?5l".to_vec()),
        _ => None,
    }
}

#[derive(Debug, Clone, Default)]
struct TerminfoCapabilities {
    strings: HashMap<&'static str, Vec<u8>>,
    am: bool,
    has_meta_key: bool,
    xenl: bool,
}

static TERMINFO_CAPABILITIES: OnceLock<Option<TerminfoCapabilities>> = OnceLock::new();

fn terminfo_capabilities() -> Option<&'static TerminfoCapabilities> {
    TERMINFO_CAPABILITIES
        .get_or_init(load_terminfo_capabilities)
        .as_ref()
}

fn load_terminfo_capabilities() -> Option<TerminfoCapabilities> {
    let term = std::env::var("TERM").ok()?;
    let bytes = std::fs::read(find_terminfo_path(&term)?).ok()?;
    parse_terminfo(&bytes)
}

fn find_terminfo_path(term: &str) -> Option<PathBuf> {
    let terminfo = std::env::var_os("TERMINFO");
    let terminfo_dirs = std::env::var_os("TERMINFO_DIRS");
    let home = crate::home::env_home();
    find_terminfo_path_with_env(
        term,
        terminfo.as_deref(),
        terminfo_dirs.as_deref(),
        home.as_deref(),
    )
}

fn find_terminfo_path_with_env(
    term: &str,
    terminfo: Option<&OsStr>,
    terminfo_dirs: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    let first = term.as_bytes().first().copied()? as char;
    let mut roots = Vec::new();
    if let Some(root) = terminfo {
        roots.push(PathBuf::from(root));
    }
    // Preserve ncurses-style precedence: explicit root, user database, then
    // configured search directories.
    if let Some(home) = home {
        roots.push(PathBuf::from(home).join(".terminfo"));
    }
    if let Some(dirs) = terminfo_dirs {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;

            for dir in dirs.as_bytes().split(|byte| *byte == b':') {
                roots.push(if dir.is_empty() {
                    PathBuf::from("/usr/share/terminfo")
                } else {
                    PathBuf::from(OsStr::from_bytes(dir))
                });
            }
        }
        #[cfg(not(unix))]
        if let Some(dirs) = dirs.to_str() {
            for dir in dirs.split(':') {
                roots.push(if dir.is_empty() {
                    PathBuf::from("/usr/share/terminfo")
                } else {
                    PathBuf::from(dir)
                });
            }
        }
    }
    roots.extend([
        PathBuf::from("/usr/share/terminfo"),
        PathBuf::from("/usr/lib/terminfo"),
        PathBuf::from("/lib/terminfo"),
        PathBuf::from("/etc/terminfo"),
    ]);
    for root in roots {
        let hex = format!("{:x}", first as u32);
        for dir in [first.to_string(), hex] {
            let path = root.join(dir).join(term);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn parse_terminfo(bytes: &[u8]) -> Option<TerminfoCapabilities> {
    let header = parse_terminfo_header(bytes)?;
    // ncurses boolean capability indices: `am` is 1 and `xenl` is 4.
    let bools_start = 12 + header.names_size;
    // Boolean capability indices are only meaningful inside the boolean
    // section; short entries must not borrow bytes from the numeric table.
    let flag = |index: usize| {
        index < header.bool_count
            && bytes.get(bools_start + index).copied().unwrap_or_default() != 0
    };
    let mut offset = 12usize
        .checked_add(header.names_size)?
        .checked_add(header.bool_count)?;
    if !offset.is_multiple_of(2) {
        offset += 1;
    }
    offset = offset.checked_add(header.num_count.checked_mul(header.num_size)?)?;
    let string_offsets_start = offset;
    let string_table_start = string_offsets_start.checked_add(header.str_count.checked_mul(2)?)?;
    let string_table_end = string_table_start.checked_add(header.str_table_size)?;
    if string_table_end > bytes.len() {
        return None;
    }
    let mut caps = HashMap::new();
    for (name, idx) in STANDARD_STRING_CAPS {
        if *idx >= header.str_count {
            continue;
        }
        let pos = string_offsets_start + idx * 2;
        let string_offset = i16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
        if string_offset < 0 {
            continue;
        }
        let start = string_table_start + string_offset as usize;
        if start >= string_table_end {
            continue;
        }
        let Some(end) = bytes[start..string_table_end]
            .iter()
            .position(|byte| *byte == 0)
            .map(|end| start + end)
        else {
            continue;
        };
        caps.insert(*name, bytes[start..end].to_vec());
    }
    parse_extended_terminfo(bytes, string_table_end, header.num_size, &mut caps);
    Some(TerminfoCapabilities {
        strings: caps,
        am: flag(1),
        has_meta_key: flag(8),
        xenl: flag(4),
    })
}

fn parse_extended_terminfo(
    bytes: &[u8],
    mut offset: usize,
    num_size: usize,
    caps: &mut HashMap<&'static str, Vec<u8>>,
) -> Option<()> {
    if !offset.is_multiple_of(2) {
        offset += 1;
    }
    if offset + 10 > bytes.len() {
        return None;
    }
    let read = |idx: usize| u16::from_le_bytes([bytes[idx], bytes[idx + 1]]) as usize;
    let bool_count = read(offset);
    let num_count = read(offset + 2);
    let str_count = read(offset + 4);
    // Field four counts names plus present string values, not table bytes.
    let str_table_size = read(offset + 8);
    offset += 10;
    offset = offset.checked_add(bool_count)?;
    if !offset.is_multiple_of(2) {
        offset += 1;
    }
    offset = offset.checked_add(num_count.checked_mul(num_size)?)?;
    let string_offsets_start = offset;
    offset = offset.checked_add(str_count.checked_mul(2)?)?;
    let name_offsets_start = offset;
    let name_count = bool_count.checked_add(num_count)?.checked_add(str_count)?;
    offset = offset.checked_add(name_count.checked_mul(2)?)?;
    let string_table_start = offset;
    let string_table_end = string_table_start.checked_add(str_table_size)?;
    if string_table_end > bytes.len() {
        return None;
    }
    // ncurses stores values first, then names. Name offsets are relative to
    // that names subsection, not to the beginning of the whole string table.
    // Absent/cancelled strings have no value bytes (including no NUL).
    let mut names_start = string_table_start;
    for str_idx in 0..str_count {
        let value_offset_pos = string_offsets_start + str_idx * 2;
        let value_offset =
            i16::from_le_bytes([bytes[value_offset_pos], bytes[value_offset_pos + 1]]);
        if value_offset < 0 {
            continue;
        }
        let value = terminfo_table_bytes(
            bytes,
            string_table_start,
            string_table_end,
            value_offset_pos,
        )?;
        names_start = names_start.checked_add(value.len().checked_add(1)?)?;
    }
    if names_start > string_table_end {
        return None;
    }
    for str_idx in 0..str_count {
        let name_offset_pos = name_offsets_start + (bool_count + num_count + str_idx) * 2;
        let value_offset_pos = string_offsets_start + str_idx * 2;
        let name = terminfo_table_bytes(bytes, names_start, string_table_end, name_offset_pos)?;
        if name != b"E3" {
            continue;
        }
        if let Some(value) =
            terminfo_table_bytes(bytes, string_table_start, names_start, value_offset_pos)
        {
            caps.insert("E3", value.to_vec());
        }
    }
    Some(())
}

fn terminfo_table_bytes(
    bytes: &[u8],
    table_start: usize,
    table_end: usize,
    offset_pos: usize,
) -> Option<&[u8]> {
    if offset_pos.checked_add(2)? > bytes.len() {
        return None;
    }
    let string_offset = i16::from_le_bytes([bytes[offset_pos], bytes[offset_pos + 1]]);
    if string_offset < 0 {
        return None;
    }
    let start = table_start.checked_add(string_offset as usize)?;
    if start >= table_end {
        return None;
    }
    let table = bytes.get(start..table_end)?;
    let end = table
        .iter()
        .position(|byte| *byte == 0)
        .map(|end| start + end)?;
    Some(&bytes[start..end])
}

struct TerminfoHeader {
    names_size: usize,
    bool_count: usize,
    num_count: usize,
    str_count: usize,
    str_table_size: usize,
    num_size: usize,
}

fn parse_terminfo_header(bytes: &[u8]) -> Option<TerminfoHeader> {
    if bytes.len() < 12 {
        return None;
    }
    let read = |idx: usize| u16::from_le_bytes([bytes[idx], bytes[idx + 1]]) as usize;
    let magic = read(0);
    let num_size = match magic {
        0x011a => 2,
        0x021e => 4,
        _ => return None,
    };
    Some(TerminfoHeader {
        names_size: read(2),
        bool_count: read(4),
        num_count: read(6),
        str_count: read(8),
        str_table_size: read(10),
        num_size,
    })
}

const STANDARD_STRING_CAPS: &[(&str, usize)] = &[
    ("clear", 5),
    ("smso", 35),
    ("sgr0", 39),
    ("rmso", 43),
    ("flash", 45),
    ("rmkx", 88),
    ("smkx", 89),
    ("rmm", 101),
    ("smm", 102),
];

#[cfg(test)]
mod tests {
    use super::{
        DefaultCapabilities, default_capabilities_from_terminfo, find_terminfo_path_with_env,
        meta_key_sequence, parse_terminfo,
    };
    use std::collections::HashMap;
    use std::ffi::OsStr;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn caps(entries: &[(&'static str, &[u8])]) -> super::TerminfoCapabilities {
        super::TerminfoCapabilities {
            strings: entries
                .iter()
                .map(|(name, value)| (*name, value.to_vec()))
                .collect(),
            am: true,
            has_meta_key: false,
            xenl: true,
        }
    }

    fn meta_terminfo_entry() -> Vec<u8> {
        let names = b"auditmeta\0";
        let mut booleans = vec![0; 9];
        booleans[8] = 1;
        let mut string_offsets = vec![-1i16; 103];
        let mut string_table = Vec::new();
        string_offsets[101] = 0;
        string_table.extend_from_slice(b"META_OFF");
        string_table.push(0);
        string_offsets[102] = string_table.len() as i16;
        string_table.extend_from_slice(b"META_ON");
        string_table.push(0);

        let mut bytes = Vec::new();
        for field in [
            0x011au16,
            names.len() as u16,
            booleans.len() as u16,
            0,
            string_offsets.len() as u16,
            string_table.len() as u16,
        ] {
            bytes.extend(field.to_le_bytes());
        }
        bytes.extend_from_slice(names);
        bytes.extend_from_slice(&booleans);
        if !(12 + names.len() + booleans.len()).is_multiple_of(2) {
            bytes.push(0);
        }
        for offset in string_offsets {
            bytes.extend(offset.to_le_bytes());
        }
        bytes.extend_from_slice(&string_table);
        bytes
    }

    fn terminfo_entry(smkx: &[u8], rmkx: &[u8]) -> Vec<u8> {
        let names = b"auditprec\0";
        let mut string_offsets = vec![-1i16; 90];
        let mut string_table = Vec::new();
        string_offsets[88] = 0;
        string_table.extend_from_slice(rmkx);
        string_table.push(0);
        string_offsets[89] = string_table.len() as i16;
        string_table.extend_from_slice(smkx);
        string_table.push(0);

        let mut bytes = Vec::new();
        for field in [
            0x011au16,
            names.len() as u16,
            0,
            0,
            90,
            string_table.len() as u16,
        ] {
            bytes.extend(field.to_le_bytes());
        }
        bytes.extend_from_slice(names);
        for offset in string_offsets {
            bytes.extend(offset.to_le_bytes());
        }
        bytes.extend_from_slice(&string_table);
        bytes
    }

    fn write_entry(root: &Path, term: &str, smkx: &[u8], rmkx: &[u8]) -> PathBuf {
        let entry = root
            .join((term.as_bytes()[0] as char).to_string())
            .join(term);
        fs::create_dir_all(entry.parent().unwrap()).unwrap();
        fs::write(&entry, terminfo_entry(smkx, rmkx)).unwrap();
        entry
    }

    fn selected_capabilities(
        term: &str,
        terminfo: Option<&OsStr>,
        terminfo_dirs: Option<&OsStr>,
        home: Option<&OsStr>,
    ) -> HashMap<&'static str, Vec<u8>> {
        let path = find_terminfo_path_with_env(term, terminfo, terminfo_dirs, home).unwrap();
        parse_terminfo(&fs::read(path).unwrap()).unwrap().strings
    }

    #[test]
    fn meta_mode_uses_only_advertised_capabilities() {
        let parsed = parse_terminfo(&meta_terminfo_entry()).unwrap();
        assert!(parsed.has_meta_key);
        assert_eq!(
            meta_key_sequence(&parsed, false, true).as_deref(),
            Some(b"META_ON".as_slice())
        );
        assert_eq!(
            meta_key_sequence(&parsed, true, false).as_deref(),
            Some(b"META_OFF".as_slice())
        );
        assert_eq!(meta_key_sequence(&parsed, false, false), None);
        assert_eq!(meta_key_sequence(&parsed, true, true), None);

        let mut no_meta_key = parsed.clone();
        no_meta_key.has_meta_key = false;
        assert_eq!(meta_key_sequence(&no_meta_key, false, true), None);
        assert_eq!(meta_key_sequence(&no_meta_key, true, false), None);

        let mut no_meta_on = parsed.clone();
        no_meta_on.strings.remove("smm");
        assert_eq!(meta_key_sequence(&no_meta_on, false, true), None);
        assert_eq!(meta_key_sequence(&no_meta_on, true, false), None);

        let mut no_meta_off = parsed;
        no_meta_off.strings.remove("rmm");
        assert_eq!(meta_key_sequence(&no_meta_off, false, true), None);
        assert_eq!(meta_key_sequence(&no_meta_off, true, false), None);
    }

    #[test]
    fn user_terminfo_precedes_terminfo_dirs_but_explicit_terminfo_wins() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let dirs = temp.path().join("dirs");
        let explicit = temp.path().join("explicit");
        let missing_home = temp.path().join("missing-home");
        let term = "auditprec";
        write_entry(&home.join(".terminfo"), term, b"HOMEKEY", b"HOMEEND");
        write_entry(&dirs, term, b"DIRSKEY", b"DIRSEND");
        write_entry(&explicit, term, b"EXPLICITKEY", b"EXPLICITEND");

        let home_caps =
            selected_capabilities(term, None, Some(dirs.as_os_str()), Some(home.as_os_str()));
        assert_eq!(
            home_caps.get("smkx").map(Vec::as_slice),
            Some(&b"HOMEKEY"[..])
        );
        assert_eq!(
            home_caps.get("rmkx").map(Vec::as_slice),
            Some(&b"HOMEEND"[..])
        );

        let explicit_caps = selected_capabilities(
            term,
            Some(explicit.as_os_str()),
            Some(dirs.as_os_str()),
            Some(home.as_os_str()),
        );
        assert_eq!(
            explicit_caps.get("smkx").map(Vec::as_slice),
            Some(&b"EXPLICITKEY"[..])
        );
        assert_eq!(
            explicit_caps.get("rmkx").map(Vec::as_slice),
            Some(&b"EXPLICITEND"[..])
        );

        let dirs_caps = selected_capabilities(
            term,
            None,
            Some(dirs.as_os_str()),
            Some(missing_home.as_os_str()),
        );
        assert_eq!(
            dirs_caps.get("smkx").map(Vec::as_slice),
            Some(&b"DIRSKEY"[..])
        );
        assert_eq!(
            dirs_caps.get("rmkx").map(Vec::as_slice),
            Some(&b"DIRSEND"[..])
        );
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_terminfo_roots_and_search_directories_are_preserved() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let temp = tempfile::tempdir().unwrap();
        let term = "auditbytes";
        let explicit = temp.path().join(OsStr::from_bytes(b"explicit-\xff"));
        write_entry(&explicit, term, b"EXPLICIT", b"EXPLICITEND");
        let explicit_caps = selected_capabilities(term, Some(explicit.as_os_str()), None, None);
        assert_eq!(
            explicit_caps.get("smkx").map(Vec::as_slice),
            Some(&b"EXPLICIT"[..])
        );

        let home = temp.path().join(OsStr::from_bytes(b"home-\xfe"));
        write_entry(&home.join(".terminfo"), term, b"HOME", b"HOMEEND");
        let home_caps = selected_capabilities(term, None, None, Some(home.as_os_str()));
        assert_eq!(home_caps.get("smkx").map(Vec::as_slice), Some(&b"HOME"[..]));

        let dirs = temp.path().join(OsStr::from_bytes(b"dirs-\xfd"));
        write_entry(&dirs, term, b"DIRS", b"DIRSEND");
        let mut dirs_bytes = dirs.as_os_str().as_bytes().to_vec();
        dirs_bytes.extend_from_slice(b":/usr/share/terminfo");
        let dirs_list = std::ffi::OsString::from_vec(dirs_bytes);
        let dirs_caps = selected_capabilities(term, None, Some(dirs_list.as_os_str()), None);
        assert_eq!(dirs_caps.get("smkx").map(Vec::as_slice), Some(&b"DIRS"[..]));
    }

    #[test]
    fn extended_e3_is_not_standard_initialize_pair() {
        // Compiled with tic -x from the adjacent source; no runtime tic dependency.
        let bytes = include_bytes!("../../tests/fixtures/terminfo-e3.bin");
        let capabilities = super::parse_terminfo(bytes).unwrap().strings;
        assert_eq!(
            capabilities.get("E3").map(Vec::as_slice),
            Some(&b"SCROLL"[..])
        );
    }

    #[test]
    fn extended_names_follow_present_values_and_boolean_numeric_names() {
        for num_size in [2, 4] {
            let table = b"SCROLL\0flag\0number\0absent\0cancelled\0E3\0";
            let mut bytes = Vec::new();
            // One boolean, one number, three strings; five names + one value.
            for field in [1u16, 1, 3, 6, table.len() as u16] {
                bytes.extend(field.to_le_bytes());
            }
            bytes.extend([1, 0]); // Boolean and alignment.
            bytes.extend(vec![0; num_size]);
            for offset in [-1i16, -2, 0, 0, 5, 12, 19, 29] {
                bytes.extend(offset.to_le_bytes());
            }
            bytes.extend(table);
            let mut capabilities = HashMap::new();
            super::parse_extended_terminfo(&bytes, 0, num_size, &mut capabilities).unwrap();
            assert_eq!(
                capabilities.get("E3").map(Vec::as_slice),
                Some(&b"SCROLL"[..])
            );
        }
    }

    #[test]
    fn extended_e3_absent_cancelled_and_malformed_values_are_not_exposed() {
        for value_offset in [-1i16, -2, 100] {
            let mut bytes = Vec::new();
            for field in [0u16, 0, 1, 1, 3] {
                bytes.extend(field.to_le_bytes());
            }
            bytes.extend(value_offset.to_le_bytes());
            bytes.extend(0i16.to_le_bytes()); // Name offset.
            bytes.extend(b"E3\0");
            let mut capabilities = HashMap::new();
            super::parse_extended_terminfo(&bytes, 0, 2, &mut capabilities);
            assert!(!capabilities.contains_key("E3"));
        }
    }

    #[test]
    fn truncated_extended_fixture_never_exposes_e3_or_initialize_pair() {
        let bytes = include_bytes!("../../tests/fixtures/terminfo-e3.bin");
        for end in 0..bytes.len() {
            if let Some(capabilities) = super::parse_terminfo(&bytes[..end]) {
                assert!(
                    !capabilities.strings.contains_key("E3"),
                    "prefix length {end}"
                );
            }
        }
    }

    #[test]
    fn auto_wrap_requires_both_am_and_xenl() {
        let entry = |am: bool, xenl: bool| {
            let mut bytes = 0x011au16.to_le_bytes().to_vec();
            for field in [2u16, 5, 0, 0, 0] {
                bytes.extend(field.to_le_bytes());
            }
            bytes.extend(b"x\0");
            bytes.extend([0, if am { 1 } else { 0 }, 0, 0, if xenl { 1 } else { 0 }, 0]);
            bytes
        };
        for (am, xenl, expected) in [
            (true, true, true),
            (true, false, false),
            (false, true, false),
        ] {
            let parsed = super::parse_terminfo(&entry(am, xenl)).unwrap();
            assert_eq!(parsed.am, am);
            assert_eq!(parsed.xenl, xenl);
            assert_eq!(
                default_capabilities_from_terminfo(Some(&parsed)).auto_wrap,
                expected
            );
        }
        assert!(DefaultCapabilities::default().auto_wrap);
    }

    #[test]
    fn short_boolean_section_does_not_borrow_later_table_bytes() {
        let mut bytes = 0x011au16.to_le_bytes().to_vec();
        // Two declared booleans, followed by bytes from the numeric table.
        for field in [2u16, 2, 0, 0, 0] {
            bytes.extend(field.to_le_bytes());
        }
        bytes.extend(b"x\0");
        bytes.extend([0, 1, 0, 0, 1]);
        let parsed = super::parse_terminfo(&bytes).unwrap();
        assert!(parsed.am);
        assert!(!parsed.xenl);
        assert!(!default_capabilities_from_terminfo(Some(&parsed)).auto_wrap);

        let fixture = include_bytes!("../../tests/fixtures/terminfo-e3.bin");
        let parsed = super::parse_terminfo(fixture).unwrap();
        assert!(!parsed.am);
        assert!(!parsed.xenl);
    }

    #[test]
    fn keypad_capabilities_have_no_hardcoded_fallback() {
        assert_eq!(super::hardcoded_terminfo_fallback("smkx"), None);
        assert_eq!(super::hardcoded_terminfo_fallback("rmkx"), None);
    }

    #[test]
    fn terminal_defaults_fail_closed_without_usable_capabilities() {
        assert_eq!(
            default_capabilities_from_terminfo(None),
            DefaultCapabilities::default()
        );
        let empty = caps(&[]);
        let standout_only = caps(&[("smso", b"standout"), ("rmso", b"reset")]);
        let empty_clear = caps(&[("clear", b""), ("smso", b"standout"), ("rmso", b"reset")]);
        for capabilities in [&empty, &standout_only, &empty_clear] {
            let defaults = default_capabilities_from_terminfo(Some(capabilities));
            assert!(!defaults.bracketed_paste);
            assert!(defaults.active_region_colors.is_none());
        }
    }

    #[test]
    fn clear_without_standout_disables_both_terminal_defaults() {
        let capabilities = caps(&[("clear", b"clear")]);
        assert_eq!(
            default_capabilities_from_terminfo(Some(&capabilities)),
            DefaultCapabilities::default()
        );
    }

    #[test]
    fn incomplete_standout_capabilities_disable_both_terminal_defaults() {
        for capabilities in [
            caps(&[("clear", b"clear"), ("smso", b"standout")]),
            caps(&[("clear", b"clear"), ("rmso", b"reset")]),
            caps(&[("clear", b"clear"), ("smso", b""), ("rmso", b"reset")]),
            caps(&[
                ("clear", b"clear"),
                ("smso", b"standout"),
                ("rmso", b""),
                ("sgr0", b""),
            ]),
        ] {
            assert_eq!(
                default_capabilities_from_terminfo(Some(&capabilities)),
                DefaultCapabilities::default()
            );
        }
    }

    #[test]
    fn terminal_defaults_use_clear_and_standout_capabilities() {
        let capabilities = caps(&[
            ("clear", b"clear"),
            ("smso", b"standout"),
            ("rmso", b"standout-reset"),
        ]);
        assert_eq!(
            default_capabilities_from_terminfo(Some(&capabilities)),
            DefaultCapabilities {
                bracketed_paste: true,
                active_region_colors: Some((b"standout".to_vec(), b"standout-reset".to_vec())),
                auto_wrap: true,
            }
        );
    }

    #[test]
    fn full_reset_capability_can_end_active_region_when_rmso_is_missing() {
        let capabilities = caps(&[
            ("clear", b"clear"),
            ("smso", b"standout"),
            ("sgr0", b"reset-all"),
        ]);
        assert_eq!(
            default_capabilities_from_terminfo(Some(&capabilities)),
            DefaultCapabilities {
                bracketed_paste: true,
                active_region_colors: Some((b"standout".to_vec(), b"reset-all".to_vec())),
                auto_wrap: true,
            }
        );
    }
}

#[cfg(not(unix))]
pub(super) fn terminfo_keypad_sequence(_enabled: bool) -> Option<Vec<u8>> {
    None
}

#[cfg(not(unix))]
pub(super) fn terminfo_meta_key_sequence(
    _currently_enabled: bool,
    _enabled: bool,
) -> Option<Vec<u8>> {
    None
}

#[cfg(not(unix))]
pub(super) fn terminfo_sequence(_cap: &str) -> Option<Vec<u8>> {
    None
}
