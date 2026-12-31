// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! Programs that create one key at the same moment, one step of one program at a time, in the orders that this file
//! chooses. Left to the processor, the orders that lose a key come once in a thousand runs, or never.

use std::cell::Cell;
use std::io;
use std::path::Path;
use std::sync::{Condvar, Mutex};

use super::already_exists;
use super::memory_system::{EACH_FILE_SYSTEM, FileSystem, MemoryDisk, MemorySystem};
use super::watched_system::{Step, WatchedSystem};
use crate::ObfuscationKey;
use crate::key_file::KeyFileError;
use crate::key_file::creation::{create_key_file_on, read_or_create_key_file_on};
use crate::key_file::system::System;

type Created = Result<ObfuscationKey, KeyFileError>;

/// What each program calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    ReadOrCreate,
    Create,
}

impl Call {
    fn asked_of(self, system: &impl System, path: &Path) -> Created {
        match self {
            Call::ReadOrCreate => read_or_create_key_file_on(system, path),
            Call::Create => create_key_file_on(system, path),
        }
    }
}

/// The programs of a run, and how their steps may mix.
#[derive(Debug, Clone, Copy)]
struct Programs {
    call: Call,
    count: usize,
    /// How many times a program that could go on is interrupted, at most.
    interruptions: usize,
    /// The step where the first program is killed.
    killed_at: Option<usize>,
}

/// Where a program stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Between two steps.
    Runs,
    /// Before a step, until its turn.
    Waits,
    /// It has its answer.
    Ended,
}

/// The program that does a step, of those that could.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    could: Vec<usize>,
    chosen: usize,
}

#[derive(Debug)]
struct Course {
    standings: Vec<Standing>,
    /// The programs to choose for the first steps. After them, or in the place of one that ended, a program goes on for as
    /// long as it can.
    order: Vec<usize>,
    choices: Vec<Choice>,
}

impl Course {
    /// Gives the turn to a program, once none runs.
    fn choose_the_next(&mut self) {
        if self.standings.contains(&Standing::Runs) {
            return;
        }
        let waits = |program: &usize| self.standings[*program] == Standing::Waits;
        let could: Vec<usize> = (0..self.standings.len()).filter(waits).collect();
        let Some(first) = could.first() else {
            return;
        };
        let last = self.choices.last().map_or(0, |choice| choice.chosen);
        let goes_on = if could.contains(&last) { last } else { *first };
        let wanted = self.order.get(self.choices.len()).copied();
        let chosen = wanted
            .filter(|program| could.contains(program))
            .unwrap_or(goes_on);
        self.standings[chosen] = Standing::Runs;
        self.choices.push(Choice { could, chosen });
    }
}

/// Lets one program at a time do one step.
struct Turns {
    course: Mutex<Course>,
    changed: Condvar,
}

impl Turns {
    fn new(programs: usize, order: &[usize]) -> Turns {
        Turns {
            course: Mutex::new(Course {
                standings: vec![Standing::Runs; programs],
                order: order.to_vec(),
                choices: Vec::new(),
            }),
            changed: Condvar::new(),
        }
    }

    /// Says that `program` stops running, and comes back at its turn, if it still wants one.
    fn stop(&self, program: usize, standing: Standing) {
        let mut course = self.course.lock().unwrap();
        course.standings[program] = standing;
        course.choose_the_next();
        self.changed.notify_all();
        let waits = |on_course: &mut Course| on_course.standings[program] == Standing::Waits;
        drop(self.changed.wait_while(course, waits).unwrap());
    }
}

const DIRECTORY: &str = "d";
const KEY_PATH: &str = "d/key";

/// What `programs` get that create one key together on `disk`, and the choices that were made. A program that is killed gets
/// nothing.
fn run_in_order(
    disk: &MemoryDisk,
    programs: Programs,
    order: &[usize],
) -> (Vec<Option<Created>>, Vec<Choice>) {
    let turns = Turns::new(programs.count, order);
    let created = std::thread::scope(|scope| {
        let mut started = Vec::new();
        for program in 0..programs.count {
            let killed_at = programs.killed_at.filter(|_| program == 0);
            let turns = &turns;
            started
                .push(scope.spawn(move || run_one(disk, programs.call, turns, program, killed_at)));
        }
        let ended = started.into_iter().map(|program| program.join().unwrap());
        ended.collect()
    });
    (created, turns.course.into_inner().unwrap().choices)
}

