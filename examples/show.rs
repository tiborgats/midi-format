//! Prints what is in a MIDI file: its faults with their byte positions, its tracks, and its notes with start and length in
//! seconds. For a `.midi2` file it prints the messages with their times in ticks.
//!
//! `cargo run --example show -- song.mid`
#![allow(clippy::disallowed_methods, clippy::disallowed_macros)] // These rules are for the crate itself.

use std::{
    env,
    error::Error,
    ffi::OsStr,
    fs,
    io::{self, BufWriter, ErrorKind, Read, Write},
    process::ExitCode,
    time::Duration,
};

use midi_format::{
    clip::Clip,
    music::{Music, PlacedText},
    names::{Spelling, general_midi_percussion_name, note_name},
    read::{Content, ReadOptions, read},
    report::{Level, Report},
    smf::{Smf, TextKind, Tick},
};

/// The largest file, in bytes, that is read.
const LARGEST: u32 = 64 << 20;
/// The octave number of middle C (key 60): 4 here, 3 or 5 in some programs.
const MIDDLE_C: i8 = 4;
/// The drum channel of General MIDI, counted from 1.
const DRUMS: u8 = 10;

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let (Some(path), None) = (arguments.next(), arguments.next()) else {
        eprintln!("usage: show <file>");
        return ExitCode::FAILURE;
    };
    let mut out = BufWriter::new(io::stdout().lock());
    let shown = read_bounded(&path)
        .map_err(Into::into)
        .and_then(|bytes| show(&bytes, &mut out));
    match shown.and_then(|()| Ok(out.flush()?)) {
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
            eprintln!("{}: {error}", path.display());
            ExitCode::FAILURE
        }
    }
}

/// Reads at most `LARGEST + 1` bytes so oversized files are refused by `read` without loading them whole.
fn read_bounded(path: &OsStr) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(u64::from(LARGEST) + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn show(bytes: &[u8], out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    let reading = read(bytes, &ReadOptions::new(LARGEST))?;
    match &reading.content {
        Content::Standard(smf) => {
            writeln!(
                out,
                "{} bytes, {}, {} tracks, {}",
                bytes.len(),
                smf.format,
                smf.tracks.len(),
                smf.division
            )?;
            show_report(&reading.report, out)?;
            show_file(smf, out)
        }
        Content::Clip(clip) => {
            let ticks = clip
                .ticks_per_quarter
                .map_or("unknown".to_owned(), |ticks| ticks.to_string());
            writeln!(
                out,
                "{} bytes, MIDI Clip File, {ticks} ticks per quarter note",
                bytes.len()
            )?;
            show_report(&reading.report, out)?;
            show_clip(clip, out)
        }
        _ => Err("this program does not know this kind of MIDI file".into()),
    }
}

fn show_file(smf: &Smf, out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    // One for the whole file, or for each track where the tracks are independent patterns.
    for music in smf.music()? {
        show_tracks(smf, &music, out)?;
        show_notes(&music, out)?;
    }
    Ok(())
}

fn show_report(report: &Report, out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "\nReport: {} at worst", report.worst())?;
    // All findings, those that are no faults too; `faults()` gives only what is wrong.
    for finding in report.findings() {
        let place = finding
            .track
            .map_or("file".to_owned(), |track| track.to_string());
        let damage = if finding.damage { ", damage" } else { "" };
        // `{finding}` alone gives one line with the first place.
        writeln!(
            out,
            "  {}, {place}: {}{damage}; {}",
            finding.level, finding.kind, finding.done
        )?;
        for place in finding.places() {
            writeln!(out, "    {place}")?;
        }
    }
    Ok(())
}

fn show_tracks(smf: &Smf, music: &Music<'_>, out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    writeln!(out, "\nTracks")?;
    let texts = music.texts(None)?;
    for (number, track) in smf.tracks.iter().enumerate() {
        // Those of other patterns belong to other music.
        let Some(ends) = music.track_ends(number) else {
            continue;
        };
        let is_name = |text: &&PlacedText| text.kind == TextKind::Name && text.spot.track == number;
        let name = texts
            .iter()
            .find(is_name)
            .map_or("", |text| text.content.text.as_str());
        let end = ends.end().and_then(|end| music.tempo_map().time_at(end.at));
        writeln!(
            out,
            "  {number}: {}, {} events, ends at {}, {name:?}",
            track.level(),
            track.events.len(),
            seconds(end)
        )?;
    }
    Ok(())
}

fn show_notes(music: &Music<'_>, out: &mut impl Write) -> io::Result<()> {
    writeln!(
        out,
        "\nNotes\n  {:>12} {:>12}  track  channel  key   velocity",
        "start", "length"
    )?;
    for note in music.notes().all() {
        let start = music.tempo_map().time_at(note.start.at);
        let length = note
            .end
            .and_then(|end| music.tempo_map().time_between(note.start.at, end.tick.at));
        let channel = note.channel.number();
        let key = note.key.map_or("?".to_owned(), |key| {
            note_name(key, MIDDLE_C, Spelling::Sharps).to_string()
        });
        let velocity = note
            .velocity
            .map_or("?".to_owned(), |velocity| velocity.high.to_string());
        write!(
            out,
            "  {:>12} {:>12}  {:>5}  {channel:>7}  {key:<4}  {velocity:>8}",
            seconds(start),
            seconds(length),
            note.spot.track
        )?;
        if let Some(drum) = note
            .key
            .filter(|_| channel == DRUMS)
            .and_then(general_midi_percussion_name)
        {
            write!(out, "  {drum}")?;
        }
        if note.level > Level::Exact {
            write!(out, "  {}", note.level)?;
        }
        writeln!(out)?;
    }
    Ok(())
}

fn show_clip(clip: &Clip, out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    if let Some(name) = clip.clip_name()? {
        writeln!(out, "\nName: {}", String::from_utf8_lossy(&name))?;
    }
    let parts = [
        ("Profiles", &clip.profiles),
        ("Before the start", &clip.before),
        ("Music", &clip.after),
        ("After the end", &clip.after_end),
    ];
    for (title, events) in parts.into_iter().filter(|(_, events)| !events.is_empty()) {
        writeln!(out, "\n{title}")?;
        for event in events {
            writeln!(out, "  {event}")?;
        }
    }
    let tick = |tick: Option<Tick>| tick.map_or("not stated".to_owned(), |tick| tick.to_string());
    writeln!(
        out,
        "\nStart: {}\nEnd: {}",
        tick(clip.start),
        tick(clip.end)
    )?;
    Ok(())
}

/// Prints a time, or that it is not known.
fn seconds(time: Option<Duration>) -> String {
    time.map_or("?".to_owned(), |time| {
        format!("{:.3} s", time.as_secs_f64())
    })
}
