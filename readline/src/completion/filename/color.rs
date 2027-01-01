use super::*;
use std::borrow::Cow;
use std::io::ErrorKind;

fn filesystem_symlink_target_file_color_class(
    metadata: &fs::Metadata,
) -> (&'static str, Option<u32>) {
    // Pinned GNU selects target set-ID classes before executable or regular
    // file classes for the measured permission-bit variants.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode() & 0o7777;
        let class = if mode & 0o4000 != 0 {
            "su"
        } else if mode & 0o2000 != 0 {
            "sg"
        } else if filename_is_executable(metadata) {
            "ex"
        } else {
            "fi"
        };
        (class, Some(mode))
    }
    #[cfg(not(unix))]
    {
        (
            if filename_is_executable(metadata) {
                "ex"
            } else {
                "fi"
            },
            None,
        )
    }
}

fn filesystem_symlink_target_color_class(path: &Path) -> Option<(&'static str, Option<u32>)> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => {
            // Classify symlink directory targets with the same mode logic
            // as direct filesystem directories (tw/st/ow/di).
            Some((filesystem_directory_color_class(&metadata), None))
        }
        Ok(metadata) if metadata.is_file() => {
            Some(filesystem_symlink_target_file_color_class(&metadata))
        }
        Ok(metadata) => CompletionFileKind::from_special_file_type(metadata.file_type())
            .color_class()
            .map(|class| (class, None)),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(("or", None)),
        _ => None,
    }
}

fn ls_colors_glob_match(pattern: &str, value: &str) -> bool {
    glob_match(pattern, value)
}

fn filesystem_file_color_class(metadata: &fs::Metadata) -> &'static str {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode();
        if mode & 0o4000 != 0 {
            "su"
        } else if mode & 0o2000 != 0 {
            "sg"
        } else if metadata_is_executable(metadata) {
            "ex"
        } else {
            "fi"
        }
    }
    #[cfg(not(unix))]
    {
        if metadata_is_executable(metadata) {
            "ex"
        } else {
            "fi"
        }
    }
}

#[cfg(unix)]
fn filesystem_multihardlink_style(
    metadata: &fs::Metadata,
    colors: &LsColorSpec<'_>,
) -> Option<String> {
    // Measured GNU Readline 8.3 p6 `mh` scope: the lstat path has more than
    // one hard link and is a regular file (direct listing) or a symlink (the
    // visible link of an `ln=target` listing). A present non-empty `mh` wins
    // over the regular-file suffix/`fi` chain once classification reaches it,
    // while an absent, explicitly empty or reset-valued (`0`/`00`) `mh`
    // falls through. Other file types never reach this helper. Reuse the
    // classification lstat rather than querying the same path again.
    use std::os::unix::fs::MetadataExt;
    let file_type = metadata.file_type();
    if !(file_type.is_file() || file_type.is_symlink()) || metadata.nlink() <= 1 {
        return None;
    }
    match colors.class_code("mh") {
        Some(multihardlink) if !multihardlink.is_empty() && !ls_color_is_reset(&multihardlink) => {
            Some(multihardlink)
        }
        _ => None,
    }
}

#[cfg(not(unix))]
fn filesystem_multihardlink_style(
    _metadata: &fs::Metadata,
    _colors: &LsColorSpec<'_>,
) -> Option<String> {
    None
}

#[cfg(unix)]
fn filesystem_has_setgid_bit(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.is_file() && metadata.permissions().mode() & 0o2000 != 0
}

fn filesystem_directory_color_class(metadata: &fs::Metadata) -> &'static str {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode();
        if mode & 0o1000 != 0 {
            if mode & 0o0002 != 0 { "tw" } else { "st" }
        } else if mode & 0o0002 != 0 {
            "ow"
        } else {
            "di"
        }
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        "di"
    }
}

