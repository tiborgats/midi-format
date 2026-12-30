//! Making a file from nothing, and what cannot be set.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

use std::num::{NonZeroU8, NonZeroU16, NonZeroU32};

use midi_format::{
    clip::{Clip, ClipMessage, build::AddingToClip},
    message::{
        ChannelKind, ChannelMessage,
        packet::{Address, Flex, FlexKind, FlexText, PacketMessage},
    },
    music::Spot,
    read::{ReadOptions, read},
    report::Level,
    smf::{
        Chunk, DamageReason, Division, Event, Format, KeySignature, Meta, Smf, SmpteOffset, Tempo, TextKind, Tick, TimeSignature, What,
        build::{Adding, BuildError, NewEnd, NewNote, NewParameterValue, ParameterNumber, Rounded, parameter_messages, program_messages},
        write::{At, Change, ChangeKind, EventPlace, LeftOut, Rounding, WriteOptions},
    },
    value::{Channel, Group, U7, U14},
};

const END: What = What::Meta(Meta::EndOfTrack);

fn quarter(ticks: u16) -> Division {
    Division::Quarter(NonZeroU16::new(ticks).unwrap())
}

fn smf(format: Format, tracks: usize) -> Smf {
    let mut smf = Smf::new(format, quarter(96)).unwrap();
    for track in 0..tracks {
        assert_eq!(smf.add_track(), Ok(track));
    }
    smf
}

fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

fn message(status: u8, first: u8, second: u8) -> ChannelMessage {
    ChannelMessage::from_parts(status, u7(first), u7(second)).unwrap()
}

fn sent(status: u8, first: u8, second: u8) -> What {
    What::Channel(message(status, first, second))
}

fn note(start: u64, length: u64, key: u8) -> NewNote {
    NewNote { start, length, channel: Channel::MIN, key: u7(key), velocity: u7(100), release: None }
}

/// The events of a track as ticks and contents.
fn told(smf: &Smf, track: usize) -> Vec<(u64, &What)> {
    smf.tracks[track].events.iter().map(|event| (event.tick().at, &event.what)).collect()
}

