// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! What the creation of a key asks of the operating system, one step at a time. The tests put a system of their own in
//! its place, which stops a program between two steps, or notes what was made durable.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::held::once_released;
use super::{KeyFileError, read_key_file};
use crate::{ObfuscationKey, RandomSourceFailed};

/// An operating system, as the creation of a key needs it.
pub(super) trait System {
    /// A file or a directory that is open.
    type Open;

    /// Fills `bytes` with random ones.
    fn draw(&self, bytes: &mut [u8]) -> Result<(), RandomSourceFailed>;

    /// The key in the file at `path`, as [`read_key_file`] gives it.
    fn read_key(&self, path: &Path) -> Result<Option<ObfuscationKey>, KeyFileError>;

    /// Creates an empty file, unless the name is taken.
    fn create_file(&self, path: &Path) -> io::Result<Self::Open>;

    /// Writes all of `contents` to `file`.
    fn write(&self, file: &mut Self::Open, contents: &[u8]) -> io::Result<()>;

    /// Opens the file at `path` for its [`System::sync`].
    fn open_file(&self, path: &Path) -> io::Result<Self::Open>;

    /// Opens the directory at `path` for its [`System::sync`].
    fn open_directory(&self, path: &Path) -> io::Result<Self::Open>;

    /// Makes what a file holds durable; for a directory, the names in it.
    fn sync(&self, open: &Self::Open) -> io::Result<()>;

    /// Gives the file at `old_path` a second name, unless it is taken.
    fn hard_link(&self, old_path: &Path, new_path: &Path) -> io::Result<()>;

    /// Renames a file, which replaces another one; or a directory, which never replaces one that holds something.
    fn rename(&self, old_path: &Path, new_path: &Path) -> io::Result<()>;

    /// Creates an empty directory, unless the name is taken.
    fn create_directory(&self, path: &Path) -> io::Result<()>;

    /// Removes a file.
    fn remove_file(&self, path: &Path) -> io::Result<()>;

    /// Removes a directory, when it is empty.
    fn remove_directory(&self, path: &Path) -> io::Result<()>;

    /// Whether anything has the name `path`: a link counts, wherever it leads.
    fn is_taken(&self, path: &Path) -> io::Result<bool>;

    /// Whether the file at `path` may have another name than this one.
    fn may_have_another_name(&self, path: &Path) -> bool;

    /// The files and the directories right in `directory`; a link is neither.
    fn entries_of(&self, directory: &Path) -> io::Result<Entries>;
}

/// What is right in a directory.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Entries {
    pub(super) files: Vec<PathBuf>,
    pub(super) directories: Vec<PathBuf>,
}

/// The operating system of this machine.
pub(super) struct ThisSystem;

impl System for ThisSystem {
    type Open = File;

    fn draw(&self, bytes: &mut [u8]) -> Result<(), RandomSourceFailed> {
        getrandom::fill(bytes).map_err(|_| RandomSourceFailed)
    }

    fn read_key(&self, path: &Path) -> Result<Option<ObfuscationKey>, KeyFileError> {
        read_key_file(path)
    }

    fn create_file(&self, path: &Path) -> io::Result<File> {
        File::create_new(path)
    }

    fn write(&self, file: &mut File, contents: &[u8]) -> io::Result<()> {
        file.write_all(contents)
    }

    fn open_file(&self, path: &Path) -> io::Result<File> {
        // Windows refuses to sync a file opened for reading alone, and to open for writing one that is being copied.
        once_released(|| OpenOptions::new().write(true).open(path))
    }

    fn open_directory(&self, path: &Path) -> io::Result<File> {
        File::open(path)
    }

    fn sync(&self, open: &File) -> io::Result<()> {
        open.sync_all()
    }

    fn hard_link(&self, old_path: &Path, new_path: &Path) -> io::Result<()> {
        once_released(|| fs::hard_link(old_path, new_path))
    }

    fn rename(&self, old_path: &Path, new_path: &Path) -> io::Result<()> {
        once_released(|| fs::rename(old_path, new_path))
    }

    fn create_directory(&self, path: &Path) -> io::Result<()> {
        fs::create_dir(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        once_released(|| fs::remove_file(path))
    }

    fn remove_directory(&self, path: &Path) -> io::Result<()> {
        once_released(|| fs::remove_dir(path))
    }

    fn is_taken(&self, path: &Path) -> io::Result<bool> {
        match fs::symlink_metadata(path) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    #[cfg(unix)]
    fn may_have_another_name(&self, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;

        fs::metadata(path).map_or(true, |key_file| key_file.nlink() > 1)
    }

    /// The standard library does not say it on other systems.
    #[cfg(not(unix))]
    fn may_have_another_name(&self, _path: &Path) -> bool {
        true
    }

    fn entries_of(&self, directory: &Path) -> io::Result<Entries> {
        let mut entries = Entries::default();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                // Another program removed it since the directory was opened.
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if kind.is_file() {
                entries.files.push(entry.path());
            } else if kind.is_dir() {
                entries.directories.push(entry.path());
            }
        }
        Ok(entries)
    }
}