fn filesystem_setuid_color_code(
    colors: &LsColorSpec<'_>,
    setgid: bool,
    executable: bool,
    path: Option<&[u8]>,
    multihardlink: Option<&str>,
) -> Option<String> {
    match colors.class_code("su") {
        Some(su) if !su.is_empty() && !ls_color_is_reset(&su) => Some(su),
        Some(_) => {
            // Measured GNU Readline 8.3 p6: a non-executable file without the
            // setgid bit resolves as a regular file once `su` is inactive,
            // skipping `ex` for the suffix/`fi`/`mh` chain below.
            if !executable
                && !setgid
                && let Some(path) = path
            {
                return ls_color_regular_file_code_from_spec(colors, path, multihardlink);
            }
            if setgid {
                match colors.class_code("sg") {
                    Some(sg) if !sg.is_empty() && !ls_color_is_reset(&sg) => {
                        return Some(sg);
                    }
                    None => return Some("30;43".to_string()),
                    Some(_) => {}
                }
            }
            ls_color_executable_fallback_code_from_spec(colors, path, multihardlink)
        }
        None => Some("37;41".to_string()),
    }
}

fn filesystem_target_class_style_is_active(style: &str) -> bool {
    !style.is_empty() && !ls_color_is_reset(style) && style != "target"
}

enum SymlinkTargetModeColor {
    Color(String),
    RegularFileFallback,
    ContinueWithClass,
}

fn filesystem_symlink_target_mode_color_code(
    colors: &LsColorSpec<'_>,
    mode: u32,
    target_name: Option<&[u8]>,
    multihardlink: Option<&str>,
) -> Option<SymlinkTargetModeColor> {
    let executable =
        || match ls_color_executable_fallback_code_from_spec(colors, target_name, multihardlink) {
            Some(code) => SymlinkTargetModeColor::Color(code),
            None => SymlinkTargetModeColor::RegularFileFallback,
        };
    let inactive_setgid = || {
        if mode & 0o111 == 0 {
            SymlinkTargetModeColor::RegularFileFallback
        } else {
            executable()
        }
    };
    let setgid = |regular_file_fallback| match colors.class_code("sg") {
        Some(style) if filesystem_target_class_style_is_active(&style) => {
            SymlinkTargetModeColor::Color(style)
        }
        Some(style) if style == "target" => executable(),
        Some(_) if regular_file_fallback => inactive_setgid(),
        Some(_) => executable(),
        None => SymlinkTargetModeColor::Color("30;43".to_string()),
    };

    match mode & 0o6000 {
        0o2000 => Some(setgid(true)),
        0o4000 => Some(match colors.class_code("su") {
            Some(style) if filesystem_target_class_style_is_active(&style) => {
                SymlinkTargetModeColor::Color(style)
            }
            Some(style) if style == "target" => SymlinkTargetModeColor::ContinueWithClass,
            Some(_) if mode & 0o111 == 0 => SymlinkTargetModeColor::RegularFileFallback,
            Some(_) => SymlinkTargetModeColor::ContinueWithClass,
            None => SymlinkTargetModeColor::Color("37;41".to_string()),
        }),
        0o6000 => Some(match colors.class_code("su") {
            Some(style) if filesystem_target_class_style_is_active(&style) => {
                SymlinkTargetModeColor::Color(style)
            }
            Some(style) if style == "target" => setgid(false),
            Some(_) => setgid(true),
            None => SymlinkTargetModeColor::Color("37;41".to_string()),
        }),
        _ => None,
    }
}

fn sticky_directory_fallback_color_code(colors: &LsColorSpec<'_>) -> Option<String> {
    match colors.class_code("ow") {
        Some(ow) if !ow.is_empty() && !ls_color_is_reset(&ow) => Some(ow),
        None => Some("34;42".to_string()),
        Some(_) => match colors.class_code("st") {
            Some(st) if !st.is_empty() && !ls_color_is_reset(&st) => Some(st),
            None => Some("37;44".to_string()),
            Some(_) => None,
        },
    }
}

fn directory_di_or_builtin_color_code(colors: &LsColorSpec<'_>) -> String {
    colors
        .class_code("di")
        .unwrap_or_else(|| "01;34".to_string())
}

fn symlink_target_di_fallback_color_code(colors: &LsColorSpec<'_>) -> Option<String> {
    match colors.class_code("di") {
        Some(style) if style == "target" => None,
        Some(style) => Some(style),
        None => Some("01;34".to_string()),
    }
}

