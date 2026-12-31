// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "tests: a failure is the test failure, with its location"
)]

mod at_once;
mod cut_short;
mod memory_system;
mod watched_system;

use std::io;
use std::path::{Path, PathBuf};

use self::watched_system::{Step, watched, without_hard_links};
use super::creation::{
    create_key_file_on, has_no_hard_links, read_or_create_key_file_on, sync_file_again,
    sync_name_of,
};
use super::names::{FIRST_SUFFIX, WRITING_SUFFIX, beside, directory_of, remove_file_if_there};
use super::system::ThisSystem;
use super::{
    KeyFileError, create_key_file, first_bytes_of, key_of_contents, read_key_file,
    read_or_create_key_file, remove_unfinished_key_files,
};
use crate::{OBFUSCATION_KEY_SIZE_BYTES, ObfuscationKey, RandomSourceFailed};

/// The programs that create one key at once.
const WRITERS: usize = 8;
/// The times they start again: each one syncs its files, which takes milliseconds.
const ROUNDS_TOGETHER: usize = 40;
const KEY: ObfuscationKey =
    ObfuscationKey::from_bytes([0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80]);

/// A directory of its own for one test, emptied first and removed at the end.
struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new(name: &str) -> TestDirectory {
        let path = crate::test_folders::own_folder()
            .join(format!("obfuscation-{}-{name}", std::process::id()));
        // A directory left by an earlier run of the same process number, if any.
        let _was_left = std::fs::remove_dir_all(&path).is_ok();
        std::fs::create_dir_all(&path).unwrap();
        TestDirectory(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _removed = std::fs::remove_dir_all(&self.0).is_ok();
    }
}

/// What is in `directory`, sorted.
fn names_in(directory: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        names.push(entry.unwrap().file_name().into_string().unwrap());
    }
    names.sort_unstable();
    names
}

#[test]
fn passing_a_created_key_file_is_read_back_unchanged() {
    let directory = TestDirectory::new("created");
    let path = directory.0.join("key");

    let created = create_key_file(&path).unwrap();
    let read_back = read_key_file(&path).unwrap();

    assert_eq!(read_back, Some(created));
    assert_eq!(
        std::fs::read(&path).unwrap().len(),
        OBFUSCATION_KEY_SIZE_BYTES
    );
}

/// What makes the name of the key durable on Windows, tried here on every system.
#[test]
fn neutral_a_key_file_synced_again_is_the_same() {
    let directory = TestDirectory::new("synced-again");
    let path = directory.0.join("key");
    let created = create_key_file(&path).unwrap();

    sync_file_again(&ThisSystem, &path).unwrap();

    assert_eq!(read_key_file(&path), Ok(Some(created)));
}

#[test]
fn breaking_a_key_file_that_is_gone_is_not_made_again_by_its_sync() {
    let directory = TestDirectory::new("gone");
    let path = directory.0.join("key");

    let refused = sync_file_again(&ThisSystem, &path);

    let gone = KeyFileError::FileSystem {
        path: path.clone(),
        kind: io::ErrorKind::NotFound,
        // `ENOENT`, and `ERROR_FILE_NOT_FOUND` of Windows.
        system_code: Some(2),
    };
    assert_eq!(refused, Err(gone));
    assert!(!path.exists());
}

#[test]
fn breaking_a_key_file_of_another_length_is_refused_with_its_length() {
    let path = Path::new("key");

    let refusal = key_of_contents(path, &[1, 2, 3]);

    assert_eq!(
        refusal,
        Err(KeyFileError::WrongLength {
            path: path.to_path_buf(),
            found_bytes: 3
        })
    );
}

/// The bytes of a longer file do not pass for the key they start with.
#[test]
fn breaking_contents_longer_than_a_key_are_refused_with_their_length() {
    let path = Path::new("key");
    for found_bytes in [0, 7, 9, 16] {
        assert_eq!(
            key_of_contents(path, &vec![1; found_bytes]),
            Err(KeyFileError::WrongLength {
                path: path.to_path_buf(),
                found_bytes
            })
        );
    }
}

