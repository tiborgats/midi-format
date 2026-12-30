//! Writing and reading give the same again: specification section 6, last paragraph.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod survey;

use std::num::NonZeroU16;

use common::{every_habit, hex, open, try_read};
use midi_format::{
    habit::Habits,
    message::ChannelMessage,
    read::{Content, Reading},
    report::Level,
    riff::{Riff, find},
    smf::{
        Chunk, Division, Event, Format, KeySignature, Meta, Smf, SmpteOffset, Tempo, TextKind, TimeSignature, What,
        build::BuildError,
        edit::{EditError, OpenEnd},
        write::{At, Change, ChangeKind, Why, WriteError, WriteOptions, Written},
    },
    value::{Channel, U7},
};
use survey::files::{self, Rng};

#[allow(irrefutable_let_patterns)]
fn model(reading: Reading) -> Smf {
    let Content::Standard(smf) = reading.content else { panic!("not a Standard MIDI File") };
    smf
}

/// Takes a file as a careless user would: everything as it is, what is damaged left out. `None` if an open note cannot end at
/// the end of its track, since that is inside an exclusive message.
fn decided(reading: Reading) -> Option<Smf> {
    let mut smf = model(reading);
    let _ = smf.settle();
    smf.take_in_after_end().unwrap();
    smf.leave_out_damaged().unwrap();
    if matches!(smf.format, Format::Other(_)) {
        smf.format = Format::Together;
    }
    if matches!(smf.division, Division::Unknown(_)) {
        smf.division = Division::Quarter(NonZeroU16::new(96).unwrap());
    }
    match smf.end_open_notes(OpenEnd::AtEndOfTrack) {
        Ok(_) => Some(smf),
        Err(EditError::SysExParted(_)) => None,
        Err(error) => panic!("{error:?}"),
    }
}

/// Reads what was written: it must be without any fault, and a second writing must give the same bytes.
fn again(name: &str, written: &Written) -> Smf {
    let reading = open(&written.bytes, Habits::NONE);
    assert_eq!(reading.report.worst(), Level::Exact, "{name}: {:?}: {}", reading.report.findings(), hex(&written.bytes));
    let smf = model(reading);
    let second = smf.write(&WriteOptions::default()).unwrap_or_else(|error| panic!("{name}: {error:?}"));
    assert!(second.changes.is_empty(), "{name}: {:?}", second.changes);
    assert_eq!(second.bytes, written.bytes, "{name}");
    smf
}

fn write(name: &str, smf: &Smf) -> Written {
    smf.write(&WriteOptions::default()).unwrap_or_else(|error| panic!("{name}: {error:?}"))
}

/// Faults that only the caller can decide one by one; everything else `decided` has settled.
fn write_or_refuse(name: &str, smf: &Smf) -> Option<Written> {
    match smf.write(&WriteOptions::default()) {
        Ok(written) => Some(written),
        Err(WriteError::Refused(refusals)) => {
            for refusal in &refusals {
                let fair = matches!(
                    refusal.why,
                    Why::Misplaced
                        | Why::SysExInterrupted
                        | Why::StatusInSysEx
                        | Why::CopyrightNotAscii
                        | Why::LyricUndeclared
                        | Why::GapTooLong
                );
                assert!(fair, "{name}: {refusal:?}");
            }
            assert!(!refusals.is_empty());
            None
        }
        Err(error) => panic!("{name}: {error:?}"),
    }
}

