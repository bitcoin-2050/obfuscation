// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! A creation stopped at each of its steps: by a kill, by a power loss, by a disk that refuses one of them.

use std::cell::Cell;
use std::io;
use std::path::Path;

use super::memory_system::{EACH_FILE_SYSTEM, FileSystem, MemoryDisk, MemorySystem};
use super::watched_system::{Step, WatchedSystem, watched, without_hard_links};
use super::{TestDirectory, already_exists, names_in};
use crate::ObfuscationKey;
use crate::key_file::creation::{create_key_file_on, read_or_create_key_file_on};
use crate::key_file::system::System;
use crate::key_file::{KeyFileError, read_key_file, read_or_create_key_file};

/// More than a creation has.
const TOO_MANY_STEPS: usize = 200;
/// Fewer than a creation has.
const FEW_STEPS: usize = 9;

/// How the steps of a program are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusals {
    /// One alone: a disk that is full for a moment.
    One,
    /// One and all that come after: the program was killed there, and does nothing more.
    AllThatFollow,
}

/// The answers of a system that refuses the step numbered `refused`, and not the others that `answer` accepts.
fn refusing<'watch>(
    refused: usize,
    refusals: Refusals,
    steps: &'watch Cell<usize>,
    answer: impl Fn(Step<'_>) -> io::Result<()> + 'watch,
) -> impl Fn(Step<'_>) -> io::Result<()> + 'watch {
    move |step| {
        let number = steps.get();
        steps.set(number + 1);
        let is_refused = match refusals {
            Refusals::One => number == refused,
            Refusals::AllThatFollow => number >= refused,
        };
        if is_refused {
            return Err(io::ErrorKind::StorageFull.into());
        }
        answer(step)
    }
}

/// Creates a key on the disk of this machine, in an empty directory at each turn, with the first step refused, then the
/// second, and so on until one creation goes to its end. `check` sees each directory after that.
fn stop_at_each_step(
    name: &str,
    refusals: Refusals,
    check: impl Fn(&Path, Result<ObfuscationKey, KeyFileError>),
) {
    for answer in [|_: Step<'_>| Ok(()), without_hard_links] {
        let steps_of_whole_creation = (0..TOO_MANY_STEPS).find(|refused| {
            let directory = TestDirectory::new(&format!("{name}-{refused}"));
            let steps = Cell::new(0);
            let system = watched(refusing(*refused, refusals, &steps, answer));
            let created = read_or_create_key_file_on(&system, &directory.0.join("key"));
            check(&directory.0, created);
            steps.get() <= *refused
        });
        assert!(
            steps_of_whole_creation.is_some_and(|steps| steps > FEW_STEPS),
            "{steps_of_whole_creation:?}"
        );
    }
}

/// Whatever the step where a program is killed, no key is there or a whole one, and the next program that starts has a
/// key and leaves it alone in the directory.
#[test]
fn breaking_a_program_killed_at_any_step_leaves_a_whole_key_or_none_and_holds_up_nobody() {
    stop_at_each_step("killed", Refusals::AllThatFollow, |directory, created| {
        let path = directory.join("key");
        let left = read_key_file(&path).unwrap();
        if let Ok(key) = created {
            assert_eq!(left, Some(key));
        }

        let next = read_or_create_key_file(&path).unwrap();

        assert!(left.is_none_or(|key| key == next), "{left:?}");
        assert_eq!(read_key_file(&path), Ok(Some(next)));
        assert_eq!(names_in(directory), ["key"]);
        assert_eq!(read_or_create_key_file(&path), Ok(next));
    });
}

/// The other side: a program that goes on after a refusal cleans up, whatever the step. A program started again and again
/// on a full disk would otherwise leave one more file each time.
#[test]
fn breaking_a_step_that_is_refused_leaves_nothing_beside_the_key() {
    stop_at_each_step("refused", Refusals::One, |directory, created| {
        let path = directory.join("key");
        let left = read_key_file(&path).unwrap();
        if let Ok(key) = created {
            assert_eq!(left, Some(key));
        }
        if left.is_some() {
            // What says that the name of the key is not durable stays until a program makes it so.
            read_or_create_key_file(&path).unwrap();
        }
        let expected: &[&str] = if left.is_some() { &["key"] } else { &[] };
        assert_eq!(names_in(directory), expected, "{created:?}");
    });
}

/// That the key exists is known before anything is written: a full disk does not hide it.
#[test]
fn breaking_a_key_that_exists_is_told_whatever_the_disk_refuses() {
    let directory = TestDirectory::new("exists");
    let path = directory.0.join("key");
    let key = create_key_file_on(&watched(|_| Ok(())), &path).unwrap();
    let full = watched(|step: Step<'_>| {
        if step == Step::CreateFile {
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    });

    let refusal = create_key_file_on(&full, &path);

    assert_eq!(refusal, Err(already_exists(&path)));
    assert_eq!(read_key_file(&path), Ok(Some(key)));
}

/// Once a key has its name, durably, nothing that goes wrong with the cleaning is a reason to refuse it.
#[test]
fn neutral_what_cannot_be_removed_beside_a_key_refuses_no_key() {
    let (directory, path) = (Path::new("d"), Path::new("d/key"));
    for kind in EACH_FILE_SYSTEM {
        let disk = MemoryDisk::new(kind, directory);
        let refused = Cell::new(0);
        let system = WatchedSystem {
            system: MemorySystem::new(&disk, 1),
            before: |step: Step<'_>| {
                let is_removal = matches!(step, Step::RemoveFile | Step::RemoveDirectory);
                if is_removal && disk.holds(path) {
                    refused.set(refused.get() + 1);
                    return Err(io::ErrorKind::StorageFull.into());
                }
                Ok(())
            },
        };

        let key = create_key_file_on(&system, path).unwrap();

        assert!(refused.get() > 0, "{kind:?}");
        assert_eq!(system.system.read_key(path), Ok(Some(key)), "{kind:?}");
    }
}