/// One track of format 0 that holds these.
fn one(add: impl FnOnce(&mut Adding<'_>)) -> Smf {
    let mut smf = smf(Format::Single, 1);
    let mut adding = smf.at_track(0).unwrap();
    add(&mut adding);
    adding.done().unwrap();
    smf
}

/// What is said about one call.
fn error(format: Format, track: usize, add: impl FnOnce(&mut Adding<'_>) -> Result<(), BuildError>) -> BuildError {
    let mut smf = smf(format, track + 1);
    let mut adding = smf.at_track(track).unwrap();
    add(&mut adding).unwrap_err()
}

#[test]
fn a_whole_file() {
    let mut smf = smf(Format::Together, 2);
    let mut adding = smf.at_track(0).unwrap();
    adding.name("Song").unwrap();
    adding.copyright("(C) 2026").unwrap();
    adding.time_signature(0, NonZeroU8::new(6).unwrap(), 8, 36).unwrap();
    adding.tempo(0, NonZeroU32::new(120).unwrap(), NonZeroU32::MIN).unwrap();
    adding.key_signature(0, -3, true).unwrap();
    adding.done().unwrap();
    let mut adding = smf.at_track(1).unwrap();
    adding.program(0, Channel::MIN, None, u7(5)).unwrap();
    adding.note(&note(0, 96, 60)).unwrap();
    adding.end_at(384).unwrap();
    adding.done().unwrap();

    let written = smf.write(&WriteOptions::default()).unwrap();
    assert!(written.changes.is_empty(), "{:?}", written.changes);
    let first = [
        &[0, 0xFF, 2, 8][..], b"(C) 2026", &[0, 0xFF, 3, 4], b"Song", &[0, 0xFF, 0x58, 4, 6, 3, 36, 8],
        &[0, 0xFF, 0x51, 3, 7, 0xA1, 0x20, 0, 0xFF, 0x59, 2, 0xFD, 1, 0, 0xFF, 0x2F, 0],
    ].concat();
    // 384 - 96 = 288 is 82 20.
    let second = [0, 0xC0, 5, 0, 0x90, 60, 100, 96, 0x90, 60, 0, 0x82, 0x20, 0xFF, 0x2F, 0];
    let expected = [
        &b"MThd\0\0\0\x06\0\x01\0\x02\0\x60"[..], b"MTrk\0\0\0", &[first.len() as u8], &first, b"MTrk\0\0\0",
        &[second.len() as u8], &second,
    ];
    assert_eq!(written.bytes, expected.concat());
}

#[test]
fn what_waits_to_be_added() {
    let mut smf = smf(Format::Together, 3);
    let mut adding = smf.at_track(2).unwrap();
    assert_eq!(format!("{adding:?}"), "Adding(track 2, 0 pending)");
    // Its beginning and its end.
    adding.note(&note(0, 5, 60)).unwrap();
    adding.text(1, TextKind::Marker, "a").unwrap();
    assert_eq!(format!("{adding:?}"), "Adding(track 2, 3 pending)");
}

#[test]
fn events_stand_behind_those_of_their_tick() {
    let smf = one(|adding| {
        for (tick, key) in [(5, 1), (3, 2), (5, 3), (0, 4), (3, 5)] {
            adding.message(tick, message(0xC0, key, 0)).unwrap();
        }
    });
    let expected = [(0, 4), (3, 2), (3, 5), (5, 1), (5, 3)].map(|(tick, key)| (tick, sent(0xC0, key, 0)));
    assert_eq!(told(&smf, 0)[..5], expected.each_ref().map(|(tick, what)| (*tick, what)));
    assert_eq!(told(&smf, 0)[5], (5, &END));

    // The same in several goes, between what is there already.
    let mut smf = smf;
    let mut adding = smf.at_track(0).unwrap();
    adding.message(3, message(0xC0, 6, 0)).unwrap();
    adding.message(4, message(0xC0, 7, 0)).unwrap();
    adding.name("n").unwrap();
    adding.done().unwrap();
    let keys: Vec<_> = told(&smf, 0).iter().filter_map(|(tick, what)| match what {
        What::Channel(ChannelMessage { kind: ChannelKind::Program { program }, .. }) => Some((*tick, program.get())),
        _ => None,
    }).collect();
    assert_eq!(keys, [(0, 4), (3, 2), (3, 5), (3, 6), (4, 7), (5, 1), (5, 3)]);
    assert_eq!(told(&smf, 0)[0], (0, &What::Text(TextKind::Name, b"n".to_vec())));
    assert_eq!(told(&smf, 0)[8], (5, &END));
}

#[test]
fn a_note_ends_before_the_next_begins() {
    let smf = one(|adding| {
        adding.note(&note(96, 96, 60)).unwrap();
        adding.message(96, message(0xC0, 1, 0)).unwrap();
        adding.note(&note(0, 96, 60)).unwrap();
        adding.note(&NewNote { release: Some(u7(9)), ..note(192, 0, 60) }).unwrap();
    });
    let (on, off) = (sent(0x90, 60, 100), sent(0x90, 60, 0));
    let (program, release) = (sent(0xC0, 1, 0), sent(0x80, 60, 9));
    let expected = [(0, &on), (96, &off), (96, &on), (96, &program), (192, &off), (192, &on), (192, &release), (192, &END)];
    assert_eq!(told(&smf, 0), expected);
}

#[test]
fn a_million_notes() {
    // Would take hours if each one moved all behind it.
    const NOTES: u64 = 1_000_000;
    let mut smf = one(|adding| {
        for start in (0..NOTES).rev() {
            adding.note(&note(start, 1, 60)).unwrap();
        }
    });
    assert_eq!(smf.tracks[0].events.len(), 2_000_001);
    // Once more behind them.
    let mut adding = smf.at_track(0).unwrap();
    for start in NOTES..2 * NOTES {
        adding.note(&note(start, 1, 60)).unwrap();
    }
    assert_eq!(adding.done(), Ok(vec![]));
    assert_eq!(smf.tracks[0].events.len(), 4_000_001);
    assert!(smf.tracks[0].events.is_sorted_by_key(|event| event.tick().at));
}

#[test]
fn programs_and_parameters() {
    let bank = U14::new(0x0102).unwrap();
    // 0x0102 is 2 times 128 and 2.
    assert_eq!(
        program_messages(Channel::MIN, Some(bank), u7(3)),
        [Some(message(0xB0, 0, 2)), Some(message(0xB0, 32, 2)), Some(message(0xC0, 3, 0))]
    );
    assert_eq!(program_messages(Channel::MIN, None, u7(3)).iter().flatten().count(), 1);
    // Bend range of 12 half tones.
    let range = ParameterNumber::Registered(U14::MIN);
    assert_eq!(
        parameter_messages(Channel::MAX, range, NewParameterValue::High(u7(12)), true),
        [
            Some(message(0xBF, 101, 0)), Some(message(0xBF, 100, 0)), Some(message(0xBF, 6, 12)), None,
            Some(message(0xBF, 101, 127)), Some(message(0xBF, 100, 127)),
        ]
    );
    let own = ParameterNumber::NonRegistered(bank);
    assert_eq!(
        parameter_messages(Channel::MIN, own, NewParameterValue::Whole(U14::from_parts(u7(7), u7(8))), false),
        [Some(message(0xB0, 99, 2)), Some(message(0xB0, 98, 2)), Some(message(0xB0, 6, 7)), Some(message(0xB0, 38, 8)), None, None]
    );
    let smf = one(|adding| {
        adding.parameter(4, Channel::MAX, range, NewParameterValue::High(u7(12)), true).unwrap();
        adding.program(4, Channel::MIN, Some(bank), u7(3)).unwrap();
    });
    assert_eq!(told(&smf, 0).len(), 5 + 3 + 1);
    assert_eq!(told(&smf, 0)[2], (4, &sent(0xBF, 6, 12)));
}

#[test]
fn tempo_tells_its_rounding() {
    let beats = |quarters, minutes| Tempo::from_beats(NonZeroU32::new(quarters).unwrap(), NonZeroU32::new(minutes).unwrap());
    let told = |quarters, minutes| beats(quarters, minutes).map(|tempo| (tempo.value.micros().get(), tempo.rounding));
    assert_eq!(told(120, 1), Some((500_000, Rounding { above: 0, parts: 120 })));
    // 60,000,000 / 90 = 666,666 and 60/90: rounded up by 30/90.
    assert_eq!(told(90, 1), Some((666_667, Rounding { above: 30, parts: 90 })));
    // 60,000,000 / 70 = 857,142 and 60/70, up by 10/70; / 110 = 545,454 and 60/110, up by 50/110.
    assert_eq!(told(70, 1), Some((857_143, Rounding { above: 10, parts: 70 })));
    assert_eq!(told(110, 1), Some((545_455, Rounding { above: 50, parts: 110 })));
    // / 130 = 461,538 and 60/130: down.
    assert_eq!(told(130, 1), Some((461_538, Rounding { above: -60, parts: 130 })));
    // 120.5 in a minute: 600,000,000 / 1205 = 497,925 and 375/1205.
    assert_eq!(told(1205, 10), Some((497_925, Rounding { above: -375, parts: 1205 })));
    assert_eq!(told(1, 1), None, "60,000,000 does not fit into 24 bits");
    assert_eq!(told(u32::MAX, 1), None, "0 is no tempo");
    assert_eq!(error(Format::Single, 0, |adding| adding.tempo(0, NonZeroU32::MIN, NonZeroU32::MIN).map(|_| ())), BuildError::Impossible);

    // The short form, and its limits: 3 a minute are 20 s for a quarter, 120,000,001 less than half a microsecond.
    let short = |bpm| {
        let mut told = Err(BuildError::Impossible);
        let smf = one(|adding| told = adding.tempo_bpm(0, bpm));
        assert_eq!(told.is_ok(), smf.tracks[0].events.iter().any(|event| matches!(event.what.meta(), Some(Meta::Tempo(_)))));
        told.map(|tempo| tempo.value.micros().get())
    };
    assert_eq!([4, 90, 120, 120_000_000].map(short), [Ok(15_000_000), Ok(666_667), Ok(500_000), Ok(1)]);
    assert_eq!([0, 3, 120_000_001].map(short), [Err(BuildError::Impossible); 3]);
}

#[test]
fn what_the_format_cannot_hold() {
    assert_eq!(Smf::new(Format::Other(3), quarter(96)), Err(BuildError::FormatUnknown));
    assert_eq!(Smf::new(Format::Single, quarter(0x8000)), Err(BuildError::DivisionUnknown));
    assert_eq!(Smf::new(Format::Single, Division::Unknown([0, 0])), Err(BuildError::DivisionUnknown));
    assert_eq!(smf(Format::Single, 1).add_track(), Err(BuildError::OneTrackOnly));
    assert_eq!(smf(Format::Single, 1).at_track(1).err(), Some(BuildError::NoSuchTrack));

    let set = |format, track, tick, what| error(format, track, |adding| adding.event(tick, what));
    let tempo = || What::Meta(Meta::Tempo(Tempo::DEFAULT));
    let meter = |numerator| {
        What::Meta(Meta::TimeSignature(TimeSignature { numerator, denominator_power: 2, clocks_in_click: 24, thirty_seconds: 8 }))
    };
    let offset = |frames| {
        What::Meta(Meta::SmpteOffset(SmpteOffset { rate_and_hours: 0x20, minutes: 0, seconds: 0, frames, hundredths: 0 }))
    };
    let text = |kind| What::Text(kind, vec![b'a']);
    let (one, many, patterns) = (Format::Single, Format::Together, Format::Patterns);
    assert_eq!(set(many, 1, 0, tempo()), BuildError::FirstTrackOnly);
    assert_eq!(set(many, 1, 0, meter(4)), BuildError::FirstTrackOnly);
    assert_eq!(set(many, 1, 0, text(TextKind::Copyright)), BuildError::FirstTrackOnly);
    assert_eq!(set(many, 1, 0, offset(0)), BuildError::FirstTrackOnly);
    assert_eq!(set(many, 1, 0, What::Meta(Meta::SequenceNumber(1))), BuildError::FirstTrackOnly);
    let mut free = smf(patterns, 2);
    let mut adding = free.at_track(1).unwrap();
    adding.event(0, What::Meta(Meta::SequenceNumber(1))).unwrap();
    adding.event(5, tempo()).unwrap();
    adding.done().unwrap();
    for kind in [TextKind::Copyright, TextKind::Name, TextKind::Device] {
        assert_eq!(set(one, 0, 1, text(kind)), BuildError::StartOnly);
    }
    assert_eq!(set(one, 0, 0, What::Meta(Meta::PatchType(1))), BuildError::XmfOnly);
    assert_eq!(set(one, 0, 0, What::SysEx(vec![0x90, 0xF7])), BuildError::Impossible);
    let twice = error(one, 0, |adding| {
        adding.event(0, text(TextKind::Device)).unwrap();
        adding.event(0, text(TextKind::Device))
    });
    assert_eq!(twice, BuildError::DeviceNamedAlready);
    assert_eq!(set(one, 0, 0, What::MetaLonger(Meta::Port(1), vec![1])), BuildError::Surplus);
    assert_eq!(set(one, 0, 0, END), BuildError::EndOfTrack);
    assert_eq!(set(one, 0, 0, meter(0)), BuildError::Impossible);
    // 25 frames have no frame 25.
    assert_eq!(set(one, 0, 0, offset(25)), BuildError::Impossible);
    assert_eq!(set(one, 0, 0, What::Meta(Meta::KeySignature(KeySignature { sharps: -8, minor: false }))), BuildError::Impossible);
    assert_eq!(set(one, 0, Tick::MAX + 1, tempo()), BuildError::TimeTooLarge);
    assert_eq!(set(one, 0, 0, What::Text(TextKind::Copyright, vec![0xA9])), BuildError::CopyrightNotAscii);
    assert_eq!(error(one, 0, |adding| adding.time_signature(0, NonZeroU8::new(4).unwrap(), 6, 24)), BuildError::Impossible);
    assert_eq!(error(one, 0, |adding| adding.note(&NewNote { velocity: U7::MIN, ..note(0, 1, 60) })), BuildError::Impossible);
    assert_eq!(error(one, 0, |adding| adding.note(&note(Tick::MAX, 1, 60))), BuildError::TimeTooLarge);
}

/// Damaged events that end a channel prefix: a message with a wrong byte, a prefix for channel 17, one without a channel.
fn ending_a_prefix() -> [What; 3] {
    [
        What::Damaged(DamageReason::DataByteAbove127, vec![0x90, 0x80, 1]),
        What::Damaged(DamageReason::ChannelPrefix, vec![0xFF, 0x20, 1, 16]),
        What::Damaged(DamageReason::MetaTooShort, vec![0xFF, 0x20, 0]),
    ]
}

fn at_tick(tick: u64, what: What) -> Event {
    Event::new(Tick { at: tick, certain: true }, 0..0, Level::Exact, what).unwrap()
}

fn words(text: &str) -> What {
    What::Text(TextKind::Text, text.as_bytes().to_vec())
}

#[test]
fn a_text_falls_to_a_prefix_whose_damaged_end_goes() {
    let prefix = || What::Meta(Meta::ChannelPrefix(Channel::new(3).unwrap()));
    let gone = ChangeKind::LeftOut(LeftOut::Damaged);
    for damaged in ending_a_prefix() {
        let copy = || damaged.try_clone().unwrap();
        let mut smf = smf(Format::Single, 1);
        smf.tracks[0].events = vec![
            at_tick(0, prefix()), at_tick(0, words("a")), at_tick(1, copy()), at_tick(1, words("b")),
            at_tick(2, sent(0x90, 60, 0)), at_tick(2, words("c")), at_tick(3, prefix()), at_tick(3, copy()), at_tick(3, END),
        ];
        smf.tracks[0].after_end = vec![at_tick(4, words("d")), at_tick(4, copy())];
        let event = |event| At::Event(EventPlace { track: 0, event });
        let behind = |event| At::AfterEnd(EventPlace { track: 0, event });
        // "a" had the prefix before, and before "c" a channel message ends it in any case.
        let listed = [
            (event(2), gone), (event(3), ChangeKind::BehindPrefix), (event(7), gone), (behind(0), ChangeKind::BehindPrefix), (behind(1), gone),
        ];
        assert_eq!(smf.leave_out_damaged().unwrap(), listed.map(|(at, kind)| Change { at, kind }), "{damaged:?}");
        assert_eq!((smf.tracks[0].events.len(), smf.tracks[0].after_end.len()), (7, 1));
    }
    // One that is about something else ends no prefix.
    let mut smf = smf(Format::Single, 1);
    let tempo = What::Damaged(DamageReason::MetaTooShort, vec![0xFF, 0x51, 0]);
    smf.tracks[0].events = vec![at_tick(0, prefix()), at_tick(0, tempo), at_tick(0, words("a")), at_tick(0, END)];
    assert_eq!(smf.leave_out_damaged().unwrap(), [Change { at: At::Event(EventPlace { track: 0, event: 1 }), kind: gone }]);
}

#[test]
fn a_new_message_brings_no_ended_prefix_back() {
    for damaged in ending_a_prefix() {
        let mut smf = smf(Format::Single, 1);
        let prefix = || What::Meta(Meta::ChannelPrefix(Channel::new(3).unwrap()));
        smf.tracks[0].events = vec![at_tick(0, prefix()), at_tick(0, damaged.try_clone().unwrap()), at_tick(9, words("a")), at_tick(9, END)];
        let mut adding = smf.at_track(0).unwrap();
        adding.message(5, message(0xC0, 1, 0)).unwrap();
        assert_eq!(adding.done().unwrap(), []);
        assert_eq!(told(&smf, 0), [(0, &prefix()), (0, &damaged), (5, &sent(0xC0, 1, 0)), (9, &words("a")), (9, &END)]);
    }
}

#[test]
fn an_error_changes_nothing() {
    let mut smf = one(|adding| adding.note(&note(0, 96, 60)).unwrap());
    let mut adding = smf.at_track(0).unwrap();
    adding.message(500, message(0xC0, 1, 0)).unwrap();
    adding.end_at(499).unwrap();
    assert_eq!(adding.done(), Err(BuildError::EndBeforeLastEvent));
    assert_eq!(told(&smf, 0).len(), 3);
    let place = |event| EventPlace { track: 0, event };
    assert_eq!(smf.end_note(place(1), 200, None), Err(BuildError::NoNote));
    assert_eq!(smf.end_note(place(0), 200, None), Err(BuildError::EndedAlready));
    assert_eq!(smf.end_note(place(9), 200, None), Err(BuildError::NoSuchEvent));
    let end = |start| NewEnd { start, tick: 7, release: None };
    let ends = [end(place(0)), end(EventPlace { track: 3, event: 0 })];
    assert_eq!(smf.end_notes(&ends), Err(BuildError::NoSuchEvent));
    assert_eq!(told(&smf, 0).len(), 3);
}

#[test]
fn texts() {
    let smf = one(|adding| {
        adding.text(0, TextKind::Marker, "Őszi dal").unwrap();
        adding.text(0, TextKind::Lyric, r"a[b]{c}\").unwrap();
    });
    let events = told(&smf, 0);
    assert_eq!(events[0].1, &What::Text(TextKind::Marker, "Őszi dal".as_bytes().to_vec()));
    // Kept as characters: the code set is that of all lyrics together.
    assert_eq!(events[1].1, &What::NewLyric(r"a\[b\]\{c\}\\".to_owned()));
    // A Windows line break is one end, as `\n` is.
    let lyric = |text: &str| one(|adding| adding.text(0, TextKind::Lyric, text).unwrap()).tracks.remove(0);
    assert_eq!(lyric("la\r\nlo\r\n"), lyric("la\nlo\n"));
    assert_ne!(lyric("la\rlo"), lyric("la\nlo"));
    assert_eq!(error(Format::Single, 0, |adding| adding.copyright("©")), BuildError::CopyrightNotAscii);
}

#[test]
fn an_added_note_changes_no_other() {
    let add = |smf: &mut Smf, track, notes: &[NewNote]| {
        let mut adding = smf.at_track(track).unwrap();
        for note in notes {
            adding.note(note).unwrap();
        }
        adding.done()
    };
    let refused = |smf: &mut Smf, track, notes: &[NewNote]| {
        let before = smf.try_clone().unwrap();
        assert_eq!(add(smf, track, notes), Err(BuildError::NotesWouldChange));
        assert_eq!(*smf, before);
    };
    let spans = |smf: &Smf| -> Vec<_> {
        smf.music().unwrap()[0].notes().all().iter().map(|note| (note.start.at, note.end.map(|end| end.tick.at))).collect()
    };
    let (on, off) = (|| message(0x90, 60, 100), || message(0x80, 60, 0));
    // The new start closes the note that a mode message ended.
    let mut smf = one(|adding| {
        adding.message(0, on()).unwrap();
        adding.message(5, message(0xB0, 123, 0)).unwrap();
    });
    assert_eq!(add(&mut smf, 0, &[note(10, 5, 60)]), Ok(vec![]));
    assert_eq!(spans(&smf), [(0, Some(5)), (10, Some(15))]);

    // An open note before it would take its end.
    let mut open = one(|adding| adding.message(0, on()).unwrap());
    refused(&mut open, 0, &[note(10, 5, 60)]);
    assert_eq!(add(&mut open, 0, &[note(10, 5, 61)]), Ok(vec![]));
    // So would a longer one around it, and the longer one the end of the shorter.
    let mut long = one(|adding| adding.note(&note(0, 12, 60)).unwrap());
    refused(&mut long, 0, &[note(5, 3, 60)]);
    refused(&mut long, 0, &[note(20, 9, 60), note(22, 1, 60)]);
    assert_eq!(add(&mut long, 0, &[note(5, 10, 60), note(5, 3, 61)]), Ok(vec![]));
    assert_eq!(spans(&long), [(0, Some(12)), (5, Some(15)), (5, Some(8))]);

    // The new start would close the first note at the mode message, though its end stands in another track.
    let mut across = self::smf(Format::Together, 2);
    for (track, events) in [(0, vec![(0, on()), (1, message(0xB0, 123, 0))]), (1, vec![(3, off())])] {
        let mut adding = across.at_track(track).unwrap();
        for (tick, what) in events {
            adding.message(tick, what).unwrap();
        }
        adding.done().unwrap();
    }
    assert_eq!(spans(&across), [(0, Some(3))]);
    refused(&mut across, 0, &[note(17, 3, 60)]);

    // The end stands in another track, or the mode message does.
    for (what, is_right) in [(off(), false), (message(0xB0, 123, 0), true)] {
        let mut smf = self::smf(Format::Together, 2);
        for (track, tick, what) in [(0, 0, on()), (1, 5, what)] {
            let mut adding = smf.at_track(track).unwrap();
            adding.message(tick, what).unwrap();
            adding.done().unwrap();
        }
        if is_right {
            assert_eq!(add(&mut smf, 0, &[note(10, 5, 60)]), Ok(vec![]));
        } else {
            refused(&mut smf, 0, &[note(10, 5, 60)]);
        }
    }

    // Of two notes that sounded at one time only one has its end in this track, far before the new note.
    for what in [off(), message(0xB0, 123, 0)] {
        let mut smf = self::smf(Format::Together, 2);
        for (track, events) in [(0, vec![(0, on()), (1, on()), (2, off())]), (1, vec![(100, what)])] {
            let mut adding = smf.at_track(track).unwrap();
            for (tick, what) in events {
                adding.message(tick, what).unwrap();
            }
            adding.done().unwrap();
        }
        refused(&mut smf, 0, &[note(50, 10, 60)]);
        assert_eq!(add(&mut smf, 0, &[note(50, 10, 61)]), Ok(vec![]));
    }
}

#[test]
fn a_note_over_a_change_of_the_port() {
    let port = |port| What::Meta(Meta::Port(port));
    let ported = || one(|adding| {
        adding.event(0, port(1)).unwrap();
        adding.event(10, port(2)).unwrap();
    });
    let mut smf = ported();
    let mut adding = smf.at_track(0).unwrap();
    adding.note(&note(5, 10, 60)).unwrap();
    let written = |at| Change { at, kind: ChangeKind::StateWritten };
    assert_eq!(adding.done(), Ok(vec![written(At::Track(0))]));
    let (on, off) = (sent(0x90, 60, 100), sent(0x90, 60, 0));
    let expected = [(0, &port(1)), (5, &on), (10, &port(2)), (15, &port(1)), (15, &off), (15, &port(2)), (15, &END)];
    assert_eq!(told(&smf, 0), expected);

    // What stands behind the end keeps its port, and a text its prefix; the port that the caller sets counts for all.
    let text = || What::Text(TextKind::Text, vec![b't']);
    let prefix = || What::Meta(Meta::ChannelPrefix(Channel::MAX));
    let mut smf = one(|adding| {
        for (tick, what) in [(0, prefix()), (9, text()), (9, sent(0xC0, 1, 0))] {
            adding.event(tick, what).unwrap();
        }
    });
    let mut adding = smf.at_track(0).unwrap();
    adding.message(3, message(0xC0, 2, 0)).unwrap();
    adding.event(4, port(1)).unwrap();
    assert_eq!(adding.done(), Ok(vec![written(At::Event(EventPlace { track: 0, event: 1 }))]));
    let expected = [
        (0, &prefix()), (3, &sent(0xC0, 2, 0)), (4, &port(1)), (9, &prefix()), (9, &text()), (9, &sent(0xC0, 1, 0)), (9, &END),
    ];
    assert_eq!(told(&smf, 0), expected);
}

#[test]
fn replacing_keeps_to_the_places_of_the_format() {
    let mut smf = smf(Format::Together, 2);
    for track in 0..2 {
        let mut adding = smf.at_track(track).unwrap();
        for (tick, what) in [
            (0, What::Text(TextKind::Device, vec![b'd'])), (0, What::Text(TextKind::Marker, vec![b'a'])), (0, sent(0xC0, 1, 0)),
            (0, What::Text(TextKind::Marker, vec![b'b'])), (7, What::Text(TextKind::Marker, vec![b'c'])),
        ] {
            adding.event(tick, what).unwrap();
        }
        adding.done().unwrap();
    }
    let tempo = || What::Meta(Meta::Tempo(Tempo::DEFAULT));
    let text = |kind| What::Text(kind, vec![b'n']);
    let mut replace = |track, event, what| {
        let before = smf.try_clone().unwrap();
        let result = smf.replace(EventPlace { track, event }, what);
        assert_eq!(result.is_err(), smf == before);
        result.map(|_| ())
    };
    assert_eq!(replace(1, 1, tempo()), Err(BuildError::FirstTrackOnly));
    assert_eq!(replace(1, 1, text(TextKind::Copyright)), Err(BuildError::FirstTrackOnly));
    assert_eq!(replace(1, 4, text(TextKind::Name)), Err(BuildError::StartOnly));
    // Tick 0 alone is not enough: something was sent before.
    assert_eq!(replace(1, 3, text(TextKind::Name)), Err(BuildError::StartOnly));
    assert_eq!(replace(1, 1, text(TextKind::Device)), Err(BuildError::DeviceNamedAlready));
    assert_eq!(replace(1, 0, text(TextKind::Device)), Ok(()));
    assert_eq!(replace(1, 1, text(TextKind::Name)), Ok(()));
    assert_eq!(replace(0, 4, tempo()), Ok(()));
}

#[test]
fn a_note_inside_an_exclusive_message() {
    let make = || one(|adding| {
        adding.event(3, What::SysEx(vec![1])).unwrap();
        adding.event(6, What::Escape(vec![2, 0xF7])).unwrap();
    });
    // At tick 3 an end comes before the first part, but a start behind it.
    for (tick, fits) in [(1, true), (2, false), (3, false), (4, false), (5, false), (6, true)] {
        let mut smf = make();
        let mut adding = smf.at_track(0).unwrap();
        adding.note(&note(tick, 2, 60)).unwrap();
        assert_eq!(adding.done(), if fits { Ok(vec![]) } else { Err(BuildError::SysExParted) }, "{tick}");
        assert_eq!(smf == make(), !fits);
    }
}

#[test]
fn each_note_has_the_port_of_its_start() {
    let port = What::Meta(Meta::Port(1));
    let mut smf = one(|adding| adding.event(5, What::Meta(Meta::Port(1))).unwrap());
    let mut adding = smf.at_track(0).unwrap();
    // The later one first.
    adding.note(&note(7, 1, 60)).unwrap();
    adding.note(&note(1, 1, 60)).unwrap();
    assert_eq!(adding.done(), Ok(vec![]));
    let (on, off) = (sent(0x90, 60, 100), sent(0x90, 60, 0));
    assert_eq!(told(&smf, 0), [(1, &on), (2, &off), (5, &port), (7, &on), (8, &off), (8, &END)]);
}

#[test]
fn a_channel_event_before_an_added_part_of_a_message() {
    let done = |smf: &mut Smf, events: Vec<(u64, What)>| {
        let mut adding = smf.at_track(0).unwrap();
        for (tick, what) in events {
            adding.event(tick, what).unwrap();
        }
        adding.done()
    };
    let (begun, part) = (|| What::SysEx(vec![1]), || What::Escape(vec![2]));
    let (last, program) = (|| What::Escape(vec![3, 0xF7]), || sent(0xC0, 1, 0));
    // Behind a message that is open at the end of the track, before others at a later tick, and in one that is all new.
    let open = || one(|adding| adding.event(3, begun()).unwrap());
    let later = || one(|adding| {
        adding.event(3, begun()).unwrap();
        adding.event(9, What::Text(TextKind::Marker, vec![b'm'])).unwrap();
    });
    for make in [&open as &dyn Fn() -> Smf, &later, &|| one(|_| {})] {
        let is_new = make().tracks[0].events.len() == 1;
        let with = |rest: Vec<(u64, What)>| if is_new { std::iter::once((3, begun())).chain(rest).collect() } else { rest };
        for (rest, fits) in [
            (vec![(4, program()), (5, last())], false),
            (vec![(4, part()), (5, program()), (6, last())], false),
            (vec![(4, last()), (5, program()), (6, last())], true),
            (vec![(4, part()), (5, last()), (6, program())], true),
            (vec![(4, program()), (5, begun()), (6, last())], true),
            (vec![(4, program())], true),
        ] {
            let mut smf = make();
            assert_eq!(done(&mut smf, with(rest)), if fits { Ok(vec![]) } else { Err(BuildError::SysExParted) });
            assert_eq!(smf == make(), !fits);
        }
    }
    // The channel event was there before, and only the new part puts it into the message.
    let old = || one(|adding| {
        adding.event(3, begun()).unwrap();
        adding.event(4, program()).unwrap();
    });
    assert_eq!(done(&mut old(), vec![(5, last())]), Err(BuildError::SysExParted));
    // An escape behind a whole message is no part of it.
    let whole = one(|adding| {
        adding.event(3, What::SysEx(vec![1, 0xF7])).unwrap();
        adding.event(4, program()).unwrap();
    });
    assert_eq!(done(&mut { whole }, vec![(5, last())]), Ok(vec![]));
}

#[test]
fn a_new_message_takes_no_old_escape_from_behind_a_channel_event() {
    let (begun, part, last) = (|| What::SysEx(vec![1]), || What::Escape(vec![2]), || What::Escape(vec![3, 0xF7]));
    let program = || sent(0xC0, 5, 0);
    let done = |smf: &mut Smf, events: Vec<(u64, What)>| {
        let mut adding = smf.at_track(0).unwrap();
        for (tick, what) in events {
            adding.event(tick, what).unwrap();
        }
        adding.done()
    };
    // Before the new message these escapes belong to none.
    let far = || one(|adding| {
        adding.event(9, program()).unwrap();
        adding.event(12, last()).unwrap();
    });
    let near = || one(|adding| {
        adding.event(8, part()).unwrap();
        adding.event(9, program()).unwrap();
        adding.event(12, last()).unwrap();
    });
    for make in [&far as &dyn Fn() -> Smf, &near] {
        assert!(make().write(&WriteOptions::default()).is_ok());
        for (new, fits) in [
            (vec![(7, begun())], false),
            (vec![(2, begun()), (3, program()), (7, begun())], false),
            (vec![(7, begun()), (7, part())], false),
            (vec![(7, begun()), (7, last())], true),
            (vec![(10, begun())], true),
        ] {
            let mut smf = make();
            assert_eq!(done(&mut smf, new), if fits { Ok(vec![]) } else { Err(BuildError::SysExParted) });
            assert_eq!(smf == make(), !fits);
            assert!(smf.write(&WriteOptions::default()).is_ok());
        }
    }
}

#[test]
fn places_copies_and_values() {
    // `Smf::new` can stand in a constant.
    const EMPTY: Result<Smf, BuildError> = Smf::new(Format::Together, Division::Quarter(NonZeroU16::MIN));
    assert_eq!(EMPTY.map(|smf| smf.tracks.len()), Ok(0));
    const NOT_KNOWN: Result<Smf, BuildError> = Smf::new(Format::Other(3), Division::Quarter(NonZeroU16::MIN));
    assert_eq!(NOT_KNOWN, Err(BuildError::FormatUnknown));

    let mut smf = smf(Format::Together, 2);
    let mut adding = smf.at_track(1).unwrap();
    adding.event(5, sent(0xC0, 7, 0)).unwrap();
    assert_eq!(adding.done(), Ok(vec![]));
    smf.tracks[1].after_end.push(Event::new(Tick { at: 9, certain: false }, 3..8, Level::Uncertain, sent(0xC1, 1, 0)).unwrap());
    (smf.tracks[1].bytes, smf.tracks[1].found) = (2..9, Level::Lost);

    // The track has two events, and one after End of Track, which the view of the music counts as the third.
    for (track, event, there) in [(1, 0, true), (1, 1, true), (1, 2, false), (1, 3, false), (0, 0, true), (2, 0, false)] {
        let place = EventPlace { track, event };
        assert_eq!(smf.event_place(Spot { track, event }), there.then_some(place));
        assert_eq!(smf.event(place), there.then(|| &smf.tracks[track].events[event]));
    }
    assert_eq!(smf.tracks[1].try_clone().unwrap(), smf.tracks[1]);
    let chunk = Chunk { name: *b"XFIH", bytes: vec![1, 2], after_tracks: 3 };
    assert_eq!(chunk.try_clone().unwrap(), chunk);

    assert_eq!(What::Meta(Meta::Port(3)).meta(), Some(Meta::Port(3)));
    assert_eq!(What::MetaLonger(Meta::EndOfTrack, vec![1]).meta(), Some(Meta::EndOfTrack));
    for what in [sent(0xC0, 7, 0), What::UnknownMeta(0x10, vec![]), What::Text(TextKind::Text, vec![])] {
        assert_eq!(what.meta(), None);
    }
}

/// All tracks of up to three events before, with one or two added at any place.
#[test]
fn an_addition_is_refused_exactly_if_it_parts_a_message() {
    let kinds = [What::SysEx(vec![1]), What::SysEx(vec![1, 0xF7]), What::Escape(vec![2]), What::Escape(vec![3, 0xF7]), sent(0xC0, 5, 0)];
    let is_parted = |events: &[(u64, usize)]| {
        let (mut open, mut interrupted) = (false, false);
        events.iter().any(|(_, kind)| match kind {
            0 | 1 => {
                (open, interrupted) = (*kind == 0, false);
                false
            }
            2 | 3 => {
                let parted = open && interrupted;
                (open, interrupted) = (open && *kind == 2, false);
                parted
            }
            _ => {
                interrupted = true;
                false
            }
        })
    };
    let add = |smf: &mut Smf, events: &[(u64, usize)]| {
        let mut adding = smf.at_track(0).unwrap();
        for (tick, kind) in events {
            adding.event(*tick, kinds[*kind].try_clone().unwrap()).unwrap();
        }
        adding.done()
    };
    let (mut fitting, mut refused) = (0, 0);
    for length in 0..=3 {
        for number in 0..5_usize.pow(length) {
            let old: Vec<_> = (0..length).map(|at| (u64::from(at) * 10 + 10, number / 5_usize.pow(at) % 5)).collect();
            if is_parted(&old) {
                continue;
            }
            let mut file = one(|_| {});
            add(&mut file, &old).unwrap();
            let first = (0..=u64::from(length)).flat_map(|gap| (0..5).map(move |kind| (gap * 10 + 1, kind)));
            for one in first {
                let second = (one.0 / 10..=u64::from(length)).flat_map(|gap| (0..5).map(move |kind| (gap * 10 + 2, kind)));
                for new in std::iter::once(vec![one]).chain(second.map(|two| vec![one, two])) {
                    let mut all = [old.clone(), new.clone()].concat();
                    all.sort_unstable();
                    let mut smf = file.try_clone().unwrap();
                    let result = add(&mut smf, &new);
                    if is_parted(&all) {
                        refused += 1;
                        assert_eq!(result, Err(BuildError::SysExParted), "{old:?} with {new:?}");
                        assert_eq!(smf, file);
                    } else {
                        fitting += 1;
                        assert_eq!(result, Ok(vec![]), "{old:?} with {new:?}");
                        assert!(smf.write(&WriteOptions::default()).is_ok(), "{old:?} with {new:?}");
                    }
                }
            }
        }
    }
    assert!(fitting > 0 && refused > 0, "{fitting}, {refused}");
}

#[test]
fn messages_of_a_clip_with_all_their_parts() {
    let long = "a name that takes several packets";
    for (message, packets) in [
        (ClipMessage::sysex7(Group::MIN, &[0x7D; 6]).unwrap(), 1),
        (ClipMessage::sysex7(Group::MIN, &[0x7D; 13]).unwrap(), 3),
        (ClipMessage::sysex8(Group::MIN, 0, &[0; 50]).unwrap(), 4),
        (ClipMessage::text(Group::MIN, Address::Group, FlexText::ClipName, "short").unwrap(), 1),
        (ClipMessage::text(Group::MIN, Address::Group, FlexText::ClipName, long).unwrap(), 3),
    ] {
        assert_eq!((message.packets().len(), message.is_whole()), (packets, true), "{message:?}");
    }

    // Such messages cannot be built, so they are read: only the frame of a clip, and these packets.
    let whole = |packets: &[u32]| {
        let words = [&[0x0040_0000, 0x0030_01E0, 0x0040_0000, 0xF020_0000, 0, 0, 0], packets, &[0x0040_0000, 0xF021_0000, 0, 0, 0]].concat();
        let bytes = [&b"SMF2CLIP"[..], &words.into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>()].concat();
        let clip = read(&bytes, &ReadOptions::new(1000)).unwrap().into_clip().unwrap();
        clip.after.iter().map(|event| (event.message.packets().len(), event.message.is_whole())).collect::<Vec<_>>()
    };
    const NEXT: u32 = 0x0040_0000;
    let (start, middle, end) = ([0x3016_7D00, 0], [0x3026_0000, 0], [0x3032_0000, 0]);
    assert_eq!(whole(&[NEXT, 0x4090_3C00, 0xC000_0000]), [(1, true)]);
    assert_eq!(whole(&[&[NEXT][..], &start, &[NEXT], &middle, &[NEXT], &end].concat()), [(3, true)]);
    assert_eq!(whole(&[&[NEXT][..], &start].concat()), [(1, false)]);
    assert_eq!(whole(&[&[NEXT][..], &start, &[NEXT], &middle].concat()), [(2, false)]);
    assert_eq!(whole(&[&[NEXT][..], &end].concat()), [(1, false)]);
}

#[test]
fn tempo_of_a_clip() {
    let group = Group::from_number(3).unwrap();
    // The value that is returned must be the one that stands in the clip; after an error nothing may stand there.
    let add = |add: &dyn Fn(&mut AddingToClip<'_>) -> Result<Rounded<NonZeroU32>, BuildError>| {
        let mut clip = Clip::new(NonZeroU16::new(480).unwrap());
        let mut adding = clip.add_after();
        let told = add(&mut adding);
        adding.done().unwrap();
        let messages: Vec<_> = clip.after.iter().map(|event| event.message.message()).collect();
        let tempo = |value| PacketMessage::Flex(Flex { group, address: Address::Group, kind: FlexKind::Tempo(Some(value)) });
        assert_eq!(messages, told.iter().map(|told| tempo(told.value)).collect::<Vec<_>>());
        told.map(|told| (told.value.get(), told.rounding))
    };
    let bpm = |bpm| add(&|adding| adding.tempo_bpm(0, group, bpm));
    // 6,000,000,000 units of 10 ns are a minute.
    assert_eq!(bpm(120), Ok((50_000_000, Rounding { above: 0, parts: 120 })));
    assert_eq!(bpm(60), Ok((100_000_000, Rounding { above: 0, parts: 60 })));
    // / 90 = 66,666,666 and 60/90: up by 30/90. / 130 = 46,153,846 and 20/130: down.
    assert_eq!(bpm(90), Ok((66_666_667, Rounding { above: 30, parts: 90 })));
    assert_eq!(bpm(130), Ok((46_153_846, Rounding { above: -20, parts: 130 })));
    // The slowest and the fastest that the format can hold.
    assert_eq!(bpm(2), Ok((3_000_000_000, Rounding { above: 0, parts: 2 })));
    assert_eq!(bpm(u32::MAX).map(|(value, _)| value), Ok(1));
    // No tempo at all, and one of 6,000,000,000 units, more than 32 bits hold.
    assert_eq!([0, 1].map(bpm), [Err(BuildError::Impossible); 2]);

    // With a fraction: 120.5 in a minute, 60,000,000,000 / 1205 = 49,792,531 and 145/1205.
    let beats = |quarters, minutes| {
        let (quarters, minutes) = (NonZeroU32::new(quarters).unwrap(), NonZeroU32::new(minutes).unwrap());
        add(&|adding| adding.tempo(0, group, quarters, minutes))
    };
    assert_eq!(beats(1205, 10), Ok((49_792_531, Rounding { above: -145, parts: 1205 })));
    assert_eq!(beats(1, 1), Err(BuildError::Impossible));
}