/// The file takes its name once it is whole: a program killed while it writes its key leaves
/// none, and what the writing cut short left is written over.
#[test]
fn breaking_a_key_writing_cut_short_leaves_no_key_and_is_made_again() {
    let directory = TestDirectory::new("cut-short");
    let path = directory.0.join("key");
    std::fs::write(directory.0.join("key.new"), [1, 2, 3]).unwrap();
    assert_eq!(read_key_file(&path), Ok(None));

    let created = create_key_file(&path).unwrap();

    assert_eq!(read_key_file(&path), Ok(Some(created)));
    assert_eq!(std::fs::read_dir(&directory.0).unwrap().count(), 1);
}

/// A key already written is never replaced: the files it masks would no longer read.
#[test]
fn breaking_a_key_file_that_exists_is_never_replaced() {
    let directory = TestDirectory::new("never-replaced");
    let path = directory.0.join("key");
    let first = create_key_file(&path).unwrap();

    let second = create_key_file(&path);

    assert_eq!(
        second,
        Err(KeyFileError::FileSystem {
            path: path.clone(),
            kind: io::ErrorKind::AlreadyExists,
            system_code: None,
        })
    );
    assert_eq!(read_key_file(&path).unwrap(), Some(first));
}

/// Creates a key at `path`, where another program writes [`KEY`] once this one has looked for a key and written its
/// own; `hard_link` is then what the file system answers to the hard link.
fn create_after_another(
    path: &Path,
    hard_link: fn() -> io::Result<()>,
) -> Result<ObfuscationKey, KeyFileError> {
    let system = watched(|step: Step<'_>| {
        if let Step::HardLink { new_path } = step {
            std::fs::write(new_path, KEY.as_bytes())?;
            return hard_link();
        }
        Ok(())
    });
    create_key_file_on(&system, path)
}

/// What a creation says when the key exists.
fn already_exists(path: &Path) -> KeyFileError {
    KeyFileError::FileSystem {
        path: path.to_path_buf(),
        kind: io::ErrorKind::AlreadyExists,
        system_code: None,
    }
}

/// Another program wrote its key after this one looked for it: a renaming would replace it,
/// and the files it masks would no longer read. It stays, and what was being written goes.
#[test]
fn breaking_a_key_written_meanwhile_by_another_program_stays() {
    let directory = TestDirectory::new("written-meanwhile");
    let path = directory.0.join("key");

    let refusal = create_after_another(&path, || Ok(()));

    assert_eq!(refusal, Err(already_exists(&path)));
    assert_eq!(read_key_file(&path), Ok(Some(KEY)));
    assert_eq!(names_in(&directory.0), ["key"]);
}

/// Eight programs create the same key at the same moment: one of them is told that it created it, it
/// holds the key of the file, and nothing else is left beside it.
#[test]
fn derived_whoever_creates_a_key_holds_the_key_of_the_file() {
    let directory = TestDirectory::new("same-moment");
    for round in 0..200 {
        let path = directory.0.join(format!("key-{round}"));
        let created: Vec<_> = std::thread::scope(|scope| {
            let writers = [(); WRITERS].map(|()| scope.spawn(|| create_key_file(&path)));
            writers.map(|writer| writer.join().unwrap()).into()
        });

        let in_the_file = read_key_file(&path).unwrap().unwrap();
        let winners: Vec<_> = created.into_iter().flatten().collect();
        assert_eq!(winners, [in_the_file], "round {round}");
    }
    assert_eq!(std::fs::read_dir(&directory.0).unwrap().count(), 200);
}

/// The others are told that the key exists, never that their file is gone: the writing of theirs that the
/// first one removed says nothing of the key.
#[test]
fn breaking_whoever_comes_second_is_told_that_the_key_exists() {
    let directory = TestDirectory::new("comes-second");
    for round in 0..ROUNDS_TOGETHER {
        let path = directory.0.join(format!("key-{round}"));
        let refusals: Vec<_> = std::thread::scope(|scope| {
            let writers = [(); WRITERS].map(|()| scope.spawn(|| create_key_file(&path)));
            let results = writers.map(|writer| writer.join().unwrap());
            results.into_iter().filter_map(Result::err).collect()
        });

        let exists = KeyFileError::FileSystem {
            path,
            kind: io::ErrorKind::AlreadyExists,
            system_code: None,
        };
        assert_eq!(refusals, vec![exists; WRITERS - 1], "round {round}");
    }
}

