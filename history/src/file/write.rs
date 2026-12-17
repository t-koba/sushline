use super::*;

impl History {
    /// Write default file using the default [`HistoryWriteOptions`] (100 attempts).
    pub fn write_default_file(&self) -> io::Result<()> {
        self.write_default_file_with_options(HistoryWriteOptions::default())
    }

    /// Write the default file with explicit replacement policy.
    ///
    /// Replacement semantics default to [`Self::write_file`]; permission policy and
    /// collision exhaustion follow [`HistoryWriteOptions`].
    pub fn write_default_file_with_options(&self, options: HistoryWriteOptions) -> io::Result<()> {
        self.write_file_with_options(Self::default_file_path(), options)
    }

    /// Write file using the default [`HistoryWriteOptions`] (100 attempts).
    ///
    /// On Unix, with umask 022, full writes create missing destinations with
    /// mode `0o600` and replace existing mode-0644 destinations with mode `0o600`.
    /// On Unix, if `path` is a symlink (or a relative symlink chain) to an
    /// existing regular file, the write replaces that file while leaving the
    /// symlink(s) in place.
    pub fn write_file(&self, path: impl AsRef<Path>) -> io::Result<()> {
        self.write_file_with_options(path, HistoryWriteOptions::default())
    }

    /// Write a file with explicit replacement policy.
    ///
    /// Replacement semantics default to [`Self::write_file`]; permission policy and
    /// collision exhaustion follow [`HistoryWriteOptions`].
    pub fn write_file_with_options(
        &self,
        path: impl AsRef<Path>,
        options: HistoryWriteOptions,
    ) -> io::Result<()> {
        self.write_file_with_timestamps_and_options(path, false, options)
    }

    /// Write file with timestamps using the default [`HistoryWriteOptions`]
    /// (100 attempts).
    ///
    /// When enabled, writes stored timestamp bytes including any NUL suffix;
    /// unstamped entries stay bare. Stored stamps re-emit verbatim regardless
    /// of [`Self::comment_char`]; `false` strips all stamps. Entries gain
    /// their timestamps at [`Self::push`] creation time, never at write time.
    /// On Unix, with umask 022, full writes create missing destinations with
    /// mode `0o600` and replace existing mode-0644 destinations with mode `0o600`.
    /// On Unix, if `path` is a symlink (or a relative symlink chain) to an
    /// existing regular file, the write replaces that file while leaving the
    /// symlink(s) in place.
    pub fn write_file_with_timestamps(
        &self,
        path: impl AsRef<Path>,
        write_timestamps: bool,
    ) -> io::Result<()> {
        write_atomic(path.as_ref(), HistoryWriteOptions::default(), |file| {
            self.write_entries(file, write_timestamps)
        })
    }

    /// Write a file with timestamp selection and explicit replacement policy.
    ///
    /// Timestamp and replacement semantics follow
    /// [`Self::write_file_with_timestamps`], with permission policy and collision
    /// exhaustion controlled by [`HistoryWriteOptions`].
    pub fn write_file_with_timestamps_and_options(
        &self,
        path: impl AsRef<Path>,
        write_timestamps: bool,
        options: HistoryWriteOptions,
    ) -> io::Result<()> {
        write_atomic(path.as_ref(), options, |file| {
            self.write_entries(file, write_timestamps)
        })
    }

    /// Append to the default file, creating it if missing.
    pub fn append_default_file(&self, from: usize) -> io::Result<()> {
        self.append_default_file_with_options(from, HistoryAppendOptions::default())
    }

    /// Append to the default file with explicit missing-destination policy.
    pub fn append_default_file_with_options(
        &self,
        from: usize,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_file_with_options(Self::default_file_path(), from, options)
    }

    /// Append file, creating a missing destination even if no entries are selected.
    ///
    /// See [`Self::append_file_with_options`] for locking and creation policy.
    pub fn append_file(&self, path: impl AsRef<Path>, from: usize) -> io::Result<()> {
        self.append_file_with_options(path, from, HistoryAppendOptions::default())
    }