/// What one program gets, which waits for its turn before each step.
fn run_one(
    disk: &MemoryDisk,
    call: Call,
    turns: &Turns,
    program: usize,
    killed_at: Option<usize>,
) -> Option<Created> {
    /// Far enough from each other for the names and the keys of the programs to differ.
    const NUMBERS_OF_A_PROGRAM: u64 = 1_000;
    let first_number = (1..).nth(program).unwrap_or(1) * NUMBERS_OF_A_PROGRAM;
    let steps = Cell::new(0);
    let is_killed = || killed_at.is_some_and(|killed_at| steps.get() > killed_at);
    let system = WatchedSystem {
        system: MemorySystem::new(disk, first_number),
        before: |_: Step<'_>| {
            steps.set(steps.get() + 1);
            if is_killed() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            turns.stop(program, Standing::Waits);
            Ok(())
        },
    };
    let created = call.asked_of(&system, Path::new(KEY_PATH));
    turns.stop(program, Standing::Ended);
    (!is_killed()).then_some(created)
}

/// How many times a program that could go on was interrupted.
fn interruptions(choices: &[Choice]) -> usize {
    let is_interrupted = |pair: &&[Choice]| {
        pair[1].chosen != pair[0].chosen && pair[1].could.contains(&pair[0].chosen)
    };
    choices.windows(2).filter(is_interrupted).count()
}

/// Runs `programs` in every order that they allow, on each file system, and has `check` see what they got. Gives the
/// number of runs.
fn run_every_order(programs: Programs, check: fn(&MemoryDisk, &[Created], &str)) -> usize {
    let mut runs = 0;
    for kind in EACH_FILE_SYSTEM {
        let mut orders = vec![Vec::new()];
        while let Some(order) = orders.pop() {
            let disk = MemoryDisk::new(kind, Path::new(DIRECTORY));
            let (created, choices) = run_in_order(&disk, programs, &order);
            let chosen: Vec<usize> = choices.iter().map(|choice| choice.chosen).collect();
            let of_the_living: Vec<Created> = created.into_iter().flatten().collect();
            check(
                &disk,
                &of_the_living,
                &format!("{kind:?}, {programs:?}, {chosen:?}: {of_the_living:?}"),
            );
            runs += 1;
            for number in order.len()..choices.len() {
                orders.extend(other_orders(&choices[..=number], programs.interruptions));
            }
        }
    }
    runs
}

/// The orders that begin as `choices` and end with another choice.
fn other_orders(choices: &[Choice], interruptions_at_most: usize) -> Vec<Vec<usize>> {
    let mut orders = Vec::new();
    let (last, before) = choices.split_last().unwrap();
    for other in last.could.iter().filter(|other| **other != last.chosen) {
        let mut others = before.to_vec();
        others.push(Choice {
            could: last.could.clone(),
            chosen: *other,
        });
        if interruptions(&others) <= interruptions_at_most {
            orders.push(others.iter().map(|choice| choice.chosen).collect());
        }
    }
    orders
}

fn key_in_the_file(disk: &MemoryDisk) -> ObfuscationKey {
    let system = MemorySystem::new(disk, 0);
    system.read_key(Path::new(KEY_PATH)).unwrap().unwrap()
}

fn key_is_alone_on(disk: &MemoryDisk) -> bool {
    disk.names_in(Path::new(DIRECTORY)) == ["key"]
}

fn all_hold_the_key_of_the_file(disk: &MemoryDisk, created: &[Created], order: &str) {
    let in_the_file = key_in_the_file(disk);
    assert!(created.iter().all(|key| *key == Ok(in_the_file)), "{order}");
}

/// The same, and nothing is left beside the key.
fn all_hold_the_key_alone(disk: &MemoryDisk, created: &[Created], order: &str) {
    all_hold_the_key_of_the_file(disk, created, order);
    assert!(key_is_alone_on(disk), "{order}");
}