/// Eight programs start together in an empty directory: all of them mask with the key of the file.
#[test]
fn derived_programs_that_start_together_hold_the_same_key() {
    let directory = TestDirectory::new("start-together");
    for round in 0..ROUNDS_TOGETHER {
        let path = directory.0.join(format!("key-{round}"));
        let keys = std::thread::scope(|scope| {
            let programs = [(); WRITERS].map(|()| scope.spawn(|| read_or_create_key_file(&path)));
            programs.map(|program| program.join().unwrap())
        });

        let in_the_file = read_key_file(&path).unwrap().unwrap();
        assert_eq!(
            keys,
            [(); WRITERS].map(|()| Ok(in_the_file)),
            "round {round}"
        );
    }
}

#[test]
fn passing_a_key_asked_for_twice_is_drawn_once() {
    let directory = TestDirectory::new("asked-twice");
    let path = directory.0.join("key");

    let first = read_or_create_key_file(&path).unwrap();
    let second = read_or_create_key_file(&path);

    assert_eq!(second, Ok(first));
    assert_eq!(read_key_file(&path), Ok(Some(first)));
}

/// A damaged key is not replaced by a new one, with which the files would read as noise.
#[test]
fn neutral_a_damaged_key_file_is_refused_and_stays() {
    let directory = TestDirectory::new("damaged");
    let path = directory.0.join("key");
    std::fs::write(&path, [1, 2, 3]).unwrap();

    let refusal = read_or_create_key_file(&path);

    let expected = KeyFileError::WrongLength {
        path: path.clone(),
        found_bytes: 3,
    };
    assert_eq!(refusal, Err(expected));
    assert_eq!(std::fs::read(&path).unwrap(), [1, 2, 3]);
}

/// The way of a USB stick: eight programs, on the disk of this machine without its hard links.
#[test]
fn derived_programs_that_start_together_without_hard_links_hold_the_same_key() {
    let directory = TestDirectory::new("together-without-hard-links");
    for round in 0..ROUNDS_TOGETHER {
        let path = directory.0.join(format!("key-{round}"));
        let start = std::sync::Barrier::new(WRITERS);
        let keys = std::thread::scope(|scope| {
            let programs = [(); WRITERS].map(|()| {
                scope.spawn(|| {
                    let system = watched(without_hard_links);
                    start.wait();
                    read_or_create_key_file_on(&system, &path)
                })
            });
            programs.map(|program| program.join().unwrap())
        });

        let in_the_file = read_key_file(&path).unwrap().unwrap();
        assert_eq!(
            keys,
            [(); WRITERS].map(|()| Ok(in_the_file)),
            "round {round}"
        );
    }
    let left = std::fs::read_dir(&directory.0).unwrap().count();
    assert_eq!(left, ROUNDS_TOGETHER, "the keys alone");
}

/// Without hard links either, the key of a program that came first is not replaced.
#[test]
fn breaking_a_renaming_does_not_replace_a_key() {
    let directory = TestDirectory::new("renaming");
    let path = directory.0.join("key");

    let refusal = create_after_another(&path, || Err(io::ErrorKind::Unsupported.into()));

    assert_eq!(refusal, Err(already_exists(&path)));
    assert_eq!(read_key_file(&path), Ok(Some(KEY)));
    assert_eq!(names_in(&directory.0), ["key"]);
}

/// Directories of somebody have the names of a creation. The key is made all the same, they stay with what they
/// hold, and the caller is not told that there is no key.
#[test]
fn neutral_a_directory_named_as_a_writing_stays_and_refuses_no_key() {
    let directory = TestDirectory::new("directories");
    let names = [
        "key.new",
        "key.new-0123456789abcdef",
        "key.first-0123456789abcdef",
    ];
    for name in names {
        let of_somebody = directory.0.join(name);
        std::fs::create_dir(&of_somebody).unwrap();
        std::fs::write(of_somebody.join("notes"), "x").unwrap();
    }

    let path = directory.0.join("key");
    let created = create_key_file(&path).unwrap();

    assert_eq!(read_key_file(&path), Ok(Some(created)));
    for name in names {
        assert_eq!(names_in(&directory.0.join(name)), ["notes"]);
    }
}