    /// Append a file with explicit missing-destination policy.
    ///
    /// Selection starts at the zero-based `from` entry. Existing files retain
    /// their mode; symlinks are followed. New files use mode `0o600` on Unix.
    /// On Unix and Windows, concurrent Sushline appends and truncations of the
    /// same history path are serialized across threads and processes: each
    /// holds an OS lock on the current file and verifies after locking that
    /// the path still names that file, retrying otherwise. Only these Sushline
    /// append and truncate calls participate; full writes and external writers
    /// remain uncoordinated and can replace or modify the path concurrently.
    /// On Windows the file is
    /// opened for write (not append) so the lock handle carries data access,
    /// then positioned at the end under the held lock. Appends are not
    /// crash-atomic; by default they do not request file synchronization.
    /// When [`HistoryAppendOptions::sync_data`] is set,
    /// [`std::fs::File::sync_data`] is called after writes and before the
    /// lock is released (before close on targets without that lock); sync
    /// errors propagate, file metadata may remain unsynchronized, and the
    /// parent directory is not synced. This does not make a new path crash-
    /// durable. Write errors propagate; on Unix and Windows, close errors are
    /// reported after successful writes and any requested sync.
    /// See [`HistoryAppendOptions`] for the fixture-scoped GNU missing-path
    /// compatibility opt-out.
    pub fn append_file_with_options(
        &self,
        path: impl AsRef<Path>,
        from: usize,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_file_with_timestamps_and_options(path, from, false, options)
    }

    /// Append the last `nelements` entries, creating the file if missing.
    pub fn append_last_to_file(&self, path: impl AsRef<Path>, nelements: usize) -> io::Result<()> {
        self.append_last_to_file_with_options(path, nelements, HistoryAppendOptions::default())
    }

    /// Append the last `nelements` entries with explicit missing-destination policy.
    pub fn append_last_to_file_with_options(
        &self,
        path: impl AsRef<Path>,
        nelements: usize,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        let from = self.entries.len().saturating_sub(nelements);
        self.append_file_with_options(path, from, options)
    }

    /// Append file with timestamps, creating a missing destination even if no
    /// entries are selected.
    ///
    /// When enabled, writes stored timestamp bytes including any NUL suffix;
    /// unstamped entries stay bare. Stored stamps re-emit verbatim regardless
    /// of [`Self::comment_char`]; `false` strips all stamps.
    /// File semantics follow [`Self::append_file_with_options`].
    pub fn append_file_with_timestamps(
        &self,
        path: impl AsRef<Path>,
        from: usize,
        write_timestamps: bool,
    ) -> io::Result<()> {
        self.append_file_with_timestamps_and_options(
            path,
            from,
            write_timestamps,
            HistoryAppendOptions::default(),
        )
    }

    /// Append with timestamp selection and explicit missing-destination policy.
    ///
    /// Timestamp semantics follow [`Self::append_file_with_timestamps`]; file
    /// semantics follow [`Self::append_file_with_options`].
    pub fn append_file_with_timestamps_and_options(
        &self,
        path: impl AsRef<Path>,
        from: usize,
        write_timestamps: bool,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        let path = path.as_ref();
        #[cfg(any(unix, windows))]
        {
            let (mut guard, existed) = loop {
                #[cfg(unix)]
                let existed = fs::metadata(path).is_ok();
                #[cfg(not(unix))]
                let existed = false;
                let mut append_opts = OpenOptions::new();
                append_opts.create(options.create_missing);
                #[cfg(unix)]
                append_opts.append(true);
                #[cfg(windows)]
                {
                    // LockFileEx requires GENERIC_READ or GENERIC_WRITE; an
                    // append-only handle (FILE_APPEND_DATA) fails with
                    // ERROR_ACCESS_DENIED, and `write(true)` is a no-op when
                    // `append(true)` is set. Open for write and seek under the
                    // lock.
                    append_opts.write(true);
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    append_opts.mode(0o600);
                }
                let file = append_opts.open(path)?;
                #[cfg(test)]
                tests::pause_append_after_open();
                let mut guard = AppendGuard::acquire(file)?;
                if same_locked_file(guard.file_mut(), path)? {
                    break (guard, existed);
                }
            };
            #[cfg(unix)]
            if options.create_missing && !existed {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            }
            #[cfg(not(unix))]
            let _ = existed;
            #[cfg(windows)]
            guard.file_mut().seek(io::SeekFrom::End(0))?;
            for entry in self.entries.iter().skip(from) {
                write_entry(guard.file_mut(), entry, write_timestamps)?;
            }
            if options.sync_data {
                sync_append_file_data(guard.file_mut())?;
            }
            // Report close errors; file synchronization is only requested when
            // `options.sync_data` is set.
            guard.close()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let mut append_opts = OpenOptions::new();
            append_opts.create(options.create_missing);
            append_opts.append(true);
            let mut file = append_opts.open(path)?;
            for entry in self.entries.iter().skip(from) {
                write_entry(&mut file, entry, write_timestamps)?;
            }
            if options.sync_data {
                sync_append_file_data(&file)?;
            }
            close_file(file)
        }
    }