/// The file that was read holds what the model held, apart from what is listed, and that is as the list says.
fn compare(name: &str, before: &Smf, changes: &[Change], read: &Smf) {
    let (mut wanted, mut now) = (before.try_clone().unwrap(), read.try_clone().unwrap());
    let mut gone = vec![vec![]; wanted.tracks.len()];
    for (gone, track) in gone.iter_mut().zip(&wanted.tracks) {
        gone.resize(track.events.len(), false);
    }
    // The places count in the model as it was, so nothing is taken out before all is looked at.
    for Change { at, kind } in changes {
        match (*at, *kind) {
            (At::File, ChangeKind::BecameFormat1) => wanted.format = Format::Together,
            (At::File, ChangeKind::SurplusLeftOut) => wanted.header_surplus.clear(),
            (At::Track(track), ChangeKind::EndOfTrackAdded) => {
                let end = now.tracks[track].events.pop().unwrap();
                assert_eq!(end.what, What::Meta(Meta::EndOfTrack), "{name}");
                let last = before.tracks[track].events.last().map_or(0, |last| last.tick().at);
                // A tempo that was moved into the track may stand behind its own events.
                let moved = changes.iter().filter_map(|change| match change.kind {
                    ChangeKind::Moved { track: to, tick } if to == track => Some(tick),
                    _ => None,
                });
                assert_eq!(end.tick().at, moved.fold(last, u64::max), "{name}");
            }
            (At::Event(place), ChangeKind::SurplusLeftOut) => {
                let event = &mut wanted.tracks[place.track].events[place.event];
                let What::MetaLonger(meta, _) = event.what else { panic!("{name}: no surplus at {place:?}") };
                event.what = What::Meta(meta);
            }
            (At::Event(place), ChangeKind::SysExClosed) => {
                let (What::SysEx(bytes) | What::Escape(bytes)) = &mut wanted.tracks[place.track].events[place.event].what else {
                    panic!("{name}: no exclusive message at {place:?}")
                };
                bytes.push(0xF7);
            }
            (At::Event(place), ChangeKind::LeftOut(_)) => gone[place.track][place.event] = true,
            (At::Event(place), ChangeKind::GapBridged(texts)) => {
                // They stand in a row before the event, which itself may be one.
                let events = &mut now.tracks[place.track].events;
                let is_bridge = |event: &Event| matches!(&event.what, What::Text(TextKind::Text, words) if words.is_empty());
                let tick = before.tracks[place.track].events[place.event].tick().at;
                let end = events.iter().position(|event| event.tick().at >= tick).unwrap();
                let start = end - texts as usize;
                assert!(events[start..end].iter().all(is_bridge), "{name}");
                events.drain(start..end);
            }
            (At::Event(_), ChangeKind::Moved { .. }) => {}
            (At::Chunk(_) | At::RiffBlock(_), ChangeKind::OrderChanged) => {}
            other => panic!("{name}: the writer lists {other:?}"),
        }
    }
    let mut chunks = vec![];
    for Change { at, kind } in changes {
        match (*at, *kind) {
            (At::Event(place), ChangeKind::Moved { track, tick }) => {
                gone[place.track][place.event] = true;
                let what = &wanted.tracks[place.track].events[place.event].what;
                let events = &mut now.tracks[track].events;
                let at = events.iter().position(|event| event.tick().at == tick && event.what == *what);
                events.remove(at.unwrap_or_else(|| panic!("{name}: {what:?} is not in track {track} at {tick}")));
            }
            (At::Chunk(chunk), _) => {
                let Chunk { name: letters, bytes, .. } = &wanted.chunks[chunk];
                let at = now.chunks.iter().position(|other| (&other.name, &other.bytes) == (letters, bytes));
                now.chunks.remove(at.unwrap_or_else(|| panic!("{name}: chunk {chunk} is lost")));
                chunks.push(chunk);
            }
            _ => {}
        }
    }
    for (track, gone) in wanted.tracks.iter_mut().zip(&gone) {
        let mut gone = gone.iter();
        track.events.retain(|_| !gone.next().unwrap());
    }
    let mut number = 0;
    wanted.chunks.retain(|_| {
        number += 1;
        !chunks.contains(&(number - 1))
    });
    assert_eq!(wanted.same_content(&now), Ok(()), "{name}: {changes:?}");
}

#[test]
fn sound_files_keep_their_content() {
    // A copyright behind another text; surplus bytes of a meta event and of the header.
    let changed = ["texts 01 to 09 in ASCII", "unknown meta 60", "header chunk of 8 bytes"];
    for (name, bytes) in files::good() {
        let smf = decided(open(&bytes, Habits::NONE)).unwrap();
        let written = write(name, &smf);
        let read = again(name, &written);
        assert_eq!(written.changes.is_empty(), !changed.contains(&name), "{name}: {:?}", written.changes);
        compare(name, &smf, &written.changes, &read);
    }
}

#[test]
fn faulty_files_become_right_ones() {
    for (name, bytes) in files::irregular().into_iter().chain(files::bad()) {
        for accept in [Habits::NONE, every_habit()] {
            let Ok(reading) = try_read(&bytes, accept) else { continue };
            let smf = decided(reading).unwrap();
            let written = write_or_refuse(name, &smf);
            assert_eq!(written.is_none(), name == "byte above 127 inside a SysEx", "{name}");
            let Some(written) = written else { continue };
            let read = again(name, &written);
            compare(name, &smf, &written.changes, &read);
        }
    }
}

#[test]
fn files_changed_by_chance() {
    let base: Vec<Vec<u8>> = files::good().into_iter().chain(files::irregular()).map(|(_, bytes)| bytes).collect();
    let (mut written_ones, mut has_changes) = (0, 0);
    for index in 0..20_000 {
        let bytes = files::mutate(&base, 0x5752_4954, index);
        let Ok(reading) = try_read(&bytes, Habits::NONE) else { continue };
        let name = format!("changed file {index}");
        let Some(smf) = decided(reading) else { continue };
        if let Some(written) = write_or_refuse(&name, &smf) {
            let read = again(&name, &written);
            compare(&name, &smf, &written.changes, &read);
            has_changes += u32::from(!written.changes.is_empty());
            written_ones += 1;
        }
    }
    assert!(written_ones > 5_000 && has_changes > 500, "only {written_ones} could be compared, {has_changes} with changes");
}

