/// Owned locale used for locale-sensitive one-to-one character lowercase.
///
/// The handle never changes the process or thread locale. Targets without the
/// POSIX locale APIs or Windows NLS return `None`, allowing callers to retain
/// byte fallback.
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
pub(crate) struct LocaleLowercase {
    locale: libc::locale_t,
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
impl LocaleLowercase {
    pub(crate) fn new(locale_name: &str) -> Option<Self> {
        use std::ffi::CString;
        let locale_name = CString::new(locale_name).ok()?;
        // An owned locale object keeps casing independent of process-global
        // setlocale state and does not change any thread's active locale.
        let locale = unsafe {
            libc::newlocale(
                libc::LC_CTYPE_MASK,
                locale_name.as_ptr(),
                std::ptr::null_mut(),
            )
        };
        (!locale.is_null()).then(|| Self { locale })
    }

    pub(crate) fn lowercase(&self, character: char) -> char {
        use std::os::raw::c_uint;
        unsafe extern "C" {
            fn towlower_l(character: c_uint, locale: libc::locale_t) -> c_uint;
        }
        let lowered = unsafe { towlower_l(character as c_uint, self.locale) };
        char::from_u32(lowered).unwrap_or(character)
    }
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
impl Drop for LocaleLowercase {
    fn drop(&mut self) {
        unsafe { libc::freelocale(self.locale) };
    }
}

// Windows NLS lowercase without changing process or thread locale. The
// validated BCP-47 name (or the invariant locale for C.UTF-8) is stored as a
// NUL-terminated UTF-16 string for `LCMapStringEx`.
#[cfg(target_os = "windows")]
pub(crate) struct LocaleLowercase {
    locale: Vec<u16>,
}

#[cfg(target_os = "windows")]
impl LocaleLowercase {
    pub(crate) fn new(locale_name: &str) -> Option<Self> {
        normalize_windows_locale_name(locale_name).map(|locale| Self { locale })
    }

    pub(crate) fn lowercase(&self, character: char) -> char {
        use windows_sys::Win32::Globalization::{
            LCMAP_LINGUISTIC_CASING, LCMAP_LOWERCASE, LCMapStringEx,
        };
        let mut source = [0u16; 2];
        let source_len = character.encode_utf16(&mut source).len() as i32;
        // Two UTF-16 units hold one BMP scalar or one supplementary scalar;
        // expansions need more and fall back to the original character.
        let mut mapped = [0u16; 2];
        let written = unsafe {
            LCMapStringEx(
                self.locale.as_ptr(),
                LCMAP_LOWERCASE | LCMAP_LINGUISTIC_CASING,
                source.as_ptr(),
                source_len,
                mapped.as_mut_ptr(),
                mapped.len() as i32,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if written <= 0 {
            return character;
        }
        let written = written as usize;
        if written > mapped.len() {
            return character;
        }
        let mut decoded = char::decode_utf16(mapped[..written].iter().copied());
        match (decoded.next(), decoded.next()) {
            (Some(Ok(lower)), None) => lower,
            _ => character,
        }
    }
}

/// Map a POSIX `LC_CTYPE` value to a NUL-terminated Windows locale name.
///
/// `C.UTF-8`/`C.utf8` (and `POSIX` with a UTF-8 codeset) use the invariant
/// locale. Other POSIX UTF-8 tags drop the codeset and modifier
/// (`en_US.UTF-8` becomes `en-US`) and are accepted only when
/// `IsValidLocaleName` agrees. Non-UTF-8, unsupported, or invalid names
/// return `None` so callers keep ASCII-only byte fallback.
#[cfg(target_os = "windows")]
fn normalize_windows_locale_name(name: &str) -> Option<Vec<u16>> {
    if name.is_empty() || name.contains('\0') {
        return None;
    }
    let base = name.split('@').next().unwrap_or("");
    let (language, codeset) = base.split_once('.')?;
    let codeset = codeset.to_ascii_lowercase();
    if !matches!(codeset.as_str(), "utf-8" | "utf8" | "utf_8") {
        return None;
    }
    if language.is_empty() {
        return None;
    }
    if language.eq_ignore_ascii_case("c") || language.eq_ignore_ascii_case("posix") {
        return Some(vec![0]);
    }
    let bcp47 = language.replace('_', "-");
    if bcp47.is_empty()
        || !bcp47
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return None;
    }
    let wide: Vec<u16> = bcp47.encode_utf16().chain(std::iter::once(0)).collect();
    let valid = unsafe { windows_sys::Win32::Globalization::IsValidLocaleName(wide.as_ptr()) } != 0;
    valid.then_some(wide)
}

// Targets without POSIX locale_t/towlower_l or Windows NLS retain the
// existing byte-folding path; this is intentionally a narrow fallback, not a
// Unicode casefold claim.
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
pub(crate) struct LocaleLowercase;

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
impl LocaleLowercase {
    pub(crate) fn new(_locale_name: &str) -> Option<Self> {
        None
    }

    pub(crate) fn lowercase(&self, character: char) -> char {
        character
    }
}

#[cfg(all(
    test,
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd"
    )
))]
mod tests {
    use super::LocaleLowercase;

    #[test]
    fn unavailable_locale_returns_none() {
        assert!(LocaleLowercase::new("sushline-audit-locale-does-not-exist").is_none());
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::LocaleLowercase;

    #[test]
    fn unavailable_locale_returns_none() {
        assert!(LocaleLowercase::new("sushline-audit-locale-does-not-exist").is_none());
    }

    #[test]
    fn non_utf8_and_invalid_names_fall_back_to_ascii() {
        for name in [
            "C",
            "POSIX",
            "en_US",
            "",
            "en_US.ISO-8859-1",
            "sushline-audit-locale-does-not-exist.UTF-8",
        ] {
            assert!(
                LocaleLowercase::new(name).is_none(),
                "locale {name:?} must keep ASCII-only fallback"
            );
        }
    }

    #[test]
    fn c_utf8_uses_invariant_lowercase_for_a_umlaut() {
        let locale = LocaleLowercase::new("C.UTF-8").expect("invariant locale is always available");
        assert_eq!(locale.lowercase('Ä'), 'ä');
        assert_eq!(locale.lowercase('ä'), 'ä');
        assert_eq!(locale.lowercase('A'), 'a');
        let lower = LocaleLowercase::new("C.utf8").expect("C.utf8 maps to invariant");
        assert_eq!(lower.lowercase('Ä'), 'ä');
    }

    #[test]
    fn posix_utf8_tag_normalizes_to_bcp47() {
        let locale = LocaleLowercase::new("en_US.UTF-8").expect("en-US is available on Windows");
        assert_eq!(locale.lowercase('Ä'), 'ä');
    }
}