/// Only what a writing cut short left goes: a file the operator named close to the key's
/// stays.
#[test]
fn neutral_a_file_named_close_to_the_key_stays() {
    let directory = TestDirectory::new("named-close");
    let kept_names = [
        "key.newest-backup",
        "key.new-0123456789abcdeg",
        "key.new-0123",
        "key.old",
        "other-key.new",
    ];
    for name in kept_names
        .iter()
        .chain(&["key.new", "key.new-0123456789abcdef"])
    {
        std::fs::write(directory.0.join(name), [1]).unwrap();
    }

    create_key_file(&directory.0.join("key")).unwrap();

    let mut left = Vec::new();
    for entry in std::fs::read_dir(&directory.0).unwrap() {
        left.push(entry.unwrap().file_name().into_string().unwrap());
    }
    left.sort_unstable();
    let mut expected: Vec<&str> = kept_names.to_vec();
    expected.push("key");
    expected.sort_unstable();
    assert_eq!(left, expected);
}

/// Another program cleaned our writing up once it had its name: the key is there, and that is
/// no failure.
#[test]
fn inverse_a_writing_already_removed_is_no_failure() {
    let directory = TestDirectory::new("already-removed");

    let removed = remove_file_if_there(&ThisSystem, &directory.0.join("key.new-0123456789abcdef"));

    assert_eq!(removed.map_err(|error| error.kind()), Ok(()));
}

/// Only a file system without hard links renames: a name already taken never does.
#[test]
fn neutral_a_name_already_taken_is_not_a_lack_of_hard_links() {
    let taken = io::Error::from(io::ErrorKind::AlreadyExists);
    let unsupported = io::Error::from(io::ErrorKind::Unsupported);

    assert!(!has_no_hard_links(&taken));
    assert!(has_no_hard_links(&unsupported));
}

/// What macOS answers on exFAT and FAT, a USB stick or a memory card: a failure that the standard
/// library gives no kind to.
#[cfg(target_vendor = "apple")]
#[test]
fn breaking_the_answer_of_a_usb_stick_is_a_lack_of_hard_links() {
    const NOT_SUPPORTED: i32 = 45;
    let directory = TestDirectory::new("usb-stick");
    let path = directory.0.join("key");
    let system = watched(|step: Step<'_>| {
        if matches!(step, Step::HardLink { .. }) {
            return Err(io::Error::from_raw_os_error(NOT_SUPPORTED));
        }
        Ok(())
    });

    let created = create_key_file_on(&system, &path).unwrap();

    assert_eq!(read_key_file(&path), Ok(Some(created)));
}

/// The words of the system, not "uncategorized error".
#[test]
fn derived_a_failure_of_the_system_is_said_in_its_words() {
    let code = 1;
    let error = io::Error::from_raw_os_error(code);
    let refusal = KeyFileError::of_file_system(Path::new("xor.dat"), &error);

    let expected = format!("obfuscation key xor.dat: {error}");

    assert!(expected.contains("os error 1"), "{expected}");
    assert_eq!(refusal.to_string(), expected);
}

#[test]
fn neutral_an_absent_key_file_reads_as_no_key() {
    let directory = TestDirectory::new("absent");

    let read = read_key_file(&directory.0.join("key"));

    assert_eq!(read, Ok(None));
}

/// Every error says what failed, on which file, and why.
#[test]
fn derived_every_error_names_its_file_and_its_cause() {
    let path = PathBuf::from("blocks/xor.dat");
    let wrong_length = KeyFileError::WrongLength {
        path: path.clone(),
        found_bytes: 3,
    };
    let one_byte = KeyFileError::WrongLength {
        path: path.clone(),
        found_bytes: 1,
    };
    let refused = KeyFileError::FileSystem {
        path,
        kind: io::ErrorKind::PermissionDenied,
        system_code: None,
    };

    let no_file = KeyFileError::NotAFile {
        path: PathBuf::from("blocks/xor.dat"),
    };
    let away = KeyFileError::LinkToNothing {
        path: PathBuf::from("blocks/xor.dat"),
    };

    assert_eq!(
        no_file.to_string(),
        "obfuscation key blocks/xor.dat is not a file"
    );
    assert_eq!(
        away.to_string(),
        "obfuscation key blocks/xor.dat is a link to a file that is not there"
    );
    assert_eq!(
        wrong_length.to_string(),
        "obfuscation key blocks/xor.dat holds 3 bytes, not 8"
    );
    assert_eq!(
        one_byte.to_string(),
        "obfuscation key blocks/xor.dat holds 1 byte, not 8"
    );
    assert_eq!(
        refused.to_string(),
        "obfuscation key blocks/xor.dat: permission denied"
    );
    assert_eq!(
        KeyFileError::RandomSourceFailed.to_string(),
        RandomSourceFailed.to_string()
    );
}

