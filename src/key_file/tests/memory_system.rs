// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! A file system in memory: it answers in no time, so a test can play thousands of orders of the steps of several programs.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

// `ThisSystem` and `answers_of` serve the comparison with a real disk alone, which is for Unix.
#[cfg(unix)]
use crate::key_file::system::ThisSystem;
use crate::key_file::system::{Entries, System};
use crate::key_file::{KeyFileError, key_of_contents};
use crate::{ObfuscationKey, RandomSourceFailed};

/// What tells file systems apart when a key is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileSystem {
    WithHardLinks,
    /// exFAT, on Linux and macOS.
    WithoutHardLinks,
    /// exFAT on Windows, which renames no directory onto another, even empty, and denies it.
    WithoutHardLinksOnWindows,
}

pub(super) const EACH_FILE_SYSTEM: [FileSystem; 3] = [
    FileSystem::WithHardLinks,
    FileSystem::WithoutHardLinks,
    FileSystem::WithoutHardLinksOnWindows,
];

pub(super) type Contents = Arc<Mutex<Vec<u8>>>;

#[derive(Debug, Clone)]
pub(super) enum Entry {
    File(Contents),
    Directory,
}

/// The disk that several programs share.
pub(super) struct MemoryDisk {
    kind: FileSystem,
    entries: Mutex<BTreeMap<PathBuf, Entry>>,
}

impl MemoryDisk {
    /// A disk with one directory, empty.
    pub(super) fn new(kind: FileSystem, directory: &Path) -> MemoryDisk {
        let entries = Mutex::new(BTreeMap::from([(
            directory.to_path_buf(),
            Entry::Directory,
        )]));
        MemoryDisk { kind, entries }
    }

    fn entries(&self) -> MutexGuard<'_, BTreeMap<PathBuf, Entry>> {
        self.entries.lock().unwrap()
    }

    pub(super) fn holds(&self, path: &Path) -> bool {
        self.entries().contains_key(path)
    }

    /// The names of what is in `directory`, sorted.
    pub(super) fn names_in(&self, directory: &Path) -> Vec<String> {
        let entries = self.entries();
        let inside = entries
            .keys()
            .filter(|path| path.parent() == Some(directory));
        inside
            .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect()
    }
}

/// One program on a [`MemoryDisk`]. What it draws is its first number, then the numbers after it.
pub(super) struct MemorySystem<'disk> {
    disk: &'disk MemoryDisk,
    number: Cell<u64>,
}

impl MemorySystem<'_> {
    pub(super) fn new(disk: &MemoryDisk, first_number: u64) -> MemorySystem<'_> {
        let number = Cell::new(first_number);
        MemorySystem { disk, number }
    }
}

/// Refuses a new entry at `path` when its directory is not there, or when the name is taken.
fn refuse_if_not_free(entries: &BTreeMap<PathBuf, Entry>, path: &Path) -> io::Result<()> {
    if !matches!(entries.get(path.parent().unwrap()), Some(Entry::Directory)) {
        return Err(io::ErrorKind::NotFound.into());
    }
    if entries.contains_key(path) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok(())
}

fn has_entries(entries: &BTreeMap<PathBuf, Entry>, directory: &Path) -> bool {
    entries.keys().any(|path| path.parent() == Some(directory))
}

/// Moves what is at `old_path`, with what it holds when it is a directory, to `new_path`.
fn move_with_what_it_holds(
    entries: &mut BTreeMap<PathBuf, Entry>,
    old_path: &Path,
    new_path: &Path,
) {
    let moved: Vec<PathBuf> = entries
        .keys()
        .filter(|path| path.starts_with(old_path))
        .cloned()
        .collect();
    for path in moved {
        let inside = path.strip_prefix(old_path).unwrap();
        let entry = entries.remove(&path).unwrap();
        let is_itself = inside.as_os_str().is_empty();
        let moved_path = if is_itself {
            new_path.to_path_buf()
        } else {
            new_path.join(inside)
        };
        entries.insert(moved_path, entry);
    }
}