/// One is told that it created the key, and holds that of the file; the others, that it exists.
fn one_created_the_key_of_the_file(disk: &MemoryDisk, created: &[Created], order: &str) {
    let in_the_file = key_in_the_file(disk);
    let count = |expected: &Created| created.iter().filter(|key| *key == expected).count();
    let exists = Err(already_exists(Path::new(KEY_PATH)));
    let counts = (count(&Ok(in_the_file)), count(&exists));
    assert_eq!(counts, (1, created.len() - 1), "{order}");
    assert!(key_is_alone_on(disk), "{order}");
}

const TWO: Programs = Programs {
    call: Call::ReadOrCreate,
    count: 2,
    interruptions: 2,
    killed_at: None,
};

#[test]
fn derived_two_programs_hold_the_same_key_whatever_the_order_of_their_steps() {
    let runs = run_every_order(TWO, all_hold_the_key_alone);

    assert!(runs > 1_000, "{runs} orders");
}

#[test]
fn derived_one_of_two_programs_creates_the_key_whatever_the_order_of_their_steps() {
    let create = Programs {
        call: Call::Create,
        ..TWO
    };
    let runs = run_every_order(create, one_created_the_key_of_the_file);

    assert!(runs > 1_000, "{runs} orders");
}

#[test]
fn derived_three_programs_hold_the_same_key_whatever_the_order_of_their_steps() {
    let three = Programs {
        count: 3,
        interruptions: 1,
        ..TWO
    };
    let runs = run_every_order(three, all_hold_the_key_alone);

    assert!(runs > 500, "{runs} orders");
}

/// The first of three programs is killed at any of its steps, the two others in the middle of theirs.
#[test]
fn breaking_a_program_killed_among_others_takes_no_key_from_them() {
    let mut runs = 0;
    for killed_at in 0..30 {
        let programs = Programs {
            count: 3,
            interruptions: 1,
            killed_at: Some(killed_at),
            ..TWO
        };
        runs += run_every_order(programs, all_hold_the_key_of_the_file);
    }

    assert!(runs > 10_000, "{runs} orders");
}

/// A key is elected; a program sees it, and the name still free, and stops there. The elected key takes the name, and while
/// its program cleans up, a third key is elected, late. The program goes on: the key that it finds elected now must not
/// replace the other. These orders have more interruptions than the tests above try.
#[test]
fn breaking_a_name_seen_free_a_while_ago_is_not_taken_from_its_key() {
    /// The places of the programs.
    const STOPPED: usize = 0;
    const LATE: usize = 1;
    const NAMED: usize = 2;
    const MOST_STEPS: usize = 30;
    let three = Programs { count: 3, ..TWO };
    let steps_before_election = steps_before(Step::Rename {
        new_path: Path::new("d/key.first"),
    });
    for steps_of_stopped in 0..MOST_STEPS {
        for steps_of_named in 0..MOST_STEPS {
            let order = [
                vec![LATE; steps_before_election],
                vec![NAMED; steps_before_election + 1],
                vec![STOPPED; steps_of_stopped],
                vec![NAMED; steps_of_named],
                vec![LATE, NAMED],
            ];
            let disk = MemoryDisk::new(FileSystem::WithoutHardLinks, Path::new(DIRECTORY));
            let (created, _) = run_in_order(&disk, three, &order.concat());
            let of_all: Vec<Created> = created.into_iter().flatten().collect();
            let stops = format!("{steps_of_stopped}, {steps_of_named}: {of_all:?}");
            all_hold_the_key_alone(&disk, &of_all, &stops);
        }
    }
}

/// How many steps a program does, alone on a disk without hard links, before `wanted`.
fn steps_before(wanted: Step<'_>) -> usize {
    let disk = MemoryDisk::new(FileSystem::WithoutHardLinks, Path::new(DIRECTORY));
    let (steps, before_wanted) = (Cell::new(0), Cell::new(None));
    let system = WatchedSystem {
        system: MemorySystem::new(&disk, 1),
        before: |step: Step<'_>| {
            if step == wanted && before_wanted.get().is_none() {
                before_wanted.set(Some(steps.get()));
            }
            steps.set(steps.get() + 1);
            Ok(())
        },
    };
    read_or_create_key_file_on(&system, Path::new(KEY_PATH)).unwrap();
    before_wanted.get().unwrap()
}