/// A program killed at the wrong moment leaves the directory of the election empty. Windows renames no directory onto it.
#[test]
fn neutral_an_empty_directory_of_an_election_stops_no_creation() {
    let (directory, path) = (Path::new("d"), Path::new("d/key"));
    for kind in EACH_FILE_SYSTEM {
        let disk = MemoryDisk::new(kind, directory);
        let system = MemorySystem::new(&disk, 1);
        system.create_directory(Path::new("d/key.first")).unwrap();

        let key = create_key_file_on(&system, path).unwrap();

        assert_eq!(system.read_key(path), Ok(Some(key)), "{kind:?}");
        assert_eq!(disk.names_in(directory), ["key"], "{kind:?}");
    }
}

/// The program that was elected fails, and withdraws its key: another one, which had seen it and waited for nothing else, is
/// elected in its place.
#[test]
fn inverse_a_key_elected_then_withdrawn_gives_its_place_to_another() {
    let (directory, path) = (Path::new("d"), Path::new("d/key"));
    let first_directory = Path::new("d/key.first");
    let elected = Path::new("d/key.first/key.new-0123456789abcdef");
    let disk = MemoryDisk::new(FileSystem::WithoutHardLinks, directory);
    let failing = MemorySystem::new(&disk, 100);
    let lists = Cell::new(0);
    let system = WatchedSystem {
        system: MemorySystem::new(&disk, 1),
        before: |step: Step<'_>| {
            if step == Step::List {
                lists.set(lists.get() + 1);
                match lists.get() {
                    1 => {
                        failing.create_directory(first_directory)?;
                        failing.create_file(elected)?;
                    }
                    2 => failing.remove_file(elected)?,
                    _ => {}
                }
            }
            Ok(())
        },
    };

    let key = create_key_file_on(&system, path).unwrap();

    assert_eq!(system.system.read_key(path), Ok(Some(key)));
    assert_eq!(disk.names_in(directory), ["key"]);
}