    /// Append new entries to the default file, creating it if missing.
    pub fn append_new_to_default_file(&mut self) -> io::Result<()> {
        self.append_new_to_default_file_with_options(HistoryAppendOptions::default())
    }

    /// Append new entries to the default file with explicit missing-destination policy.
    pub fn append_new_to_default_file_with_options(
        &mut self,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_new_to_file_with_options(Self::default_file_path(), options)
    }

    /// Append new entries to the default file with timestamps, creating it if missing.
    pub fn append_new_to_default_file_with_timestamps(
        &mut self,
        write_timestamps: bool,
    ) -> io::Result<()> {
        self.append_new_to_file_with_timestamps(Self::default_file_path(), write_timestamps)
    }

    /// Append new entries to the default file with timestamp selection and
    /// explicit missing-destination policy.
    pub fn append_new_to_default_file_with_timestamps_and_options(
        &mut self,
        write_timestamps: bool,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_new_to_file_with_timestamps_and_options(
            Self::default_file_path(),
            write_timestamps,
            options,
        )
    }

    /// Append new entries to a file, creating it if missing.
    pub fn append_new_to_file(&mut self, path: impl AsRef<Path>) -> io::Result<()> {
        self.append_new_to_file_with_options(path, HistoryAppendOptions::default())
    }

    /// Append new entries with explicit missing-destination policy.
    ///
    /// The loaded-entry boundary advances only after a successful append,
    /// including close. File semantics follow [`Self::append_file_with_options`].
    pub fn append_new_to_file_with_options(
        &mut self,
        path: impl AsRef<Path>,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_new_to_file_with_timestamps_and_options(path, false, options)
    }

    /// Append new entries with timestamps, creating the file if missing.
    pub fn append_new_to_file_with_timestamps(
        &mut self,
        path: impl AsRef<Path>,
        write_timestamps: bool,
    ) -> io::Result<()> {
        self.append_file_with_timestamps_and_options(
            path,
            self.file_loaded_len,
            write_timestamps,
            HistoryAppendOptions::default(),
        )?;
        self.file_loaded_len = self.entries.len();
        Ok(())
    }

    /// Append new entries with timestamp selection and explicit missing-destination
    /// policy. The loaded-entry boundary advances only after success, including close.
    ///
    /// Timestamp and file semantics follow
    /// [`Self::append_file_with_timestamps_and_options`].
    pub fn append_new_to_file_with_timestamps_and_options(
        &mut self,
        path: impl AsRef<Path>,
        write_timestamps: bool,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_file_with_timestamps_and_options(
            path,
            self.file_loaded_len,
            write_timestamps,
            options,
        )?;
        self.file_loaded_len = self.entries.len();
        Ok(())
    }

    /// Truncate a file to a suffix selected by its physical LF bytes.
    ///
    /// For a nonzero limit, if the number of LF bytes is at most `max_len`,
    /// the exact bytes and existing file mode are preserved. Otherwise, a
    /// rewrite uses mode `0600` on Unix for history privacy. A zero limit
    /// empties every nonempty file, including one with no LF bytes; an already
    /// empty file is preserved. A nonzero limit keeps the bytes after the first
    /// (LF count - `max_len`) LF bytes, including any unterminated tail.
    /// Timestamp records and blank lines count as physical lines. The byte
    /// results match the tested GNU History 8.3 fixtures.
    ///
    /// Uses the default [`HistoryWriteOptions`] (100 attempts).
    pub fn truncate_file(path: impl AsRef<Path>, max_len: usize) -> io::Result<()> {
        Self::truncate_file_with_options(path, max_len, HistoryWriteOptions::default())
    }