fn directory_class_fallback_color_code(
    kind: &str,
    colors: &LsColorSpec<'_>,
    is_target: bool,
) -> Option<String> {
    // Shared GNU Readline 8.3 p6 `tw`/`ow`/`st` fallback for direct
    // directories and `ln=target` directory targets. Direct styles are
    // returned verbatim; target styles map the `target` sentinel to no SGR
    // and ignore the visible-name suffix, matching the measured
    // `ln=target` directory-target matrix.
    if let Some(style) = colors.class_code(kind) {
        let reset = ls_color_is_reset(&style);
        if matches!(kind, "ow" | "st") && reset {
            // Pinned GNU treats reset-valued `ow`/`st` as inactive and
            // falls straight to `di` or its built-in style, before suffixes.
            if is_target {
                return symlink_target_di_fallback_color_code(colors);
            }
            return Some(directory_di_or_builtin_color_code(colors));
        }
        if !style.is_empty() && !(kind == "tw" && reset) {
            if is_target && style == "target" {
                return None;
            }
            return Some(style);
        }
        // Pinned GNU Readline 8.3 p6 falls from an empty or reset-valued
        // `tw` entry through `ow` then `st` before using ordinary `di`.
        if kind == "tw" {
            if let Some(fallback) = sticky_directory_fallback_color_code(colors) {
                if is_target && fallback == "target" {
                    return None;
                }
                return Some(fallback);
            }
            if is_target {
                return symlink_target_di_fallback_color_code(colors);
            }
            return Some(directory_di_or_builtin_color_code(colors));
        }
        // Pinned GNU Readline 8.3 p6 `ow`/`st` empty entries fall back to
        // `di` or the built-in directory style before matching suffixes,
        // including when `di` is absent.
        // `ln=target` directory targets ignore the visible-name suffix and
        // fall straight to `di` or its built-in style.
        if is_target {
            return symlink_target_di_fallback_color_code(colors);
        }
        return Some(directory_di_or_builtin_color_code(colors));
    }
    // Pinned GNU Readline 8.3 p6 uses the built-in special-directory
    // styles before the measured `*.txt` suffix when the class is absent.
    // Measured `ow`/`st` absent entries use their built-in styles rather
    // than a matching suffix.
    Some(
        match kind {
            "tw" => "30;42",
            "ow" => "34;42",
            "st" => "37;44",
            _ => unreachable!(),
        }
        .to_string(),
    )
}