/// Any event but tempo and meter, of which only one at a tick counts.
fn event(random: &mut Rng) -> What {
    let mut byte = |end: usize| random.below(end) as u8;
    let bytes = |byte: &mut dyn FnMut(usize) -> u8, end: usize| (0..byte(20)).map(|_| byte(end)).collect::<Vec<u8>>();
    match byte(16) {
        0..=6 => {
            let (status, first, second) = (0x80 + byte(0x70), U7::new(byte(128)).unwrap(), U7::new(byte(128)).unwrap());
            What::Channel(ChannelMessage::from_parts(status, first, second).unwrap())
        }
        7 => {
            let mut content = bytes(&mut byte, 128);
            content.push(0xF7);
            What::SysEx(content)
        }
        8 => What::Escape(bytes(&mut byte, 256)),
        9 => {
            let kinds = [TextKind::Text, TextKind::Instrument, TextKind::Lyric, TextKind::Marker, TextKind::CuePoint, TextKind::Program];
            // Letters only: no text looks like a declaration, or like changed line ends.
            let letters = bytes(&mut byte, 26).into_iter().map(|letter| b'a' + letter).collect();
            What::Text(kinds[usize::from(byte(6))], letters)
        }
        10 => What::Text([TextKind::Name, TextKind::Copyright, TextKind::Device][usize::from(byte(3))], b"name".to_vec()),
        11 => What::Sequencer([&[0x7D][..], &bytes(&mut byte, 256)].concat()),
        12 => What::UnknownMeta(0x10 + byte(0x10), bytes(&mut byte, 256)),
        13 => What::Meta(Meta::KeySignature(KeySignature { sharps: byte(15) as i8 - 7, minor: byte(2) == 1 })),
        14 => What::Meta(Meta::ChannelPrefix(Channel::new(byte(16)).unwrap())),
        _ => match byte(3) {
            0 => What::Meta(Meta::SequenceNumber(u16::from(byte(256)))),
            1 => What::Meta(Meta::Port(byte(3))),
            _ => What::Meta(Meta::SmpteOffset(SmpteOffset {
                rate_and_hours: byte(4) << 5 | byte(24),
                minutes: byte(60),
                seconds: byte(60),
                frames: byte(24),
                hundredths: byte(100),
            })),
        },
    }
}

#[test]
fn models_made_by_chance() {
    let mut random = Rng(0x4D4F_4445_4C53);
    for index in 0..3_000 {
        let format = [Format::Single, Format::Together, Format::Patterns][random.below(3)];
        let division = Division::Quarter(NonZeroU16::new(1 + random.below(0x7FFF) as u16).unwrap());
        let mut smf = Smf::new(format, division).unwrap();
        let tracks = if format == Format::Single { 1 } else { 1 + random.below(4) };
        for track in 0..tracks {
            smf.add_track().unwrap();
            let mut adding = smf.at_track(track).unwrap();
            for _ in 0..random.below(40) {
                let what = event(&mut random);
                // Half of them at one of a few ticks, so that many stand together.
                let tick = [0, 1, 100, 100_000, random.below(1 << 27) as u64][random.below(5)];
                match adding.event(tick, what) {
                    Ok(()) | Err(BuildError::StartOnly | BuildError::FirstTrackOnly | BuildError::DeviceNamedAlready) => {}
                    Err(error) => panic!("{index}: {error:?}"),
                }
            }
            if track == 0 || format == Format::Patterns {
                for tick in 0..random.below(4) as u64 {
                    let tempo = Tempo::new(1 + random.below(0xFF_FFFF) as u32).unwrap();
                    adding.event(tick * 50, What::Meta(Meta::Tempo(tempo))).unwrap();
                    let numerator = 1 + random.below(255) as u8;
                    let meter = TimeSignature { numerator, denominator_power: 3, clocks_in_click: 36, thirty_seconds: 8 };
                    adding.event(tick * 77, What::Meta(Meta::TimeSignature(meter))).unwrap();
                }
            }
            adding.done().unwrap();
        }
        for after_tracks in 0..tracks as u32 {
            smf.chunks.push(Chunk { name: *b"XFIH", bytes: vec![7; random.below(5)], after_tracks });
        }
        smf.end_open_notes(OpenEnd::After(random.below(1000) as u64)).unwrap();

        let name = format!("model {index}");
        let written = write(&name, &smf);
        assert!(written.changes.is_empty(), "{name}: {:?}", written.changes);
        assert_eq!(smf.same_content(&again(&name, &written)), Ok(()), "{name}");
        assert_eq!(smf.same_content(&smf.try_clone().unwrap()), Ok(()));
    }
}

#[test]
fn rmid_files() {
    for (name, bytes) in files::good() {
        let mut smf = decided(open(&bytes, Habits::NONE)).unwrap();
        let plain = write(name, &smf);
        smf.riff = Some(vec![Chunk { name: *b"LIST", bytes: b"INFO".to_vec(), after_tracks: 0 }]);
        let wrapped = write(name, &smf);
        let Riff::Rmid(found) = find(&wrapped.bytes).unwrap() else { panic!("{name}") };
        assert!(found.faults.is_empty(), "{name}: {:?}", found.faults);
        let midi = found.midi.unwrap();
        assert_eq!(wrapped.bytes[midi.start as usize..midi.end as usize], plain.bytes, "{name}");
        assert_eq!(Some(found.blocks), smf.riff, "{name}");
        // Read again, it is the plain file with the block beside it.
        let mut same = again(name, &plain);
        same.riff = smf.riff;
        assert_eq!(same.same_content(&again(name, &wrapped)), Ok(()), "{name}");
    }
}
