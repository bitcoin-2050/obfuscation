// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! Names a key on a file system without hard links, such as exFAT, that of USB sticks and memory cards.
//!
//! There, only a renaming gives a whole file its name in one step, and it replaces what it finds: of two programs that
//! look, see the name free and rename, the second would replace the key that the first one already masks with. But a
//! directory is never renamed onto one that holds something. So each program puts its whole key in a directory of its
//! own, and renames this directory to one name, the same for all: the first program has it, and the others are
//! refused.
//!
//! Only the key in that directory may become the key file, and any program does it, so that nobody waits for one that
//! was killed. No key replaces another, because a directory is elected only when the one before is empty: its key has
//! become the key file, or was withdrawn. Each key has a name of its own until then, and leaves it once.

use std::io;
use std::path::{Path, PathBuf};

use super::names::{
    FIRST_SUFFIX, OwnNames, beside, remove_directory_of_election, remove_file_if_there,
    while_denied, writings_in,
};
use super::system::System;

/// How many elections a program stands for. There is another one only when the program that was elected failed, and
/// withdrew its key.
const ELECTIONS: usize = 100;

/// Gives the name `path` to the first whole key: the one this program wrote under its own names, unless another
/// program comes first or came before. It is for the caller to see which.
///
/// The directory of the elected key stays, empty, until the name `path` is durable.
pub(super) fn name_the_first(system: &impl System, own: &OwnNames, path: &Path) -> io::Result<()> {
    let named = stand_until_named(system, own, path);
    // What remains of this program is of no use now, and the naming alone matters to the caller.
    let _withdrawn = withdraw(system, own, path).is_ok();
    if named.is_err() {
        let first_directory = beside(path, FIRST_SUFFIX);
        let _was_empty = system.remove_directory(&first_directory).is_ok();
    }
    named
}

/// Stands for the election until a key has the name `path`.
fn stand_until_named(system: &impl System, own: &OwnNames, path: &Path) -> io::Result<()> {
    system.create_directory(&own.directory)?;
    system.rename(&own.writing, &own.key_in(&own.directory))?;
    for _ in 0..ELECTIONS {
        while_denied(|| {
            stand(system, &own.directory, path)?;
            name_the_elected(system, path)
        })?;
        if system.is_taken(path)? {
            return Ok(());
        }
    }
    Err(io::ErrorKind::ResourceBusy.into())
}

/// Removes the key of this program from where the election has it.
fn withdraw(system: &impl System, own: &OwnNames, path: &Path) -> io::Result<()> {
    remove_file_if_there(system, &own.key_in(&beside(path, FIRST_SUFFIX)))?;
    remove_directory_of_election(system, &own.directory, path)
}

/// Gives `own_directory` the name that only the first one has, unless there was a first one.
fn stand(system: &impl System, own_directory: &Path, path: &Path) -> io::Result<()> {
    if has_a_first(system, path)? {
        return Ok(());
    }
    let first_directory = beside(path, FIRST_SUFFIX);
    // Windows renames no directory onto another one, even empty. One that holds something stays, and
    // whatever else refuses the removal refuses the renaming, which says it.
    let _was_empty = system.remove_directory(&first_directory).is_ok();
    match system.rename(own_directory, &first_directory) {
        Err(refusal) if !has_a_first(system, path)? => Err(refusal),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Whether a program was the first: its key waits for its name, or has it.
fn has_a_first(system: &impl System, path: &Path) -> io::Result<bool> {
    Ok(elected_key(system, path)?.is_some() || system.is_taken(path)?)
}

/// The key that waits for the name `path`.
fn elected_key(system: &impl System, path: &Path) -> io::Result<Option<PathBuf>> {
    match writings_in(system, &beside(path, FIRST_SUFFIX), path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        listed => Ok(listed?.pop()),
    }
}

/// Gives the elected key the name `path`, unless it was done.
fn name_the_elected(system: &impl System, path: &Path) -> io::Result<()> {
    let Some(elected) = elected_key(system, path)? else {
        return Ok(());
    };
    // Looked at after the elected key, never before: a name still free now is free for as long as this key is
    // where it was seen. Once it is gone from there, the renaming finds nothing.
    if system.is_taken(path)? {
        return Ok(());
    }
    match system.rename(&elected, path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        renamed => renamed,
    }
}
