// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! What stands beside a key while it is created: its names, and their removal.
//!
//! For the key `xor.dat`:
//!
//! - `xor.dat.new-3f9a01c27be4d856` is the file where one program writes its key;
//! - `xor.dat.first-3f9a01c27be4d856` and `xor.dat.first` are directories of the [`election`](super::election).

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use super::system::System;
use crate::RandomSourceFailed;

/// What a key file is called while it is written, before a number of its own.
pub(super) const WRITING_SUFFIX: &str = ".new";
/// The directory of the first key, and, before a number, that of a program that would be the first.
pub(super) const FIRST_SUFFIX: &str = ".first";
/// The hexadecimal digits of these numbers.
const NUMBER_DIGITS: usize = 16;

/// `path`, then `suffix`.
pub(super) fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// What one program calls its files while it creates a key. No other call has these names: two programs creating the
/// same key would otherwise write the same file, and the one told that it created it could hold a key the
/// file does not.
pub(super) struct OwnNames {
    /// The file where it writes its key.
    pub(super) writing: PathBuf,
    /// The directory with which it stands for the [`election`](super::election).
    pub(super) directory: PathBuf,
}

impl OwnNames {
    /// New names beside the key at `path`.
    pub(super) fn beside(
        system: &impl System,
        path: &Path,
    ) -> Result<OwnNames, RandomSourceFailed> {
        let mut number = [0; size_of::<u64>()];
        system.draw(&mut number)?;
        let number = u64::from_be_bytes(number);
        let numbered = |suffix: &str| beside(path, &format!("{suffix}-{number:0NUMBER_DIGITS$x}"));
        Ok(OwnNames {
            writing: numbered(WRITING_SUFFIX),
            directory: numbered(FIRST_SUFFIX),
        })
    }

    /// Where its key is in `directory`, one of the election.
    pub(super) fn key_in(&self, directory: &Path) -> PathBuf {
        directory.join(self.writing.file_name().unwrap_or_default())
    }
}

/// Whether `file_name` is the one of the key at `path`, then `suffix`, alone or followed by a dash and a number.
fn is_beside(path: &Path, suffix: &str, file_name: &OsStr) -> bool {
    let after_key = path.file_name().and_then(|key_name| {
        file_name
            .as_encoded_bytes()
            .strip_prefix(key_name.as_encoded_bytes())
    });
    let after_suffix = after_key.and_then(|rest| rest.strip_prefix(suffix.as_bytes()));
    match after_suffix {
        Some([]) => true,
        Some([b'-', digits @ ..]) => {
            digits.len() == NUMBER_DIGITS && digits.iter().all(u8::is_ascii_hexdigit)
        }
        Some(_) | None => false,
    }
}

/// The files of `directory` where a program writes, or wrote, the key of `path`.
pub(super) fn writings_in(
    system: &impl System,
    directory: &Path,
    path: &Path,
) -> io::Result<Vec<PathBuf>> {
    let mut writings = system.entries_of(directory)?.files;
    writings.retain(|file| has_name_beside(path, WRITING_SUFFIX, file));
    Ok(writings)
}

fn has_name_beside(path: &Path, suffix: &str, entry: &Path) -> bool {
    entry
        .file_name()
        .is_some_and(|file_name| is_beside(path, suffix, file_name))
}

/// Removes what creations of the key at `path` have beside it, and nothing else: a file or a directory of
/// somebody that has such a name stays, with what it holds.
pub(super) fn remove_what_is_beside(system: &impl System, path: &Path) -> io::Result<()> {
    if path.file_name().is_none() {
        return Ok(());
    }
    let entries = system.entries_of(directory_of(path))?;
    for file in entries.files {
        if has_name_beside(path, WRITING_SUFFIX, &file) {
            remove_file_if_there(system, &file)?;
        }
    }
    for directory in entries.directories {
        if has_name_beside(path, FIRST_SUFFIX, &directory) {
            remove_directory_of_election(system, &directory, path)?;
        }
    }
    Ok(())
}

/// Removes `directory`, one of the election of the key at `path`, unless it holds something else than keys.
pub(super) fn remove_directory_of_election(
    system: &impl System,
    directory: &Path,
    path: &Path,
) -> io::Result<()> {
    let writings = match writings_in(system, directory, path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        listed => listed?,
    };
    for writing in writings {
        remove_file_if_there(system, &writing)?;
    }
    match while_denied(|| system.remove_directory(directory)) {
        Err(error) if is_absent_or_full(&error) => Ok(()),
        removed => removed,
    }
}

/// Whether a directory was not removed because it is gone, or because it holds something.
fn is_absent_or_full(refusal: &io::Error) -> bool {
    matches!(
        refusal.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
    )
}

/// Removes the file at `path`, unless another program already did.
pub(super) fn remove_file_if_there(system: &impl System, path: &Path) -> io::Result<()> {
    match while_denied(|| system.remove_file(path)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// How many times a step that is denied is tried again. Windows denies access to a file for as long as another
/// program removes it or an antivirus reads it: a moment later the file is gone, or free.
const RETRIES: usize = if cfg!(windows) { 40 } else { 0 };
/// How long that other program is given before the next attempt.
const PAUSE_BETWEEN_ATTEMPTS: Duration = Duration::from_millis(5);

/// What `attempt` gives, tried again for a while when access is denied.
pub(super) fn while_denied(mut attempt: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut retries_left = RETRIES;
    loop {
        let result = attempt();
        let is_denied =
            matches!(&result, Err(error) if error.kind() == io::ErrorKind::PermissionDenied);
        if !is_denied || retries_left == 0 {
            return result;
        }
        retries_left -= 1;
        thread::sleep(PAUSE_BETWEEN_ATTEMPTS);
    }
}

/// The directory holding `path`.
pub(super) fn directory_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        Some(_) | None => Path::new("."),
    }
}