/// Whatever the file is, a key and one byte more are read of it. The other side never ends.
#[test]
fn breaking_a_file_longer_than_a_key_is_refused_without_reading_it() {
    let directory = TestDirectory::new("longer");
    let path = directory.0.join("blk00000.dat");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(128 * 1024 * 1024).unwrap();

    let refusal = read_key_file(&path);

    let found_bytes = 128 * 1024 * 1024;
    assert_eq!(
        refusal,
        Err(KeyFileError::WrongLength { path, found_bytes })
    );
    assert_eq!(first_bytes_of(io::repeat(1)).unwrap(), [1; 9]);
}

/// One byte too few, none at all, one too many: each refused with the length it has.
#[test]
fn breaking_each_other_length_near_a_key_is_refused_with_it() {
    let directory = TestDirectory::new("near");
    let path = directory.0.join("key");
    for found_bytes in [0, 7, 9, 10] {
        std::fs::write(&path, vec![1; found_bytes]).unwrap();

        let refusal = read_key_file(&path);

        let path = path.clone();
        assert_eq!(
            refusal,
            Err(KeyFileError::WrongLength { path, found_bytes })
        );
    }
}

/// Only a file that is not there reads as no key. One that cannot be opened may hold the key of data
/// already written: taken for absent, it would be made again, and the data lost.
#[cfg(not(windows))]
#[test]
fn breaking_a_key_file_that_cannot_be_opened_is_not_taken_for_absent() {
    let directory = TestDirectory::new("not-opened");
    let file = directory.0.join("file");
    std::fs::write(&file, b"not a directory").unwrap();
    let path = file.join("key");

    let refusal = read_key_file(&path);

    let KeyFileError::FileSystem {
        path: named, kind, ..
    } = refusal.unwrap_err()
    else {
        unreachable!("the file system refused");
    };
    assert_eq!((named, kind), (path, io::ErrorKind::NotADirectory));
}

/// How long a call may take that has nothing to wait for.
#[cfg(unix)]
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// What `call` gives, on a thread of its own: one that waits without end fails here, and holds up nothing.
#[cfg(unix)]
fn before_patience_ends<Answer: Send + 'static>(
    call: impl FnOnce() -> Answer + Send + 'static,
) -> Answer {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(call()));
    receiver.recv_timeout(PATIENCE).unwrap()
}

/// To open a pipe waits for a program at its other end, which may never come.
#[cfg(unix)]
#[test]
fn breaking_a_pipe_in_the_place_of_the_key_is_refused_without_a_wait() {
    let directory = TestDirectory::new("pipe");
    let path = directory.0.join("key");
    let made = std::process::Command::new("mkfifo").arg(&path).status();
    assert!(made.unwrap().success());

    for ask in [read_or_create_key_file, |place: &Path| {
        read_key_file(place).map(Option::unwrap_or_default)
    }] {
        let asked = path.clone();
        let refusal = before_patience_ends(move || ask(&asked));

        let path = path.clone();
        assert_eq!(refusal, Err(KeyFileError::NotAFile { path }));
    }
}

/// The key may be on a disk that is away: another one, made in its place, would not open its files.
#[cfg(unix)]
#[test]
fn breaking_a_link_to_nothing_is_said_and_no_key_is_made() {
    let directory = TestDirectory::new("link-to-nothing");
    let path = directory.0.join("key");
    std::os::unix::fs::symlink(directory.0.join("away"), &path).unwrap();

    let refusals = [
        read_key_file(&path).unwrap_err(),
        read_or_create_key_file(&path).unwrap_err(),
        create_key_file(&path).unwrap_err(),
    ];

    let expected = KeyFileError::LinkToNothing { path: path.clone() };
    assert_eq!(refusals, [(); 3].map(|()| expected.clone()));
    let names: Vec<_> = std::fs::read_dir(&directory.0).unwrap().collect();
    assert_eq!(names.len(), 1, "the link alone");
}