pub(in crate::completion) fn filename_ls_color_code_from_spec(
    word: &[u8],
    replacement: &[u8],
    metadata: Option<&FilenameMetadata>,
    colors: &LsColorSpec<'_>,
) -> Option<String> {
    let path = match metadata {
        Some(FilenameMetadata::Annotated(_)) => None,
        Some(FilenameMetadata::Filesystem { path, .. }) => Some(Cow::Borrowed(path.as_path())),
        None => completion_replacement_path(word, replacement),
    };
    let path = path.as_deref();
    let filesystem_metadata = match metadata {
        Some(FilenameMetadata::Annotated(_)) => None,
        _ => Some(path?.symlink_metadata().ok()?),
    };
    let kind = match metadata {
        Some(FilenameMetadata::Annotated(kind)) => kind.color_class()?,
        _ => {
            let metadata = filesystem_metadata.as_ref()?;
            let file_type = metadata.file_type();
            // Filesystem coloring keeps its own platform policy for executables.
            // Unix filesystem directories use sticky/other-writable mode bits
            // (tw/st/ow/di); other platforms and portable annotations stay di.
            if file_type.is_dir() {
                filesystem_directory_color_class(metadata)
            } else if file_type.is_symlink() {
                "ln"
            } else if file_type.is_file() {
                filesystem_file_color_class(metadata)
            } else {
                CompletionFileKind::from_special_file_type(file_type).color_class()?
            }
        }
    };
    if matches!(kind, "tw" | "ow" | "st") {
        return directory_class_fallback_color_code(kind, colors, false);
    }
    if kind == "di" && !matches!(metadata, Some(FilenameMetadata::Annotated(_))) {
        // Pinned GNU Readline 8.3 p6 selects a filesystem directory's `di`
        // class before the measured `*.txt` suffix: explicit empty stays
        // empty, and an absent class uses the built-in directory style.
        return Some(
            colors
                .class_code("di")
                .unwrap_or_else(|| "01;34".to_string()),
        );
    }
    if kind == "di"
        && let Some(color) =
            annotated_ls_color_code_from_spec(&filename_display_name(replacement), kind, colors)
    {
        // Portable annotations retain their existing pattern-based color path.
        return Some(color);
    }
    if kind == "fi"
        && let Some(path) = path
    {
        // Measured GNU Readline 8.3 p6: a present non-empty `mh` wins over
        // `*suffix` for multi-link regular files, while an absent, explicitly
        // empty or reset-valued (`0`/`00`) `mh` falls back to the ordinary
        // regular-file handling below (suffix, then `fi`).
        if let Some(multihardlink) = filesystem_metadata
            .as_ref()
            .and_then(|metadata| filesystem_multihardlink_style(metadata, colors))
        {
            return Some(multihardlink);
        }
        return ls_color_regular_file_code_from_spec(
            colors,
            path.as_os_str().as_encoded_bytes(),
            None,
        );
    }
    if kind == "ex" && !matches!(metadata, Some(FilenameMetadata::Annotated(_))) {
        // Measured GNU `ex` chain for filesystem executables: active verbatim,
        // inactive falls through to `mh` for multi-link files, then
        // suffix/`fi`; absent uses `01;32`.
        let multihardlink = filesystem_metadata
            .as_ref()
            .and_then(|metadata| filesystem_multihardlink_style(metadata, colors));
        return ls_color_executable_fallback_code_from_spec(
            colors,
            path.map(|path| path.as_os_str().as_encoded_bytes()),
            multihardlink.as_deref(),
        );
    }
    if kind == "su" {
        // Direct files use their own setgid bit when `su` is empty or reset.
        #[cfg(unix)]
        let setgid = filesystem_metadata
            .as_ref()
            .is_some_and(filesystem_has_setgid_bit);
        #[cfg(not(unix))]
        let setgid = false;
        let executable = filesystem_metadata
            .as_ref()
            .is_some_and(metadata_is_executable);
        let multihardlink = filesystem_metadata
            .as_ref()
            .and_then(|metadata| filesystem_multihardlink_style(metadata, colors));
        return filesystem_setuid_color_code(
            colors,
            setgid,
            executable,
            path.map(|path| path.as_os_str().as_encoded_bytes()),
            multihardlink.as_deref(),
        );
    }
    if kind == "sg" {
        if let Some(color) = colors.class_code("sg") {
            if !color.is_empty() && !ls_color_is_reset(&color) {
                return Some(color);
            }
            // Measured GNU Readline 8.3 p6: inactive `sg` on a non-executable
            // file resolves as a regular file, skipping `ex` for the
            // suffix/`fi`/`mh` chain below.
            let executable = filesystem_metadata
                .as_ref()
                .is_some_and(metadata_is_executable);
            let path_bytes = path.map(|path| path.as_os_str().as_encoded_bytes());
            let multihardlink = filesystem_metadata
                .as_ref()
                .and_then(|metadata| filesystem_multihardlink_style(metadata, colors));
            if !executable && let Some(path_bytes) = path_bytes {
                return ls_color_regular_file_code_from_spec(
                    colors,
                    path_bytes,
                    multihardlink.as_deref(),
                );
            }
            return ls_color_executable_fallback_code_from_spec(
                colors,
                path_bytes,
                multihardlink.as_deref(),
            );
        }
        return Some("30;43".to_string());
    }
    let color = colors.class_code(kind);
    if matches!(kind, "cd" | "bd") && color.is_none() {
        return Some("01;33".to_string());
    }
    if kind == "ln"
        && !matches!(metadata, Some(FilenameMetadata::Annotated(_)))
        && path.is_some_and(|path| fs::metadata(path).is_err())
    {
        // Measured GNU resolves a filesystem symlink with an unresolvable
        // target as an orphan before the `ln=target` target-class path: any
        // `stat` failure counts (missing target, loop, not-a-directory
        // component, denied access, or even a mid-race write), keying off
        // the failure itself. A present `or` value wins verbatim (even
        // empty, reset, or `target`), else a present `ln` value wins
        // verbatim, else the built-in `01;36` applies.
        if let Some(orphan) = colors.class_code("or") {
            return Some(orphan);
        }
        if let Some(link) = colors.class_code("ln") {
            return Some(link);
        }
        return Some("01;36".to_string());
    }
    if kind == "ln" && color.as_deref() == Some("target") {
        let (mut target_kind, target_mode) = match metadata {
            Some(FilenameMetadata::Annotated(CompletionFileKind::SymlinkWithTarget { target })) => {
                (target.color_class(), None)
            }
            Some(FilenameMetadata::Annotated(_)) => return None,
            _ => filesystem_symlink_target_color_class(path?)?,
        };
        // Measured GNU Readline 8.3 p6: under `ln=target`, a visible link with
        // more than one hard link whose target reaches the regular-file stage
        // (plain `fi`, or an inactive `ex`/`su`/`sg` class) uses an active
        // `mh` style. Active or built-in target classes, the `or` orphan
        // path above, and other target kinds keep their existing styles.
        let link_multihardlink = filesystem_metadata
            .as_ref()
            .and_then(|metadata| filesystem_multihardlink_style(metadata, colors));
        if let Some(mode_color) = target_mode.and_then(|mode| {
            filesystem_symlink_target_mode_color_code(
                colors,
                mode,
                Some(replacement),
                link_multihardlink.as_deref(),
            )
        }) {
            match mode_color {
                SymlinkTargetModeColor::Color(color) => {
                    // `ex` fallthrough already resolved to suffix/`fi`/built-in
                    // (or regular-file fallback); other configured values stay
                    // verbatim, including the literal `target`.
                    return Some(color);
                }
                SymlinkTargetModeColor::RegularFileFallback => target_kind = "fi",
                SymlinkTargetModeColor::ContinueWithClass => {}
            }
        }
        // The pinned fixture measures visible-name suffix precedence for
        // links to regular files; a multi-link visible link uses `mh` first,
        // then the suffix. Leave missing and other target classes on their
        // existing target-class path.
        if target_kind == "fi" {
            if let Some(multihardlink) = link_multihardlink.as_deref() {
                return Some(multihardlink.to_owned());
            }
            if let Some(suffix) = colors.suffix_code(replacement) {
                return Some(suffix);
            }
        }
        if matches!(target_kind, "tw" | "ow" | "st") {
            return directory_class_fallback_color_code(target_kind, colors, true);
        }
        if target_kind == "su" {
            let color = filesystem_setuid_color_code(
                colors,
                false,
                true,
                Some(replacement),
                link_multihardlink.as_deref(),
            );
            return color.filter(|color| color != "target");
        }
        let color = colors.class_code(target_kind);
        if color.as_deref() == Some("target")
            && (target_kind != "ex" || matches!(metadata, Some(FilenameMetadata::Annotated(_))))
        {
            return None;
        }
        if target_kind == "ex" && !matches!(metadata, Some(FilenameMetadata::Annotated(_))) {
            // Measured GNU `ln=target` executable-target chain: active `ex`
            // verbatim, inactive falls through to `mh` for a multi-link
            // visible link, then the visible-name suffix (even empty) else
            // `fi`; absent uses `01;32` without the suffix.
            match color {
                Some(ex) if !ex.is_empty() && !ls_color_is_reset(&ex) => return Some(ex),
                Some(_) => {
                    return ls_color_regular_file_code_from_spec(
                        colors,
                        replacement,
                        link_multihardlink.as_deref(),
                    );
                }
                None => return Some("01;32".to_string()),
            }
        }
        // Pinned GNU Readline 8.3 p6 defaults only these measured target
        // classes; other explicitly empty class values stay empty (executable
        // targets resolved above). A host-PTY probe pins `01;35` for socket
        // targets with an absent `so` entry, matching the direct default.
        return color.or_else(|| match target_kind {
            "di" => Some("01;34".to_string()),
            "ex" => Some("01;32".to_string()),
            "pi" => Some("33".to_string()),
            "so" => Some("01;35".to_string()),
            "cd" | "bd" => Some("01;33".to_string()),
            _ => None,
        });
    }
    color.or_else(|| match kind {
        "di" => Some("01;34".to_string()),
        "ex" => Some("01;32".to_string()),
        "ln" => Some("01;36".to_string()),
        // Bash's tested default for regular files is no visible SGR style.
        "fi" => None,
        // Pinned GNU Readline 8.3 p6 special-file defaults for empty/absent LS_COLORS.
        "pi" => Some("33".to_string()),
        "so" => Some("01;35".to_string()),
        _ => None,
    })
}