    /// Truncate a file with explicit replacement policy.
    ///
    /// Suffix selection follows [`Self::truncate_file`]; permission policy and
    /// collision exhaustion follow [`HistoryWriteOptions`]. On Unix and
    /// Windows, the read, suffix selection, and atomic replacement hold the
    /// same file lock as [`Self::append_file_with_options`], serializing
    /// cooperating Sushline appends and truncations across threads and
    /// processes. Full writes and external writers that do not take that lock
    /// do not participate.
    pub fn truncate_file_with_options(
        path: impl AsRef<Path>,
        max_len: usize,
        options: HistoryWriteOptions,
    ) -> io::Result<()> {
        let path = path.as_ref();
        let dest = effective_write_path(path, options.maximum_symlink_hops.get())?;
        #[cfg(any(unix, windows))]
        let mut source = loop {
            if dest_is_non_regular(&dest) {
                return Err(truncate_requires_regular_file());
            }
            let file = fs::File::open(&dest)?;
            file.lock()?;
            if same_locked_file(&file, &dest)? {
                if !file.metadata()?.file_type().is_file() {
                    return Err(truncate_requires_regular_file());
                }
                #[cfg(test)]
                tests::pause_truncate_after_lock();
                break file;
            }
        };
        #[cfg(not(any(unix, windows)))]
        let mut source = {
            if dest_is_non_regular(&dest) {
                return Err(truncate_requires_regular_file());
            }
            fs::File::open(&dest)?
        };
        let max_len = max_len as u64;
        if max_len == 0 {
            if source.metadata()?.len() == 0 {
                return Ok(());
            }
            return write_atomic(path, options, |_| Ok(()));
        }
        let Some(needed_lf) = max_len.checked_add(1) else {
            return Ok(());
        };
        let Some(start) = find_truncate_start(&mut source, needed_lf)? else {
            return Ok(());
        };
        source.seek(SeekFrom::Start(start))?;
        write_atomic(path, options, |file| {
            io::copy(&mut source, file).map(|_| ())
        })
    }

    fn write_entries(&self, file: &mut fs::File, write_timestamps: bool) -> io::Result<()> {
        for entry in &self.entries {
            write_entry(file, entry, write_timestamps)?;
        }
        Ok(())
    }
}

#[cfg(any(unix, windows))]
struct AppendGuard {
    file: Option<fs::File>,
}

#[cfg(any(unix, windows))]
impl AppendGuard {
    fn acquire(file: fs::File) -> io::Result<Self> {
        file.lock()?;
        Ok(Self { file: Some(file) })
    }

    fn file_mut(&mut self) -> &mut fs::File {
        self.file.as_mut().expect("append guard holds a file")
    }

    fn close(mut self) -> io::Result<()> {
        let file = self.file.take().expect("append guard holds a file");
        let _ = file.unlock();
        close_file(file)
    }
}

#[cfg(any(unix, windows))]
impl Drop for AppendGuard {
    fn drop(&mut self) {
        if let Some(file) = self.file.as_ref() {
            let _ = file.unlock();
        }
    }
}

// A locked descriptor can still refer to an inode that a replacement just
// unlinked from the named path. Revalidate after locking so a waiting writer
// retries against the current path instead of writing the replaced file.
#[cfg(any(unix, windows))]
fn same_locked_file(file: &fs::File, path: &Path) -> io::Result<bool> {
    #[cfg(unix)]
    {
        let file_metadata = file.metadata()?;
        let path_metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        use std::os::unix::fs::MetadataExt;
        Ok(
            file_metadata.dev() == path_metadata.dev()
                && file_metadata.ino() == path_metadata.ino(),
        )
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;

        // Query the named file's identity without requiring data-read access.
        let path_file = match fs::OpenOptions::new().access_mode(0).open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        Ok(windows_file_identity(file)? == windows_file_identity(&path_file)?)
    }
}