/// A disk refuses the creation, and says why: the caller is told that, not what became of the cleaning.
#[test]
fn breaking_a_refusal_of_the_disk_is_the_one_that_is_told() {
    // The first two steps draw the key and the names.
    for refused in 2..=6 {
        let directory = TestDirectory::new("told");
        let path = directory.0.join("key");
        let steps = Cell::new(0);
        let before = refusing(refused, Refusals::AllThatFollow, &steps, |_| Ok(()));
        let system = watched(before);

        let refusal = create_key_file_on(&system, &path);

        let full = KeyFileError::of_file_system(&path, &io::ErrorKind::StorageFull.into());
        assert_eq!(refusal, Err(full), "step {refused}");
    }
}

#[test]
fn breaking_a_random_source_that_fails_is_told_and_no_file_is_made() {
    // The first step reads the key; the next two draw the new one and the names.
    for refused in 1..=2 {
        let directory = TestDirectory::new("not-drawn");
        let steps = Cell::new(0);
        let system = watched(refusing(refused, Refusals::One, &steps, |_| Ok(())));

        let refusal = read_or_create_key_file_on(&system, &directory.0.join("key"));

        assert_eq!(refusal, Err(KeyFileError::RandomSourceFailed), "{refused}");
        assert_eq!(names_in(&directory.0), [""; 0]);
    }
}

/// What a program made durable, for the key at `path`.
#[derive(Default)]
struct Durable {
    is_key_durable: Cell<bool>,
    is_name_durable: Cell<bool>,
}

impl Durable {
    /// Notes what `step`, which is about to be done, makes durable. A key takes its name once it is durable itself.
    fn note(&self, step: Step<'_>, path: &Path, is_named: bool) {
        // Windows syncs no directory: the name is made durable with the file.
        let holds_the_name = if cfg!(windows) {
            Some(path)
        } else {
            path.parent()
        };
        if step == Step::Sync(None) {
            self.is_key_durable.set(true);
        } else if step == Step::Sync(holds_the_name) {
            self.is_name_durable.set(is_named);
        }
        let new_path = path;
        if step == (Step::HardLink { new_path }) || step == (Step::Rename { new_path }) {
            assert!(self.is_key_durable.get(), "named before it is durable");
        }
    }
}

/// Whoever is given a key may mask files with it at once: the key, then its name, were made durable before.
#[test]
fn derived_a_key_that_is_given_survives_a_power_loss() {
    for (kind, is_created_only) in EACH_FILE_SYSTEM
        .into_iter()
        .zip([true, false].into_iter().cycle())
    {
        let (directory, path) = (Path::new("d"), Path::new("d/key"));
        let disk = MemoryDisk::new(kind, directory);
        let durable = Durable::default();
        let system = WatchedSystem {
            system: MemorySystem::new(&disk, 1),
            before: |step: Step<'_>| {
                durable.note(step, path, disk.holds(path));
                Ok(())
            },
        };

        if is_created_only {
            create_key_file_on(&system, path).unwrap();
        } else {
            read_or_create_key_file_on(&system, path).unwrap();
        }

        assert!(durable.is_key_durable.get(), "{kind:?}: the key");
        assert!(durable.is_name_durable.get(), "{kind:?}: its name");
    }
}

/// The first program names its key, and is killed, or slow, before the name is durable. The second one is not
/// given the key until it is: it could mask files on another disk, and a power loss would take the key alone.
#[test]
fn derived_a_key_of_another_program_is_given_once_its_name_is_durable() {
    let (directory, path) = (Path::new("d"), Path::new("d/key"));
    let mut found_not_durable = 0;
    for (kind, killed_at) in each_kill() {
        let disk = MemoryDisk::new(kind, directory);
        let (first, second) = (Durable::default(), Durable::default());
        let steps = Cell::new(0);
        let killed = WatchedSystem {
            system: MemorySystem::new(&disk, 1),
            before: refusing(killed_at, Refusals::AllThatFollow, &steps, |step| {
                first.note(step, path, disk.holds(path));
                Ok(())
            }),
        };
        let _was_killed = read_or_create_key_file_on(&killed, path).is_err();
        found_not_durable += usize::from(disk.holds(path) && !first.is_name_durable.get());

        second.is_key_durable.set(first.is_key_durable.get());
        let next = WatchedSystem {
            system: MemorySystem::new(&disk, 100),
            before: |step: Step<'_>| {
                second.note(step, path, disk.holds(path));
                Ok(())
            },
        };
        read_or_create_key_file_on(&next, path).unwrap();

        assert!(
            first.is_name_durable.get() || second.is_name_durable.get(),
            "{kind:?}, killed after {killed_at} steps"
        );
    }
    assert!(found_not_durable >= EACH_FILE_SYSTEM.len());
}

