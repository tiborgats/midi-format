//! Files changed by chance: no panic, a complete account, and refused only for the reasons that the specification lists.
//!
//! Twenty thousand in the usual run; before a release a million: `MIDI_FORMAT_FILES=1000000 cargo test --release --test random`.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod survey;

use std::{
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::atomic::{AtomicU64, Ordering},
    thread,
};

use common::{all_events, check_refusal, every_habit, hex, smf, try_read};
use midi_format::{
    habit::{Habit, Habits},
    read::Content,
    report::{FindingKind, Level},
    smf::{
        Event, Smf, What,
        edit::OpenEnd,
        write::{At, Change, ChangeKind, EventPlace, LeftOut, Why, WriteError, WriteOptions},
    },
};
use survey::{files, refsmf};

const SEED: u64 = 20_261_226;

/// How many files: `MIDI_FORMAT_FILES`, or 20,000.
fn count() -> u64 {
    match std::env::var("MIDI_FORMAT_FILES") {
        Ok(text) => text.parse().unwrap_or_else(|_| panic!("MIDI_FORMAT_FILES must be a number, not {text:?}")),
        Err(_) => 20_000,
    }
}

/// Reads one file, strictly and with all habits accepted. `try_read` checks the account; here is what the reference reader adds.
fn check(name: &str, bytes: &[u8]) {
    let reference = refsmf::read(bytes);
    for accept in [Habits::NONE, every_habit()] {
        let reading = match try_read(bytes, accept) {
            Ok(reading) => reading,
            Err(refused) => {
                check_refusal(bytes, &refused);
                assert!(reference.is_err(), "{name}: a file without a fault is refused: {}", hex(bytes));
                continue;
            }
        };
        if let Content::Standard(smf) = &reading.content {
            // A panic of the crate itself does not know the file.
            if let Err(panic) = catch_unwind(AssertUnwindSafe(|| settle(name, bytes, smf))) {
                eprintln!("{name}: the panic above came from settling {}", hex(bytes));
                resume_unwind(panic);
            }
        }
        let findings = reading.report.findings();
        match &reference {
            // Without a fault: the same content, and nothing is damage but a row of all-zero events (A6).
            Ok(good) => {
                // Specification 2.4: a chunk has four printable letters. The reference reader asks for less.
                let named = |chunk: &[u8]| chunk.iter().take(4).all(|byte| (0x20..0x7F).contains(byte));
                if !good.canon.aliens.iter().all(|chunk| named(chunk)) {
                    let loose = |finding: &&midi_format::report::Finding| finding.kind == FindingKind::Habit(Habit::LooseBytes);
                    assert!(findings.iter().find(loose).is_some(), "{name}: nothing is told of the chunk's name: {}", hex(bytes));
                    continue;
                }
                // Specification 2.4: a track is no surplus of a longer header, though its length says so.
                let is_wrong = |finding: &midi_format::report::Finding| finding.kind == FindingKind::HeaderLengthWrong;
                let length = u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
                if findings.iter().any(is_wrong) && bytes[14..8 + length].windows(4).any(|four| four == b"MTrk") {
                    continue;
                }
                if let Some(difference) = common::difference(&good.canon, smf(&reading)) {
                    panic!("{name}: {difference}, told is {findings:?}: {}", hex(bytes));
                }
                let zeros = findings.iter().any(|finding| finding.kind == FindingKind::Zeros);
                let damage = findings.iter().find(|finding| finding.damage || finding.level == Level::Lost);
                assert!(zeros || damage.is_none(), "{name}: without a fault, but {damage:?}: {}", hex(bytes));
                let doubted = all_events(&reading).find(|event| !event.tick().certain);
                assert!(zeros || doubted.is_none(), "{name}: without a fault, but {doubted:?}: {}", hex(bytes));
            }
            // The reference reader knows no RIFF frame.
            Err(_) if matches!(&reading.content, Content::Standard(smf) if smf.riff.is_some()) => {
                assert!(!findings.is_empty(), "{name}: nothing is told of it: {}", hex(bytes));
            }
            // With one: a fault is told, not only something worth knowing.
            Err(bad) => assert!(reading.report.worst() > Level::Exact, "{name}: no fault is told of {bad:?}: {findings:?}: {}", hex(bytes)),
        }
    }
}

