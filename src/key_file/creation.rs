// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! Creates the key file: whole, durable, and never in the place of another one.

use std::io;
use std::path::Path;

use super::election::name_the_first;
use super::names::{
    FIRST_SUFFIX, OwnNames, beside, directory_of, remove_file_if_there, remove_what_is_beside,
};
use super::system::{System, ThisSystem};
use super::{KeyFileError, refuse_what_is_no_file};
use crate::{ObfuscationKey, RandomSourceFailed};

/// The key in the file at `path`, drawn and written there first when there is no such file. Several
/// programs that start together all get the same key, that of the first, whatever the file system.
///
/// Files already masked with a lost key read as noise with a new one: when `path` has no key and its
/// directory has files, look for the key before you call this.
///
/// # Errors
///
/// [`KeyFileError`]: a file of another length than a key, which stays as it is; the file system or the
/// random source failing.
pub fn read_or_create_key_file(path: &Path) -> Result<ObfuscationKey, KeyFileError> {
    read_or_create_key_file_on(&ThisSystem, path)
}

/// [`read_or_create_key_file`], on `system`.
pub(super) fn read_or_create_key_file_on(
    system: &impl System,
    path: &Path,
) -> Result<ObfuscationKey, KeyFileError> {
    if let Some(key) = system.read_key(path)? {
        finish_creation_of_another(system, path)?;
        return Ok(key);
    }
    let refusal = match create_key_file_on(system, path) {
        Ok(key) => return Ok(key),
        Err(refusal) => refusal,
    };
    // Another program may have named its key meanwhile.
    let Some(key) = system.read_key(path)? else {
        return Err(refusal);
    };
    finish_creation(system, path)?;
    Ok(key)
}

/// Draws a new key and writes it to a new file at `path`, durably: the file synced, then its
/// directory, so that the key's name survives a power loss before the files it masks do (a
/// masked file without its key could not be read back). The file takes its name once it is
/// whole: a program killed between its creation and its writing would otherwise leave an empty
/// one, which no later start could read. A key another program creates at `path` meanwhile stays,
/// since files may already be masked with it: of several that call this together, one is told that it
/// created the key, and the others that it exists. On a file system without hard links, such as exFAT, a
/// program that creates the file in another way must not do it at that moment.
///
/// # Errors
///
/// [`KeyFileError`]: the file already exists ([`read_or_create_key_file`] reads it), the file system or the
/// random source fails.
pub fn create_key_file(path: &Path) -> Result<ObfuscationKey, KeyFileError> {
    refuse_what_is_no_file(path)?;
    create_key_file_on(&ThisSystem, path)
}

/// [`create_key_file`], on `system`.
pub(super) fn create_key_file_on(
    system: &impl System,
    path: &Path,
) -> Result<ObfuscationKey, KeyFileError> {
    let random_error = |RandomSourceFailed| KeyFileError::RandomSourceFailed;
    let key = ObfuscationKey::drawn_from(|bytes| system.draw(bytes)).map_err(random_error)?;
    let own = OwnNames::beside(system, path).map_err(random_error)?;
    let file_error = |error: io::Error| KeyFileError::of_file_system(path, &error);
    refuse_a_taken_name(system, path).map_err(file_error)?;
    write_and_name(system, &own, key, path).map_err(file_error)?;
    let named_key = system.read_key(path)?;
    finish_creation(system, path)?;
    if named_key != Some(key) {
        return Err(file_error(io::ErrorKind::AlreadyExists.into()));
    }
    Ok(key)
}