/// Somebody makes the link once this program has looked for a key: a renaming would replace it.
#[cfg(unix)]
#[test]
fn breaking_a_link_to_nothing_made_meanwhile_is_not_replaced() {
    for hard_link in [|| Ok(()), || Err(io::ErrorKind::Unsupported.into())] {
        let directory = TestDirectory::new("link-made-meanwhile");
        let path = directory.0.join("key");
        let system = watched(|step: Step<'_>| {
            if let Step::HardLink { new_path } = step {
                std::os::unix::fs::symlink("away", new_path)?;
                return hard_link();
            }
            Ok(())
        });

        let refusal = create_key_file_on(&system, &path);

        let link = KeyFileError::LinkToNothing { path: path.clone() };
        let expected = if hard_link().is_ok() {
            already_exists(&path)
        } else {
            link
        };
        assert_eq!(refusal, Err(expected));
        assert_eq!(std::fs::read_link(&path).unwrap(), Path::new("away"));
        assert_eq!(names_in(&directory.0), ["key"]);
    }
}

/// The other side: a link to a key gives this key, before and after.
#[cfg(unix)]
#[test]
fn inverse_a_link_to_a_key_gives_the_key() {
    let directory = TestDirectory::new("link-to-a-key");
    let (kept, path) = (directory.0.join("kept"), directory.0.join("key"));
    let key = create_key_file(&kept).unwrap();
    std::os::unix::fs::symlink(&kept, &path).unwrap();

    assert_eq!(read_key_file(&path), Ok(Some(key)));
    assert_eq!(read_or_create_key_file(&path), Ok(key));
}

/// The same on Windows, where a name under a file is a name that is not there: a directory has the name
/// of the key.
#[cfg(windows)]
#[test]
fn breaking_a_key_file_that_cannot_be_opened_is_not_taken_for_absent() {
    let directory = TestDirectory::new("not-opened");
    let path = directory.0.join("key");
    std::fs::create_dir(&path).unwrap();

    let refusal = read_key_file(&path);

    let KeyFileError::FileSystem {
        path: named, kind, ..
    } = refusal.unwrap_err()
    else {
        unreachable!("the file system refused");
    };
    assert_eq!((named, kind), (path, io::ErrorKind::PermissionDenied));
}

/// A backup copies the folder again and again while programs create their key in it.
#[cfg(windows)]
#[test]
fn derived_a_key_is_created_and_read_while_a_backup_copies_it() {
    use std::sync::atomic::{AtomicBool, Ordering};

    const KEYS: usize = 200;
    let directory = TestDirectory::new("copied");
    let backup = TestDirectory::new("copies");
    let is_over = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !is_over.load(Ordering::Acquire) {
                for name in names_in(&directory.0) {
                    // One that has gone, or that is held, is left for the next copy.
                    std::fs::copy(directory.0.join(&name), backup.0.join(&name)).ok();
                }
            }
        });
        let outcomes: Vec<_> = (0..KEYS)
            .map(|number| {
                let path = directory.0.join(format!("key-{}", number % 4));
                let created = read_or_create_key_file(&path);
                let read = read_key_file(&path);
                let removed = remove_file_if_there(&ThisSystem, &path);
                (created, read, removed.map_err(|error| error.to_string()))
            })
            .collect();
        is_over.store(true, Ordering::Release);
        for (created, read, removed) in outcomes {
            assert_eq!(read, Ok(Some(created.unwrap())));
            assert_eq!(removed, Ok(()));
        }
    });
}

/// Held for good, the key is refused with the number of the system, and stays.
#[cfg(windows)]
#[test]
fn breaking_a_key_that_another_program_keeps_is_refused_in_the_words_of_the_system() {
    use std::os::windows::fs::OpenOptionsExt;

    let directory = TestDirectory::new("kept");
    let path = directory.0.join("key");
    let key = create_key_file(&path).unwrap();
    let kept = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();

    let refusal = read_key_file(&path).unwrap_err();

    assert!(
        refusal
            .to_string()
            .contains("being used by another process"),
        "{refusal}"
    );
    drop(kept);
    assert_eq!(read_key_file(&path), Ok(Some(key)));
}

#[cfg(windows)]
#[test]
fn breaking_a_writing_that_cannot_be_removed_is_said() {
    let directory = TestDirectory::new("not-removed");
    let path = directory.0.join("writing");
    std::fs::create_dir(&path).unwrap();

    let refusal = remove_file_if_there(&ThisSystem, &path).unwrap_err();

    assert_eq!(refusal.kind(), io::ErrorKind::PermissionDenied);
}

/// Access denied is what a file under removal answers there: the key that has the name stays.
#[cfg(windows)]
#[test]
fn neutral_an_access_denied_is_not_a_lack_of_hard_links() {
    let denied = io::Error::from(io::ErrorKind::PermissionDenied);
    let invalid_function = io::Error::from_raw_os_error(1);

    assert!(!has_no_hard_links(&denied));
    assert!(has_no_hard_links(&invalid_function));
}