/// How many events `leave_out_unwritable` has left out of files changed by chance: those misplaced, and those with a status byte inside.
static LEFT_OUT: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Settles all that there is a function for. `leave_out_unwritable` takes just what `write` refuses and the other parts of such
/// messages, and afterwards nothing is refused for a reason that was settled.
fn settle(name: &str, bytes: &[u8], read: &Smf) {
    let refused = |smf: &Smf| match smf.write(&WriteOptions::default()) {
        Ok(_) => vec![],
        Err(WriteError::Refused(refusals)) => refusals,
        Err(error) => panic!("{name}: {error}: {}", hex(bytes)),
    };
    let is_unwritable = |why| matches!(why, Why::Misplaced | Why::StatusInSysEx | Why::Impossible | Why::TooLong);
    let mut smf = read.try_clone().unwrap_or_else(|e| panic!("{name}: {e:?}: {}", hex(bytes)));
    let _ = smf.settle();
    smf.leave_out_damaged().unwrap_or_else(|e| panic!("{name}: {e:?}: {}", hex(bytes)));
    // Refused where marks of lyrics run on behind the end.
    let has_no_rest = smf.leave_out_after_end().is_ok();

    let before = smf.try_clone().unwrap_or_else(|e| panic!("{name}: {e:?}: {}", hex(bytes)));
    let wanted: Vec<_> = refused(&before).into_iter().filter(|refusal| is_unwritable(refusal.why)).map(|refusal| refusal.at).collect();
    let changes = smf.leave_out_unwritable().unwrap_or_else(|e| panic!("{name}: {e:?}: {}", hex(bytes)));
    let is_out = |at| changes.iter().any(|change: &Change| change.at == at && matches!(change.kind, ChangeKind::LeftOut(_)));
    assert!(wanted.iter().all(|at| is_out(*at)), "{name}: {wanted:?}, {changes:?}: {}", hex(bytes));
    let event = |place: EventPlace| &before.tracks[place.track].events[place.event].what;
    for change in &changes {
        let At::Event(place) = change.at else { panic!("{name}: {change:?}: {}", hex(bytes)) };
        let is_right = match change.kind {
            ChangeKind::LeftOut(LeftOut::Misplaced) => wanted.contains(&change.at),
            ChangeKind::LeftOut(LeftOut::StatusInSysEx) => matches!(event(place), What::SysEx(_) | What::Escape(_)) && !wanted.is_empty(),
            ChangeKind::SysExClosed => matches!(event(place), What::Escape(_)) && !wanted.is_empty(),
            _ => false,
        };
        assert!(is_right, "{name}: {change:?}: {}", hex(bytes));
        match change.kind {
            ChangeKind::LeftOut(LeftOut::Misplaced) => LEFT_OUT[0].fetch_add(1, Ordering::Relaxed),
            ChangeKind::LeftOut(_) => LEFT_OUT[1].fetch_add(1, Ordering::Relaxed),
            _ => 0,
        };
    }
    // All others stay as they were, but for the ends that are listed.
    let mut closed = changes.iter().filter(|change| change.kind == ChangeKind::SysExClosed).count();
    let mut is_same = |old: &Event, new: &Event| {
        old == new || {
            closed = closed.wrapping_sub(1);
            old.tick() == new.tick()
                && match (&old.what, &new.what) {
                    (What::SysEx(bytes), What::SysEx(longer)) | (What::Escape(bytes), What::Escape(longer)) => {
                        longer.split_last() == Some((&0xF7, bytes.as_slice()))
                    }
                    _ => false,
                }
        }
    };
    for (track, (old, new)) in before.tracks.iter().zip(&smf.tracks).enumerate() {
        let stays = |event| !is_out(At::Event(EventPlace { track, event }));
        let old: Vec<_> = old.events.iter().enumerate().filter(|(event, _)| stays(*event)).map(|(_, event)| event).collect();
        let same = old.len() == new.events.len() && old.iter().zip(&new.events).all(|(old, new)| is_same(old, new));
        assert!(same, "{name}: track {track}, {changes:?}: {}", hex(bytes));
    }
    assert_eq!(closed, 0, "{name}: {changes:?}: {}", hex(bytes));
    if changes.is_empty() {
        assert_eq!(smf, before, "{name}: {}", hex(bytes));
    }

    let has_ends = smf.end_open_notes(OpenEnd::AtEndOfTrack).is_ok();
    for refusal in refused(&smf) {
        let is_settled = match refusal.why {
            Why::Uncertain | Why::Damaged(_) => true,
            Why::BehindEndOfTrack => has_no_rest,
            Why::NoteWithoutEnd => has_ends,
            why => is_unwritable(why),
        };
        assert!(!is_settled, "{name}: {refusal}: {}", hex(bytes));
    }
}

#[test]
fn files_changed_by_chance() {
    let base = files::good().into_iter().chain(files::irregular()).map(|(_, bytes)| bytes).filter(|bytes| bytes.len() < 400);
    let base = base.collect::<Vec<_>>();
    let (count, next) = (count(), AtomicU64::new(0));
    let work = || {
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= count {
                return;
            }
            check(&format!("file {index}"), &files::mutate(&base, SEED, index));
        }
    };
    let threads = thread::available_parallelism().map_or(4, usize::from);
    thread::scope(|scope| {
        let workers = (0..threads).map(|_| scope.spawn(work)).collect::<Vec<_>>();
        for worker in workers {
            if let Err(panic) = worker.join() {
                resume_unwind(panic);
            }
        }
    });
    // Else the check of what is left out would say nothing.
    assert!(LEFT_OUT.iter().all(|number| number.load(Ordering::Relaxed) > 20), "{LEFT_OUT:?}");
}

#[test]
fn files_of_the_survey() {
    for (name, bytes) in files::good().into_iter().chain(files::irregular()).chain(files::bad()) {
        check(name, &bytes);
    }
    check("RMID", &files::rmid());
}

/// Bytes without any order, and the same behind a sound header and the head of a track.
#[test]
fn noise() {
    let mut rng = files::Rng(SEED);
    let count = count() / 4;
    for index in 0..count {
        let mut bytes = (0..rng.below(200)).map(|_| rng.next() as u8).collect::<Vec<_>>();
        check(&format!("noise {index}"), &bytes);
        // Few different values, so that events and lengths come about.
        for byte in &mut bytes {
            *byte = [0, 0, 1, 4, 0x2F, 0x40, 0x7F, 0x80, 0x90, 0xC0, 0xF0, 0xF7, 0xFF, 0xFF, 0x51, 0x0A][usize::from(*byte % 16)];
        }
        check(&format!("noise in a track {index}"), &files::raw(&bytes));
    }
}