#[cfg(windows)]
fn windows_file_identity(file: &fs::File) -> io::Result<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` holds a valid open handle and `info` points to writable memory.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

fn truncate_requires_regular_file() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "history truncate requires a regular file",
    )
}

// With a nonzero limit, the `(max_len + 1)`th LF from the end is the cut
// point; backward scanning avoids reading the discarded prefix for short suffixes.
fn find_truncate_start(file: &mut fs::File, needed_lf: u64) -> io::Result<Option<u64>> {
    let mut end = file.metadata()?.len();
    let mut remaining = needed_lf;
    let mut buffer = vec![0; HISTORY_TRUNCATE_BUFFER_SIZE];
    while end > 0 {
        let start = end.saturating_sub(buffer.len() as u64);
        let len = (end - start) as usize;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buffer[..len])?;
        for offset in (0..len).rev() {
            if buffer[offset] == b'\n' {
                remaining -= 1;
                if remaining == 0 {
                    return Ok(Some(start + offset as u64 + 1));
                }
            }
        }
        end = start;
    }
    Ok(None)
}

pub(super) fn write_atomic(
    path: &Path,
    options: HistoryWriteOptions,
    write_tmp: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let dest = effective_write_path(path, options.maximum_symlink_hops.get())?;
    #[cfg(unix)]
    let preserved_permissions = if options.preserve_symlink_target_mode {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() => match fs::metadata(&dest) {
                Ok(target) if target.is_file() => Some(target.permissions()),
                Ok(_) => None,
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error),
            },
            Ok(_) => None,
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    if dest_is_non_regular(&dest) {
        return write_in_place(path, write_tmp);
    }
    let base = history_tmp_path(&dest);
    for _ in 0..options.temporary_file_attempts.get() {
        let nonce = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        let nonce = tests::TMP_NONCE.with(|next| {
            next.get()
                .inspect(|nonce| next.set(Some(nonce.wrapping_add(1))))
                .unwrap_or(nonce)
        });
        let tmp = unique_tmp_path(&base, nonce);
        let mut tmp_opts = OpenOptions::new();
        tmp_opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            tmp_opts.mode(0o600);
        }
        let file = match tmp_opts.open(&tmp) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let result = (|| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
            }
            let mut file = file;
            write_tmp(&mut file)?;
            // Publish only after a successful close; no fsync is requested.
            close_file(file)?;
            #[cfg(unix)]
            if let Some(permissions) = preserved_permissions {
                fs::set_permissions(&tmp, permissions)?;
            }
            fs::rename(&tmp, &dest)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        return result;
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create unique history tmp file",
    ))
}

fn dest_is_non_regular(dest: &Path) -> bool {
    fs::metadata(dest)
        .map(|metadata| !metadata.file_type().is_file())
        .unwrap_or(false)
}

pub(super) fn write_in_place(
    path: &Path,
    write_tmp: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    write_tmp(&mut file)?;
    // Report close errors without requesting fsync or crash durability.
    close_file(file)
}

fn sync_append_file_data(file: &fs::File) -> io::Result<()> {
    #[cfg(test)]
    {
        tests::SYNC_DATA_CALLS.with(|calls| calls.set(calls.get() + 1));
        if tests::FAIL_SYNC_DATA.with(|fail| fail.replace(false)) {
            return Err(io::Error::other("injected sync_data error"));
        }
    }
    file.sync_data()
}

// Consume ownership before closing: a failed close must never be retried, even
// on EINTR, because the descriptor/handle may already have been released.
fn close_file(file: fs::File) -> io::Result<()> {
    close_file_os(file)?;
    #[cfg(test)]
    if tests::FAIL_CLOSE.with(|fail| fail.replace(false)) {
        return Err(io::Error::other("injected close error"));
    }
    Ok(())
}

#[cfg(unix)]
fn close_file_os(file: fs::File) -> io::Result<()> {
    use std::os::fd::IntoRawFd;

    // SAFETY: into_raw_fd transfers sole ownership; close is called exactly once.
    if unsafe { libc::close(file.into_raw_fd()) } == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn close_file_os(file: fs::File) -> io::Result<()> {
    use std::os::windows::io::IntoRawHandle;

    // SAFETY: into_raw_handle transfers sole ownership of this file handle;
    // CloseHandle is called exactly once and the handle is never reused here.
    if unsafe { windows_sys::Win32::Foundation::CloseHandle(file.into_raw_handle()) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(any(unix, windows)))]
fn close_file_os(file: fs::File) -> io::Result<()> {
    // No checked close binding on these targets: retain drop-only behavior.
    drop(file);
    Ok(())
}

fn effective_write_path(path: &Path, maximum_hops: usize) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    let mut hops = 0;
    loop {
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(current),
            Err(error) => return Err(error),
        };
        if !metadata.file_type().is_symlink() {
            return Ok(current);
        }
        if hops == maximum_hops {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "too many symbolic links in history path",
            ));
        }
        hops += 1;

        let target = fs::read_link(&current)?;
        current = if target.is_absolute() {
            target
        } else {
            current
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .join(target)
        };
    }
}

pub(super) fn unique_tmp_path(base: &Path, nonce: u64) -> PathBuf {
    let mut name = base.as_os_str().to_owned();
    name.push(format!(".{}-{nonce}", std::process::id()));
    PathBuf::from(name)
}

fn write_entry(
    file: &mut fs::File,
    entry: &HistoryEntry,
    write_timestamps: bool,
) -> io::Result<()> {
    if write_timestamps && let Some(timestamp) = &entry.timestamp {
        file.write_all(timestamp)?;
        file.write_all(b"\n")?;
    }
    file.write_all(&entry.line_bytes)?;
    file.write_all(b"\n")
}

pub(super) fn history_tmp_path(path: &Path) -> std::path::PathBuf {
    path.with_extension(format!(
        "{}tmp",
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| format!("{ext}."))
            .unwrap_or_default()
    ))
}