#[cfg(not(windows))]
#[test]
fn breaking_a_writing_that_cannot_be_removed_is_said() {
    let directory = TestDirectory::new("not-removed");
    let file = directory.0.join("file");
    std::fs::write(&file, b"not a directory").unwrap();

    let refusal = remove_file_if_there(&ThisSystem, &file.join("writing")).unwrap_err();

    assert_eq!(refusal.kind(), io::ErrorKind::NotADirectory);
}

/// What exFAT answers: the whole file is renamed instead.
#[test]
fn inverse_a_file_system_without_hard_links_still_names_the_whole_file() {
    let directory = TestDirectory::new("no-hard-links");
    let path = directory.0.join("key");

    let system = watched(without_hard_links);
    let created = create_key_file_on(&system, &path).unwrap();

    assert_eq!(read_key_file(&path), Ok(Some(created)));
    assert_eq!(names_in(&directory.0), ["key"]);
}

/// A name that was not made durable is never said to be.
#[test]
fn breaking_a_name_whose_directory_is_gone_is_not_said_durable() {
    let directory = TestDirectory::new("directory-gone");
    let gone = directory.0.join("gone");

    let refusal = sync_name_of(&ThisSystem, &gone.join("key")).unwrap_err();

    let KeyFileError::FileSystem { kind, .. } = refusal else {
        panic!("another error: {refusal}");
    };
    assert_eq!(kind, io::ErrorKind::NotFound);
}

/// The system refuses to sync what is no disk: were the sync not asked for, there would be no refusal.
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
#[test]
fn breaking_what_the_system_cannot_sync_is_not_said_durable() {
    /// In a directory of the system that no disk holds.
    const ON_NO_DISK: &str = if cfg!(target_os = "linux") {
        "/proc/version"
    } else {
        "/dev/null"
    };

    let of_the_file = sync_file_again(&ThisSystem, Path::new("/dev/null")).unwrap_err();
    let of_the_name = sync_name_of(&ThisSystem, Path::new(ON_NO_DISK)).unwrap_err();

    for (refusal, refused) in [
        (of_the_file, "/dev/null"),
        (of_the_name, ON_NO_DISK.rsplit_once('/').unwrap().0),
    ] {
        let KeyFileError::FileSystem { path, .. } = refusal else {
            panic!("another error: {refusal}");
        };
        assert_eq!(path, Path::new(refused));
    }
}

#[test]
fn derived_a_bare_file_name_is_in_the_current_directory() {
    assert_eq!(directory_of(Path::new("key")), Path::new("."));
    assert_eq!(directory_of(Path::new("data/key")), Path::new("data"));
}

/// Two creations were cut, and a file of somebody looks a little like them.
#[test]
fn neutral_only_what_a_cut_creation_left_is_removed() {
    let directory = TestDirectory::new("cut-creations");
    let path = directory.0.join("key");
    let left = ["key.new-0123456789abcdef", "key.new-5b09647ae7306159"];
    let of_somebody = ["key.new-notes", "another.new-0123456789abcdef"];
    for name in left.iter().chain(&of_somebody) {
        std::fs::write(directory.0.join(name), "x").unwrap();
    }
    let elections_left = ["key.first", "key.first-0123456789abcdef"];
    for name in elections_left {
        let election = directory.0.join(name);
        std::fs::create_dir(&election).unwrap();
        std::fs::write(election.join("key.new-0123456789abcdef"), "x").unwrap();
    }

    remove_unfinished_key_files(&path).unwrap();

    let is_there = |name: &&str| directory.0.join(name).exists();
    assert!(!left.iter().any(is_there));
    assert!(!elections_left.iter().any(is_there));
    assert!(of_somebody.iter().all(is_there));
    assert_eq!(read_key_file(&path), Ok(None));
}

/// The README names what a killed program may leave, so that whoever sees it knows that it is of no use.
#[test]
fn derived_the_readme_names_what_a_killed_program_leaves() {
    let readme = include_str!("../../README.md");
    for suffix in [WRITING_SUFFIX, FIRST_SUFFIX] {
        let numbered = format!("`{}-", beside(Path::new("xor.dat"), suffix).display());
        assert!(readme.contains(&numbered), "{numbered}");
    }
}
