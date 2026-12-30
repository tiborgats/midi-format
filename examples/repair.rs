//! Repairs a damaged `.mid`, `.rmi` or `.midi2` file: reads it, writes a valid new file, and prints the faults and every change.
//!
//! `cargo run --example repair -- old.mid new.mid`
//!
//! The new file must not exist yet. If you know that the program that wrote the file always makes a certain mistake, name the
//! mistake or the program after the two files, so that it does not count as damage:
//! `cargo run --example repair -- old.mid new.mid EndOfTrackMissing`. Without arguments all possible names are printed.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros)] // These rules are for the crate itself.

use std::{
    env,
    error::Error,
    ffi::OsString,
    fs,
    io::{self, ErrorKind, Read, Write},
    process::ExitCode,
};

use midi_format::{
    clip::Clip,
    habit::{Habit, Habits},
    program::Program,
    read::{Content, ReadOptions, read},
    smf::{
        Smf,
        edit::OpenEnd,
        write::{Change, WriteError, WriteOptions, Written},
    },
};

/// The largest file, in bytes, that is read.
const LARGEST: u32 = 64 << 20;

fn main() -> ExitCode {
    let arguments: Vec<OsString> = env::args_os().skip(1).collect();
    let [old, new, names @ ..] = arguments.as_slice() else {
        eprintln!("usage: repair <old file> <new file> [habit or program]...");
        eprintln!("habits:");
        for habit in Habit::ALL {
            // The first is the name that this program takes, the second says what it means.
            eprintln!("  {habit:?}: {habit}");
        }
        eprintln!("programs:");
        for program in Program::ALL {
            eprintln!("  {program}");
        }
        return ExitCode::FAILURE;
    };
    match repair(old, new, names, &mut io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        // Whoever read the output has seen enough, as `head` does.
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn repair(
    old: &OsString,
    new: &OsString,
    names: &[OsString],
    out: &mut impl Write,
) -> Result<(), Box<dyn Error>> {
    let mut accept = Habits::NONE;
    for name in names {
        accept = accept.union(
            habits(name).ok_or_else(|| format!("unknown habit or program: {}", name.display()))?,
        );
    }

    let bytes = read_bounded(old).map_err(|error| format!("{}: {error}", old.display()))?;
    let reading = read(&bytes, &ReadOptions::new(LARGEST).with_accept(accept))?;
    writeln!(out, "Found: {}", reading.report.faults().count())?;
    for finding in reading.report.faults() {
        writeln!(out, "  {finding}")?;
    }

    let written = match reading.content {
        Content::Standard(smf) => settle(smf, out)?,
        Content::Clip(clip) => settle_clip(clip, out)?,
        _ => return Err("this program does not know this kind of MIDI file".into()),
    };
    let written = match written {
        Ok(written) => written,
        Err(WriteError::Refused(refusals)) => {
            for refusal in &refusals {
                writeln!(out, "Blocks writing: {refusal}")?;
            }
            return Err("nothing was written; resolve the items listed above first".into());
        }
        Err(error) => return Err(error.into()),
    };
    tell(out, "Changed in writing", &written.changes)?;

    let mut file =
        fs::File::create_new(new).map_err(|error| format!("{}: {error}", new.display()))?;
    let stored = file
        .write_all(&written.bytes)
        .and_then(|()| file.sync_all());
    stored.map_err(|error| format!("{} was not written completely: {error}", new.display()))?;
    writeln!(out, "Written: {} bytes", written.bytes.len())?;
    Ok(())
}

/// Makes the file valid without asking: accepts what is uncertain and removes what cannot be decoded. A program with a user
/// interface could ask its user instead.
fn settle(
    mut smf: Smf,
    out: &mut impl Write,
) -> Result<Result<Written, WriteError>, Box<dyn Error>> {
    // The order counts: only what is settled can be edited.
    tell(
        out,
        "Events after the end mark of a track, kept by moving the end mark",
        &smf.take_in_after_end()?,
    )?;
    tell(
        out,
        "Events that could not be decoded, removed",
        &smf.leave_out_damaged()?,
    )?;
    writeln!(
        out,
        "Uncertain, accepted as they were read: {}",
        smf.settle()
    )?;
    tell(
        out,
        "Events that the standard does not allow in this place, removed",
        &smf.leave_out_unwritable()?,
    )?;
    let ended = smf.end_open_notes(OpenEnd::AtNextStart)?;
    tell(
        out,
        "Notes that never ended, now ended at the next start of the same key or at the end of the track",
        &ended,
    )?;
    Ok(smf.write(&WriteOptions::default()))
}

/// The same for a clip.
fn settle_clip(
    mut clip: Clip,
    out: &mut impl Write,
) -> Result<Result<Written, WriteError>, Box<dyn Error>> {
    tell(
        out,
        "Messages after the end mark of the clip, kept by moving the end mark",
        &clip.take_in_after_end()?,
    )?;
    tell(
        out,
        "Messages that could not be decoded, removed",
        &clip.leave_out_damaged()?,
    )?;
    writeln!(
        out,
        "Uncertain, accepted as they were read: {}",
        clip.settle()
    )?;
    let ended = clip.end_open_notes(OpenEnd::AtNextStart)?;
    tell(
        out,
        "Notes that never ended, now ended at the next start of the same key or at the end of the clip",
        &ended,
    )?;
    let moved = clip.settle_places()?;
    writeln!(
        out,
        "Tempo and time signature changes moved to a place where the format allows them: {}",
        moved.len()
    )?;
    for moved in &moved {
        writeln!(out, "  {moved}")?;
    }
    Ok(clip.write())
}

/// The mistakes to accept for a name from the command line: a `Habit`, or a `Program` with all its habits.
fn habits(name: &OsString) -> Option<Habits> {
    let name = name.to_str()?;
    let habit = Habit::ALL
        .iter()
        .copied()
        .find(|habit| format!("{habit:?}").eq_ignore_ascii_case(name));
    let program = Program::ALL
        .iter()
        .copied()
        .find(|program| program.to_string().eq_ignore_ascii_case(name));
    habit
        .map(|habit| Habits::NONE.with(habit))
        .or(program.map(Program::habits))
}

/// Reads at most `LARGEST + 1` bytes so oversized files are refused by `read` without loading them whole.
fn read_bounded(path: &OsString) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(u64::from(LARGEST) + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Prints the changes of one step. Track and event numbers are those from before the step.
fn tell(out: &mut impl Write, what: &str, changes: &[Change]) -> io::Result<()> {
    writeln!(out, "{what}: {}", changes.len())?;
    for change in changes {
        writeln!(out, "  {change}")?;
    }
    Ok(())
}