/// Refuses, as already there, a `path` that names something.
fn refuse_a_taken_name(system: &impl System, path: &Path) -> io::Result<()> {
    if system.is_taken(path)? {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok(())
}

/// Writes `key` to a file of its own, then gives it the name `path`, unless another program does it first.
/// After an error, nothing of it is left.
fn write_and_name(
    system: &impl System,
    own: &OwnNames,
    key: ObfuscationKey,
    path: &Path,
) -> io::Result<()> {
    let named = write_whole_file(system, &own.writing, key)
        .and_then(|()| name_whole_file(system, own, path));
    if named.is_err() {
        // What failed first is what the caller must know: a disk that refused the writing may refuse this too.
        let _removed = remove_file_if_there(system, &own.writing).is_ok();
    }
    named
}

/// Writes `key` to a new file at `writing_path`, and makes it durable.
fn write_whole_file(
    system: &impl System,
    writing_path: &Path,
    key: ObfuscationKey,
) -> io::Result<()> {
    let mut file = system.create_file(writing_path)?;
    system.write(&mut file, key.as_bytes())?;
    system.sync(&file)
}

/// Gives the whole file this program wrote the name `path`, unless something already has it,
/// which is refused and stays. A hard link does both in one step, where a renaming replaces
/// what it finds; a file system without hard links (exFAT) has the [`election`](super::election) in its place.
fn name_whole_file(system: &impl System, own: &OwnNames, path: &Path) -> io::Result<()> {
    let named = match system.hard_link(&own.writing, path) {
        Err(refusal) if has_no_hard_links(&refusal) => name_the_first(system, own, path),
        linked => linked,
    };
    if named.is_err() {
        // The program that named the key first removes the writings of the others: what is then missing is
        // the writing, and what the caller must know is that the key exists.
        refuse_a_taken_name(system, path)?;
    }
    named
}

/// Whether `refusal` says that the file system knows no hard link, and not that the name is
/// taken.
#[cfg(not(windows))]
pub(super) fn has_no_hard_links(refusal: &io::Error) -> bool {
    /// `ENOTSUP` of macOS and the BSDs, what exFAT and FAT answer there: it has no kind of its own in
    /// the standard library. Elsewhere it is `EOPNOTSUPP`, which is `Unsupported`.
    const NOT_SUPPORTED: i32 = 45;

    let is_not_supported =
        cfg!(not(target_os = "linux")) && refusal.raw_os_error() == Some(NOT_SUPPORTED);
    is_not_supported
        || matches!(
            refusal.kind(),
            io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
        )
}

/// The same on Windows, which denies access to a file that another program is removing: that is no lack
/// of hard links.
#[cfg(windows)]
pub(super) fn has_no_hard_links(refusal: &io::Error) -> bool {
    /// `ERROR_INVALID_FUNCTION`, what FAT32 and exFAT answer.
    const INVALID_FUNCTION: i32 = 1;
    /// `ERROR_NOT_SUPPORTED`, what a folder shared over a network may answer.
    const NOT_SUPPORTED: i32 = 50;

    refusal.kind() == io::ErrorKind::Unsupported
        || matches!(
            refusal.raw_os_error(),
            Some(INVALID_FUNCTION | NOT_SUPPORTED)
        )
}

/// Makes the name of the key at `path` durable, then removes what creations have beside it: from then on, no
/// program needs it, and one still under way is told that the key exists.
fn finish_creation(system: &impl System, path: &Path) -> Result<(), KeyFileError> {
    sync_name_of(system, path)?;
    // The key is there, and durable: a file that cannot be removed beside it is no reason to refuse it.
    let _removed = remove_what_is_beside(system, path).is_ok();
    Ok(())
}

/// Finishes the creation of the key found at `path`, when the program that created it may not have done so. A
/// power loss could otherwise take the name of the key, and leave what the caller masked with it.
fn finish_creation_of_another(system: &impl System, path: &Path) -> Result<(), KeyFileError> {
    if !may_be_unfinished(system, path) {
        return Ok(());
    }
    match finish_creation(system, path) {
        // A program that may only read here is not one of those that create a key together.
        Err(KeyFileError::FileSystem {
            kind: io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem,
            ..
        }) => Ok(()),
        finished => finished,
    }
}

/// Whether something of its creation is still beside the key at `path`: the name it was written under, or the
/// directory of the election. Both go once the name of the key is durable.
fn may_be_unfinished(system: &impl System, path: &Path) -> bool {
    system.may_have_another_name(path)
        || system.is_taken(&beside(path, FIRST_SUFFIX)).unwrap_or(true)
}

/// Removes what a creation of the key at `path` left beside it when it was cut short, by a kill or by the
/// power, and nothing else. The creation of a key does it by itself: this is for a program that finds its
/// folder without a key, and wants to begin it again from nothing. No other program may be creating the key
/// at that moment.
///
/// # Errors
///
/// [`KeyFileError`], for an error of the file system.
pub fn remove_unfinished_key_files(path: &Path) -> Result<(), KeyFileError> {
    remove_what_is_beside(&ThisSystem, path)
        .map_err(|error| KeyFileError::of_file_system(path, &error))
}

/// Makes the name `path` durable.
pub(super) fn sync_name_of(system: &impl System, path: &Path) -> Result<(), KeyFileError> {
    if cfg!(windows) {
        sync_file_again(system, path)
    } else {
        sync_directory_of(system, path)
    }
}

/// Windows cannot sync a directory. The file, synced once more under its last name, has its
/// metadata written, and the name is part of it.
pub(super) fn sync_file_again(system: &impl System, path: &Path) -> Result<(), KeyFileError> {
    let file_error = |error: io::Error| KeyFileError::of_file_system(path, &error);
    let file = system.open_file(path).map_err(file_error)?;
    system.sync(&file).map_err(file_error)
}

/// Syncs the directory holding `path`, so that the file's name in it is durable.
fn sync_directory_of(system: &impl System, path: &Path) -> Result<(), KeyFileError> {
    let directory = directory_of(path);
    let directory_error = |error: io::Error| KeyFileError::of_file_system(directory, &error);
    let handle = system.open_directory(directory).map_err(directory_error)?;
    system.sync(&handle).map_err(directory_error)
}
