// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! Patience with a file that another program holds.
//!
//! On Windows, a backup that copies a file, or an antivirus that reads it, may keep it from all the others meanwhile. The
//! key would then be refused to a program that starts at that moment, though nothing is wrong with it.

use std::io;
use std::thread;
use std::time::{Duration, Instant};

/// How long a file may be held before it is refused.
const LONGEST_HOLD: Duration = Duration::from_secs(10);
/// Between two attempts: about one step of the clock of Windows.
const PAUSE_BETWEEN_ATTEMPTS: Duration = Duration::from_millis(20);

/// What `attempt` gives, made again for as long as the system says that another program holds the file. One held for longer
/// than [`LONGEST_HOLD`] is refused in the words of the system.
pub(super) fn once_released<Answer>(
    attempt: impl FnMut() -> io::Result<Answer>,
) -> io::Result<Answer> {
    once_released_within(LONGEST_HOLD, is_held_by_another, attempt)
}

fn once_released_within<Answer>(
    longest_hold: Duration,
    is_held: impl Fn(&io::Error) -> bool,
    mut attempt: impl FnMut() -> io::Result<Answer>,
) -> io::Result<Answer> {
    let start = Instant::now();
    loop {
        match attempt() {
            Err(refusal) if is_held(&refusal) && start.elapsed() < longest_hold => {
                thread::sleep(PAUSE_BETWEEN_ATTEMPTS);
            }
            answer => return answer,
        }
    }
}

#[cfg(windows)]
fn is_held_by_another(refusal: &io::Error) -> bool {
    /// `ERROR_SHARING_VIOLATION`: open elsewhere, in a way that excludes what is asked.
    const HELD_WHOLE: i32 = 32;
    /// `ERROR_LOCK_VIOLATION`: some of its bytes are locked elsewhere.
    const HELD_IN_PART: i32 = 33;
    matches!(refusal.raw_os_error(), Some(HELD_WHOLE | HELD_IN_PART))
}

/// The other systems keep a file from nobody.
#[cfg(not(windows))]
fn is_held_by_another(_refusal: &io::Error) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const HELD: io::ErrorKind = io::ErrorKind::ResourceBusy;

    fn is_held(refusal: &io::Error) -> bool {
        refusal.kind() == HELD
    }

    #[test]
    fn passing_a_file_held_for_a_moment_is_taken_once_it_is_released() {
        let attempts = Cell::new(0);

        let answer = once_released_within(LONGEST_HOLD, is_held, || {
            attempts.set(attempts.get() + 1);
            if attempts.get() < 3 {
                Err(HELD.into())
            } else {
                Ok("the key")
            }
        });

        assert_eq!((answer.unwrap(), attempts.get()), ("the key", 3));
    }

    #[test]
    fn breaking_a_file_held_for_too_long_is_refused_in_the_words_of_the_system() {
        let answer: io::Result<()> = once_released_within(Duration::ZERO, is_held, || {
            Err(io::Error::new(HELD, "held"))
        });

        let refusal = answer.unwrap_err();
        assert_eq!(
            (refusal.kind(), refusal.to_string()),
            (HELD, "held".to_owned())
        );
    }

    #[test]
    fn neutral_any_other_refusal_comes_back_at_once() {
        let attempts = Cell::new(0);

        let answer: io::Result<()> = once_released(|| {
            attempts.set(attempts.get() + 1);
            Err(io::ErrorKind::PermissionDenied.into())
        });

        assert_eq!(answer.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(attempts.get(), 1);
    }
}