fn filename_is_executable(metadata: &fs::Metadata) -> bool {
    cfg!(unix) && metadata_is_executable(metadata)
}

fn ls_color_is_reset(value: &str) -> bool {
    // Pinned GNU Readline 8.3 p6 treats exact `0`/`00` as inactive in the
    // measured `mh`/`su`/`sg`/`ex` paths, direct and target fallbacks, and
    // `tw`/`ow`/`st` classes.
    matches!(value, "0" | "00")
}

fn ls_color_regular_file_code_from_spec(
    colors: &LsColorSpec<'_>,
    path: &[u8],
    multihardlink: Option<&str>,
) -> Option<String> {
    // A multi-link path with an active `mh` wins over the suffix and `fi`.
    if let Some(multihardlink) = multihardlink {
        return Some(multihardlink.to_owned());
    }
    // The last matching suffix takes precedence over the regular-file class.
    colors.suffix_code(path).or_else(|| colors.class_code("fi"))
}

fn ls_color_executable_fallback_code_from_spec(
    colors: &LsColorSpec<'_>,
    path: Option<&[u8]>,
    multihardlink: Option<&str>,
) -> Option<String> {
    // Measured GNU Readline 8.3 p6 `ex` chain: active verbatim; present but
    // inactive (`""`, 0, 00) falls through to `mh` for a multi-link path,
    // then regular-file resolution on the path, or verbatim when no path is
    // available; absent uses `01;32`.
    match colors.class_code("ex") {
        Some(ex) if !ex.is_empty() && !ls_color_is_reset(&ex) => Some(ex),
        Some(ex) => match path {
            Some(path) => ls_color_regular_file_code_from_spec(colors, path, multihardlink),
            None => Some(ex),
        },
        None => Some("01;32".to_string()),
    }
}

