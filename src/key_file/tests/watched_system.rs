// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! A system with somebody who is told of each step before it is done, and may refuse it.

use std::io;
use std::path::{Path, PathBuf};

use crate::key_file::KeyFileError;
use crate::key_file::system::{Entries, System, ThisSystem};
use crate::{ObfuscationKey, RandomSourceFailed};

/// One step of the creation of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step<'path> {
    Draw,
    Read,
    CreateFile,
    Write,
    OpenToSync,
    /// With the path opened for it, or none for the file that was just written.
    Sync(Option<&'path Path>),
    HardLink {
        new_path: &'path Path,
    },
    Rename {
        new_path: &'path Path,
    },
    CreateDirectory,
    RemoveFile,
    RemoveDirectory,
    LookAt,
    List,
}

/// `system`, where `before` is asked before each step: its refusal is the answer of the system.
pub(super) struct WatchedSystem<Watched, Before> {
    pub(super) system: Watched,
    pub(super) before: Before,
}

/// The system of this machine, where `before` is asked before each step.
pub(super) fn watched<Before>(before: Before) -> WatchedSystem<ThisSystem, Before>
where
    Before: Fn(Step<'_>) -> io::Result<()>,
{
    let system = ThisSystem;
    WatchedSystem { system, before }
}

/// What is open, and the path it was opened at for a sync.
pub(super) struct WatchedOpen<Open> {
    open: Open,
    opened_at: Option<PathBuf>,
}

impl<Watched: System, Before: Fn(Step<'_>) -> io::Result<()>> System
    for WatchedSystem<Watched, Before>
{
    type Open = WatchedOpen<Watched::Open>;

    fn draw(&self, bytes: &mut [u8]) -> Result<(), RandomSourceFailed> {
        (self.before)(Step::Draw).map_err(|_| RandomSourceFailed)?;
        self.system.draw(bytes)
    }

    fn read_key(&self, path: &Path) -> Result<Option<ObfuscationKey>, KeyFileError> {
        (self.before)(Step::Read).map_err(|error| KeyFileError::of_file_system(path, &error))?;
        self.system.read_key(path)
    }

    fn create_file(&self, path: &Path) -> io::Result<Self::Open> {
        (self.before)(Step::CreateFile)?;
        let open = self.system.create_file(path)?;
        let opened_at = None;
        Ok(WatchedOpen { open, opened_at })
    }

    fn write(&self, file: &mut Self::Open, contents: &[u8]) -> io::Result<()> {
        (self.before)(Step::Write)?;
        self.system.write(&mut file.open, contents)
    }

    fn open_file(&self, path: &Path) -> io::Result<Self::Open> {
        (self.before)(Step::OpenToSync)?;
        let open = self.system.open_file(path)?;
        let opened_at = Some(path.to_path_buf());
        Ok(WatchedOpen { open, opened_at })
    }

    fn open_directory(&self, path: &Path) -> io::Result<Self::Open> {
        (self.before)(Step::OpenToSync)?;
        let open = self.system.open_directory(path)?;
        let opened_at = Some(path.to_path_buf());
        Ok(WatchedOpen { open, opened_at })
    }

    fn sync(&self, open: &Self::Open) -> io::Result<()> {
        (self.before)(Step::Sync(open.opened_at.as_deref()))?;
        self.system.sync(&open.open)
    }

    fn hard_link(&self, old_path: &Path, new_path: &Path) -> io::Result<()> {
        (self.before)(Step::HardLink { new_path })?;
        self.system.hard_link(old_path, new_path)
    }

    fn rename(&self, old_path: &Path, new_path: &Path) -> io::Result<()> {
        (self.before)(Step::Rename { new_path })?;
        self.system.rename(old_path, new_path)
    }

    fn create_directory(&self, path: &Path) -> io::Result<()> {
        (self.before)(Step::CreateDirectory)?;
        self.system.create_directory(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        (self.before)(Step::RemoveFile)?;
        self.system.remove_file(path)
    }

    fn remove_directory(&self, path: &Path) -> io::Result<()> {
        (self.before)(Step::RemoveDirectory)?;
        self.system.remove_directory(path)
    }

    fn is_taken(&self, path: &Path) -> io::Result<bool> {
        (self.before)(Step::LookAt)?;
        self.system.is_taken(path)
    }

    fn may_have_another_name(&self, path: &Path) -> bool {
        (self.before)(Step::LookAt).is_err() || self.system.may_have_another_name(path)
    }

    fn entries_of(&self, directory: &Path) -> io::Result<Entries> {
        (self.before)(Step::List)?;
        self.system.entries_of(directory)
    }
}

/// The answer of a file system without hard links, exFAT for one, before `step`.
pub(super) fn without_hard_links(step: Step<'_>) -> io::Result<()> {
    if matches!(step, Step::HardLink { .. }) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(())
}