impl System for MemorySystem<'_> {
    type Open = Entry;

    fn draw(&self, bytes: &mut [u8]) -> Result<(), RandomSourceFailed> {
        let number = self.number.get();
        self.number.set(number + 1);
        bytes.copy_from_slice(&number.to_be_bytes());
        Ok(())
    }

    fn read_key(&self, path: &Path) -> Result<Option<ObfuscationKey>, KeyFileError> {
        match self.disk.entries().get(path) {
            Some(Entry::File(contents)) => {
                key_of_contents(path, &contents.lock().unwrap()).map(Some)
            }
            Some(Entry::Directory) => Err(KeyFileError::of_file_system(
                path,
                &io::ErrorKind::IsADirectory.into(),
            )),
            None => Ok(None),
        }
    }

    fn create_file(&self, path: &Path) -> io::Result<Entry> {
        let mut entries = self.disk.entries();
        refuse_if_not_free(&entries, path)?;
        let file = Entry::File(Contents::default());
        entries.insert(path.to_path_buf(), file.clone());
        Ok(file)
    }

    fn write(&self, file: &mut Entry, contents: &[u8]) -> io::Result<()> {
        let Entry::File(written) = file else {
            return Err(io::ErrorKind::IsADirectory.into());
        };
        written.lock().unwrap().extend_from_slice(contents);
        Ok(())
    }

    fn open_file(&self, path: &Path) -> io::Result<Entry> {
        let entry = self.disk.entries().get(path).cloned();
        entry.ok_or(io::ErrorKind::NotFound.into())
    }

    fn open_directory(&self, path: &Path) -> io::Result<Entry> {
        self.open_file(path)
    }

    fn sync(&self, _open: &Entry) -> io::Result<()> {
        Ok(())
    }

    fn hard_link(&self, old_path: &Path, new_path: &Path) -> io::Result<()> {
        if self.disk.kind != FileSystem::WithHardLinks {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let mut entries = self.disk.entries();
        let linked = entries.get(old_path).cloned();
        let linked = linked.ok_or(io::Error::from(io::ErrorKind::NotFound))?;
        refuse_if_not_free(&entries, new_path)?;
        entries.insert(new_path.to_path_buf(), linked);
        Ok(())
    }

    fn rename(&self, old_path: &Path, new_path: &Path) -> io::Result<()> {
        let mut entries = self.disk.entries();
        let is_directory = matches!(entries.get(old_path), Some(Entry::Directory));
        if !entries.contains_key(old_path) || !entries.contains_key(new_path.parent().unwrap()) {
            return Err(io::ErrorKind::NotFound.into());
        }
        match entries.get(new_path) {
            Some(Entry::Directory) if !is_directory => {
                return Err(io::ErrorKind::IsADirectory.into());
            }
            Some(Entry::File(_)) if is_directory => {
                return Err(io::ErrorKind::NotADirectory.into());
            }
            Some(Entry::Directory) if self.disk.kind == FileSystem::WithoutHardLinksOnWindows => {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Some(Entry::Directory) if has_entries(&entries, new_path) => {
                return Err(io::ErrorKind::DirectoryNotEmpty.into());
            }
            Some(_) | None => {}
        }
        move_with_what_it_holds(&mut entries, old_path, new_path);
        Ok(())
    }

    fn create_directory(&self, path: &Path) -> io::Result<()> {
        let mut entries = self.disk.entries();
        refuse_if_not_free(&entries, path)?;
        entries.insert(path.to_path_buf(), Entry::Directory);
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let removed = self.disk.entries().remove(path);
        removed.map(|_| ()).ok_or(io::ErrorKind::NotFound.into())
    }

    fn remove_directory(&self, path: &Path) -> io::Result<()> {
        let mut entries = self.disk.entries();
        if has_entries(&entries, path) {
            return Err(io::ErrorKind::DirectoryNotEmpty.into());
        }
        let removed = entries.remove(path);
        removed.map(|_| ()).ok_or(io::ErrorKind::NotFound.into())
    }

    fn is_taken(&self, path: &Path) -> io::Result<bool> {
        Ok(self.disk.entries().contains_key(path))
    }

    fn may_have_another_name(&self, path: &Path) -> bool {
        match self.disk.entries().get(path) {
            Some(Entry::File(contents)) => Arc::strong_count(contents) > 1,
            Some(Entry::Directory) | None => false,
        }
    }

    fn entries_of(&self, directory: &Path) -> io::Result<Entries> {
        let entries = self.disk.entries();
        if !entries.contains_key(directory) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let mut inside = Entries::default();
        for (path, entry) in &*entries {
            if path.parent() == Some(directory) {
                match entry {
                    Entry::File(_) => inside.files.push(path.clone()),
                    Entry::Directory => inside.directories.push(path.clone()),
                }
            }
        }
        Ok(inside)
    }
}

/// What `system` answers to steps that go well and to steps that do not, in `directory`, which is empty.
#[cfg(unix)]
fn answers_of(system: &impl System, directory: &Path) -> Vec<String> {
    let inside = |name: &str| directory.join(name);
    let kind = |result: io::Result<()>| format!("{:?}", result.map_err(|error| error.kind()));
    let mut answers = vec![
        kind(system.create_file(&inside("file")).map(|_| ())),
        kind(system.create_file(&inside("file")).map(|_| ())),
        kind(system.create_file(&inside("absent/file")).map(|_| ())),
        kind(system.hard_link(&inside("file"), &inside("linked"))),
        kind(system.hard_link(&inside("file"), &inside("linked"))),
        kind(system.hard_link(&inside("absent"), &inside("other"))),
        format!("{}", system.may_have_another_name(&inside("file"))),
        kind(system.remove_file(&inside("linked"))),
        kind(system.remove_file(&inside("linked"))),
        format!("{}", system.may_have_another_name(&inside("file"))),
        kind(system.rename(&inside("absent"), &inside("other"))),
        kind(system.rename(&inside("file"), &inside("absent/file"))),
        kind(system.create_directory(&inside("one"))),
        kind(system.create_directory(&inside("one"))),
        kind(system.create_directory(&inside("two"))),
        kind(system.rename(&inside("file"), &inside("one/file"))),
        kind(system.rename(&inside("two"), &inside("one"))),
        kind(system.remove_directory(&inside("one"))),
        kind(system.rename(&inside("one"), &inside("two"))),
        kind(system.rename(&inside("two"), &inside("three"))),
        kind(system.rename(&inside("three/file"), &inside("file"))),
        kind(system.rename(&inside("file"), &inside("three"))),
        kind(system.remove_directory(&inside("three"))),
        kind(system.remove_directory(&inside("three"))),
    ];
    let mut names = |place: &str| {
        let listed = system
            .entries_of(&inside(place))
            .map_err(|error| error.kind());
        answers.push(format!(
            "{listed:?}, {:?}",
            system.is_taken(&inside(place)).unwrap()
        ));
    };
    names("");
    names("three");
    names("absent");
    answers
}

/// What the tests see on the disk in memory is what they would see on the one of this machine.
#[cfg(unix)]
#[test]
fn derived_the_disk_in_memory_answers_as_a_real_one() {
    let directory = super::TestDirectory::new("answers");
    let disk = MemoryDisk::new(FileSystem::WithHardLinks, &directory.0);

    let in_memory = answers_of(&MemorySystem::new(&disk, 1), &directory.0);

    assert_eq!(in_memory, answers_of(&ThisSystem, &directory.0));
}