fn annotated_ls_color_code_from_spec(
    name: &str,
    fallback_kind: &str,
    colors: &LsColorSpec<'_>,
) -> Option<String> {
    // Portable annotations have no filesystem path. Preserve their ordered,
    // raw-pattern matching before the last class entry, unlike filesystem
    // suffix matching which decodes keys and gives the last match precedence.
    for suffix in colors.suffix_styles() {
        if name.ends_with(suffix.raw_pattern) || ls_colors_glob_match(suffix.raw_pattern, name) {
            return Some(suffix.style.clone());
        }
    }
    colors.class_code(fallback_kind)
}

#[cfg(test)]
pub(super) fn ls_color_type_code(colors: &str, kind: &str) -> Option<String> {
    LsColorSpec::parse(colors)?.class_code(kind)
}

#[cfg(test)]
pub(super) fn ls_color_suffix_code(colors: &str, path: &[u8]) -> Option<String> {
    LsColorSpec::parse(colors)?.suffix_code(path)
}

#[cfg(test)]
pub(super) fn ls_color_regular_file_code(
    colors: &str,
    path: &[u8],
    multihardlink: Option<&str>,
) -> Option<String> {
    let colors = LsColorSpec::parse(colors)?;
    ls_color_regular_file_code_from_spec(&colors, path, multihardlink)
}

#[cfg(test)]
pub(crate) fn ls_color_code_from_spec(
    name: &str,
    _path: Option<&Path>,
    fallback_kind: &str,
    colors: &str,
) -> Option<String> {
    let colors = LsColorSpec::parse(colors)?;
    annotated_ls_color_code_from_spec(name, fallback_kind, &colors)
}

#[cfg(test)]
pub(super) fn filename_ls_color_code(
    word: &[u8],
    replacement: &[u8],
    metadata: Option<&FilenameMetadata>,
    colors: &str,
) -> Option<String> {
    let colors = LsColorSpec::parse(colors)?;
    filename_ls_color_code_from_spec(word, replacement, metadata, &colors)
}