/// The same when the key of the first program comes between two steps of the second one, which had found none.
#[test]
fn derived_a_key_named_meanwhile_is_given_once_its_name_is_durable() {
    let (directory, path) = (Path::new("d"), Path::new("d/key"));
    for kind in EACH_FILE_SYSTEM {
        let disk = MemoryDisk::new(kind, directory);
        let name_a_key_without_its_sync = || {
            let killed = WatchedSystem {
                system: MemorySystem::new(&disk, 100),
                before: |step: Step<'_>| {
                    if step == Step::OpenToSync {
                        return Err(io::ErrorKind::Interrupted.into());
                    }
                    Ok(())
                },
            };
            assert!(create_key_file_on(&killed, path).is_err());
            assert!(disk.holds(path), "{kind:?}");
        };
        let durable = Durable::default();
        durable.is_key_durable.set(true);
        let system = WatchedSystem {
            system: MemorySystem::new(&disk, 1),
            before: |step: Step<'_>| {
                if step == Step::Draw && !disk.holds(path) {
                    name_a_key_without_its_sync();
                }
                durable.note(step, path, disk.holds(path));
                Ok(())
            },
        };

        let key = read_or_create_key_file_on(&system, path).unwrap();

        assert_eq!(system.system.read_key(path), Ok(Some(key)));
        assert!(durable.is_name_durable.get(), "{kind:?}");
    }
}

/// Each step where a creation can be killed, on each file system.
fn each_kill() -> impl Iterator<Item = (FileSystem, usize)> {
    let kills = |kind| (0..TOO_MANY_STEPS).map(move |killed_at| (kind, killed_at));
    EACH_FILE_SYSTEM.into_iter().flat_map(kills)
}

/// A key found long after its creation costs no sync, which takes milliseconds.
#[cfg(unix)]
#[test]
fn neutral_a_key_whose_creation_is_finished_is_given_without_a_sync() {
    for answer in [|_: Step<'_>| Ok(()), without_hard_links] {
        let directory = TestDirectory::new("finished");
        let path = directory.0.join("key");
        let creation = watched(answer);
        let key = create_key_file_on(&creation, &path).unwrap();
        let syncs = Cell::new(0);
        let system = watched(|step: Step<'_>| {
            syncs.set(syncs.get() + usize::from(matches!(step, Step::Sync(_))));
            Ok(())
        });

        assert_eq!(read_or_create_key_file_on(&system, &path), Ok(key));

        assert_eq!(syncs.get(), 0);
    }
}

/// A program that may only read the directory is given the key, though it can make nothing durable.
#[test]
fn neutral_a_key_that_cannot_be_synced_by_who_may_only_read_is_given() {
    for refusal in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::ReadOnlyFilesystem,
    ] {
        let (directory, path) = (Path::new("d"), Path::new("d/key"));
        let disk = MemoryDisk::new(FileSystem::WithHardLinks, directory);
        let key = create_key_file_on(&MemorySystem::new(&disk, 1), path).unwrap();
        // Its creation left something behind: `d/key` has another name.
        let left = Path::new("d/key.new-0123456789abcdef");
        MemorySystem::new(&disk, 1).hard_link(path, left).unwrap();
        let answer_with = |kind: io::ErrorKind| WatchedSystem {
            system: MemorySystem::new(&disk, 100),
            before: move |step: Step<'_>| {
                if step == Step::OpenToSync {
                    return Err(kind.into());
                }
                Ok(())
            },
        };

        assert_eq!(
            read_or_create_key_file_on(&answer_with(refusal), path),
            Ok(key)
        );

        // The other side: a disk that fails is told.
        let failing = answer_with(io::ErrorKind::StorageFull);
        let refused = read_or_create_key_file_on(&failing, path).unwrap_err();
        assert!(
            refused.to_string().contains("no storage space"),
            "{refused}"
        );
    }
}
