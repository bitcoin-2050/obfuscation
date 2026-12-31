// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! The file that holds the key, beside the files it masks: read, or created once and never replaced.

mod creation;
mod election;
mod held;
mod names;
mod system;

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::{KEY_SIZE_AS_OFFSET, OBFUSCATION_KEY_SIZE_BYTES, ObfuscationKey, RandomSourceFailed};

use held::once_released;

pub use creation::{create_key_file, read_or_create_key_file, remove_unfinished_key_files};

/// Why a key file could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyFileError {
    /// The file system refused.
    FileSystem {
        /// The key file, or its directory.
        path: PathBuf,
        /// What failed.
        kind: io::ErrorKind,
        /// The number the system gives to this failure, when it is the system's.
        system_code: Option<i32>,
    },
    /// The key file does not hold exactly one key.
    WrongLength {
        /// The key file.
        path: PathBuf,
        /// Its length.
        found_bytes: usize,
    },
    /// What has the name of the key is no file: a pipe, a socket or a device. It is not read, and stays.
    NotAFile {
        /// What has the name of the key.
        path: PathBuf,
    },
    /// A link has the name of the key, and leads to nothing: the disk of the key may be away. No key is made
    /// in its place.
    LinkToNothing {
        /// The link.
        path: PathBuf,
    },
    /// The operating system's random source failed.
    RandomSourceFailed,
}

impl fmt::Display for KeyFileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyFileError::FileSystem {
                path,
                kind,
                system_code,
            } => {
                write!(formatter, "obfuscation key {}: ", path.display())?;
                match system_code {
                    // The system's own words: some failures have no kind but "uncategorized".
                    Some(code) => io::Error::from_raw_os_error(*code).fmt(formatter),
                    None => kind.fmt(formatter),
                }
            }
            KeyFileError::WrongLength { path, found_bytes } => {
                let unit = if *found_bytes == 1 { "byte" } else { "bytes" };
                write!(
                    formatter,
                    "obfuscation key {} holds {found_bytes} {unit}, not {OBFUSCATION_KEY_SIZE_BYTES}",
                    path.display()
                )
            }
            KeyFileError::NotAFile { path } => {
                write!(
                    formatter,
                    "obfuscation key {} is not a file",
                    path.display()
                )
            }
            KeyFileError::LinkToNothing { path } => write!(
                formatter,
                "obfuscation key {} is a link to a file that is not there",
                path.display()
            ),
            KeyFileError::RandomSourceFailed => RandomSourceFailed.fmt(formatter),
        }
    }
}

impl std::error::Error for KeyFileError {}

impl KeyFileError {
    /// The refusal of the file system on `path`.
    fn of_file_system(path: &Path, error: &io::Error) -> KeyFileError {
        KeyFileError::FileSystem {
            path: path.to_path_buf(),
            kind: error.kind(),
            system_code: error.raw_os_error(),
        }
    }
}

/// The key in the file at `path`; `None` when there is no such file. Whatever the file is, no more than
/// nine bytes of it are read.
///
/// # Errors
///
/// [`KeyFileError`]: a file of another length than a key, something else than a file, a link that leads to
/// nothing, or the file system failing.
pub fn read_key_file(path: &Path) -> Result<Option<ObfuscationKey>, KeyFileError> {
    let file_error = |error: io::Error| KeyFileError::of_file_system(path, &error);
    refuse_what_is_no_file(path)?;
    let opened = once_released(|| {
        let file = File::open(path)?;
        let contents = first_bytes_of(&file)?;
        Ok((file, contents))
    });
    let (file, contents) = match opened {
        Ok(opened) => opened,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(file_error(error)),
    };
    if contents.len() <= OBFUSCATION_KEY_SIZE_BYTES {
        return key_of_contents(path, &contents).map(Some);
    }
    let file_bytes = file.metadata().map_err(file_error)?.len();
    Err(KeyFileError::WrongLength {
        path: path.to_path_buf(),
        found_bytes: usize::try_from(file_bytes).unwrap_or(usize::MAX),
    })
}

/// Refuses what cannot hold a key at `path`, before it is opened: to open a pipe waits for a program at its
/// other end, and a link to nothing would pass for a key that is not there. Any other answer of the file system
/// is left to the opening.
fn refuse_what_is_no_file(path: &Path) -> Result<(), KeyFileError> {
    match fs::metadata(path) {
        Ok(found) if !found.is_file() && !found.is_dir() => Err(KeyFileError::NotAFile {
            path: path.to_path_buf(),
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound && path.is_symlink() => {
            Err(KeyFileError::LinkToNothing {
                path: path.to_path_buf(),
            })
        }
        Ok(_) | Err(_) => Ok(()),
    }
}

/// The bytes of a key and one more: enough to tell a key from what is longer.
fn first_bytes_of(file: impl Read) -> io::Result<Vec<u8>> {
    let mut contents = Vec::with_capacity(OBFUSCATION_KEY_SIZE_BYTES + 1);
    file.take(KEY_SIZE_AS_OFFSET + 1)
        .read_to_end(&mut contents)?;
    Ok(contents)
}

/// The key `contents`, the bytes of the key file at `path`, hold.
///
/// # Errors
///
/// [`KeyFileError::WrongLength`] when they are not exactly one key.
pub fn key_of_contents(path: &Path, contents: &[u8]) -> Result<ObfuscationKey, KeyFileError> {
    let Ok(bytes) = <[u8; OBFUSCATION_KEY_SIZE_BYTES]>::try_from(contents) else {
        return Err(KeyFileError::WrongLength {
            path: path.to_path_buf(),
            found_bytes: contents.len(),
        });
    };
    Ok(ObfuscationKey::from_bytes(bytes))
}

#[cfg(test)]
mod tests;
