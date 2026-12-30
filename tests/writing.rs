//! Section 6 of the specification, row by row. All bytes are worked out by hand from the standard.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

use std::num::{NonZeroU8, NonZeroU16};

use midi_format::{
    message::ChannelMessage,
    read::{ReadOptions, read},
    report::Level,
    smf::{
        Chunk, DamageReason, Division, Event, Format, FrameRate, KeySignature, Meta, Smf, SmpteOffset, Tempo, TextKind, Tick,
        TimeSignature, Track, What,
        build::NewEnd,
        write::{At, Change, ChangeKind, EventPlace, LeftOut, Texts, Why, WriteError, WriteOptions, Written},
    },
    value::{Channel, U7},
};

const END: What = What::Meta(Meta::EndOfTrack);

fn track(events: Vec<(u64, What)>) -> Track {
    let events = events.into_iter().map(|(at, what)| Event::new(Tick { at, certain: true }, 0..0, Level::Exact, what).unwrap());
    let mut track = Track::default();
    track.events = events.collect();
    track
}

fn smf(format: Format, tracks: Vec<Vec<(u64, What)>>) -> Smf {
    let mut smf = Smf::new(Format::Together, Division::Quarter(NonZeroU16::new(96).unwrap())).unwrap();
    smf.format = format;
    smf.tracks = tracks.into_iter().map(track).collect();
    smf
}

fn message(status: u8, first: u8, second: u8) -> What {
    What::Channel(ChannelMessage::from_parts(status, U7::new(first).unwrap(), U7::new(second).unwrap()).unwrap())
}

fn text(kind: TextKind, text: &str) -> What {
    What::Text(kind, text.as_bytes().to_vec())
}

fn tempo(micros: u32) -> What {
    What::Meta(Meta::Tempo(Tempo::new(micros).unwrap()))
}

fn meter(numerator: u8) -> What {
    What::Meta(Meta::TimeSignature(TimeSignature { numerator, denominator_power: 2, clocks_in_click: 24, thirty_seconds: 8 }))
}

fn chunk(name: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    [&name[..], &(bytes.len() as u32).to_be_bytes(), bytes].concat()
}

fn file(format: u8, tracks: &[&[u8]]) -> Vec<u8> {
    let mut file = chunk(b"MThd", &[0, format, 0, tracks.len() as u8, 0, 96]);
    for track in tracks {
        file.extend(chunk(b"MTrk", track));
    }
    file
}

fn write(smf: &Smf) -> Written {
    smf.write(&WriteOptions::default()).unwrap()
}

/// The bytes, and what is listed.
fn parts(written: Written) -> (Vec<u8>, Vec<Change>) {
    (written.bytes, written.changes)
}

fn refusals(smf: &Smf) -> Vec<(At, Why)> {
    match smf.write(&WriteOptions::default()) {
        Err(WriteError::Refused(refusals)) => refusals.into_iter().map(|refusal| (refusal.at, refusal.why)).collect(),
        other => panic!("{other:?}"),
    }
}

fn at(track: usize, event: usize) -> At {
    At::Event(EventPlace { track, event })
}

fn change(at: At, kind: ChangeKind) -> Change {
    Change { at, kind }
}

/// One track of format 0: its bytes without the last four, and the changes.
fn one(events: Vec<(u64, What)>) -> (Vec<u8>, Vec<Change>) {
    let mut events = events;
    let last = events.last().map_or(0, |last| last.0);
    events.push((last, END));
    let Written { bytes, changes, .. } = write(&smf(Format::Single, vec![events]));
    assert_eq!(&bytes[..18], b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk");
    assert_eq!(bytes[18..22], ((bytes.len() - 22) as u32).to_be_bytes());
    let (track, end) = bytes[22..].split_at(bytes.len() - 26);
    assert_eq!(end, [0, 0xFF, 0x2F, 0]);
    (track.to_vec(), changes)
}

#[test]
fn the_example_of_the_standard() {
    // RP-001 p. 12, format 0; its two events in running status get their status bytes.
    let written = write(&smf(Format::Single, vec![vec![
        (0, meter(4)),
        (0, tempo(500_000)),
        (0, message(0xC0, 5, 0)),
        (0, message(0xC1, 0x2E, 0)),
        (0, message(0xC2, 0x46, 0)),
        (0, message(0x92, 0x30, 0x60)),
        (0, message(0x92, 0x3C, 0x60)),
        (96, message(0x91, 0x43, 0x40)),
        (192, message(0x90, 0x4C, 0x20)),
        (384, message(0x82, 0x30, 0x40)),
        (384, message(0x82, 0x3C, 0x40)),
        (384, message(0x81, 0x43, 0x40)),
        (384, message(0x80, 0x4C, 0x40)),
        (384, END),
    ]]));
    let expected = file(0, &[&[
        0x00, 0xFF, 0x58, 0x04, 0x04, 0x02, 0x18, 0x08, 0x00, 0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20, //
        0x00, 0xC0, 0x05, 0x00, 0xC1, 0x2E, 0x00, 0xC2, 0x46, //
        0x00, 0x92, 0x30, 0x60, 0x00, 0x92, 0x3C, 0x60, 0x60, 0x91, 0x43, 0x40, 0x60, 0x90, 0x4C, 0x20, //
        0x81, 0x40, 0x82, 0x30, 0x40, 0x00, 0x82, 0x3C, 0x40, 0x00, 0x81, 0x43, 0x40, 0x00, 0x80, 0x4C, 0x40, //
        0x00, 0xFF, 0x2F, 0x00,
    ]]);
    assert_eq!(expected.len(), 14 + 8 + 0x3D);
    assert_eq!(parts(written), (expected, vec![]));
}

#[test]
fn numbers_have_their_shortest_form() {
    // RP-001 p. 2, all twelve.
    let known: [(u64, &[u8]); 12] = [
        (0, &[0]), (0x40, &[0x40]), (0x7F, &[0x7F]), (0x80, &[0x81, 0]), (0x2000, &[0xC0, 0]), (0x3FFF, &[0xFF, 0x7F]),
        (0x4000, &[0x81, 0x80, 0]), (0x10_0000, &[0xC0, 0x80, 0]), (0x1F_FFFF, &[0xFF, 0xFF, 0x7F]),
        (0x20_0000, &[0x81, 0x80, 0x80, 0]), (0x800_0000, &[0xC0, 0x80, 0x80, 0]), (0xFFF_FFFF, &[0xFF, 0xFF, 0xFF, 0x7F]),
    ];
    for (gap, bytes) in known {
        let expected = [bytes, &[0xC0, 1]].concat();
        assert_eq!(one(vec![(gap, message(0xC0, 1, 0))]), (expected, vec![]));
    }
    let long = vec![b'x'; 200];
    let expected = [&[0, 0xFF, 1, 0x81, 0x48][..], &long].concat();
    assert_eq!(one(vec![(0, What::Text(TextKind::Text, long))]).0, expected);
}

#[test]
fn every_event_has_its_status_byte() {
    let (bytes, _) = one(vec![
        (0, message(0x90, 60, 100)), (1, message(0x90, 60, 0)), (1, message(0xA1, 60, 33)), (1, message(0xB2, 7, 99)),
        (1, message(0xC3, 127, 0)), (1, message(0xD4, 12, 0)), (1, message(0xEF, 1, 0x7F)),
    ]);
    let expected = [
        0, 0x90, 60, 100, 1, 0x90, 60, 0, 0, 0xA1, 60, 33, 0, 0xB2, 7, 99, 0, 0xC3, 127, 0, 0xD4, 12, 0, 0xEF, 1, 0x7F,
    ];
    assert_eq!(bytes, expected);
}

#[test]
fn every_meta_event() {
    let offset = SmpteOffset { rate_and_hours: 0x21, minutes: 2, seconds: 3, frames: 4, hundredths: 5 };
    let events = vec![
        (0, What::Meta(Meta::SequenceNumber(0x0102))),
        (0, What::Meta(Meta::SmpteOffset(offset))),
        (0, What::Meta(Meta::ChannelPrefix(Channel::new(9).unwrap()))),
        (0, What::Meta(Meta::Port(0xFF))),
        (0, What::Meta(Meta::KeySignature(KeySignature { sharps: -7, minor: true }))),
        (0, What::Meta(Meta::PatchType(2))),
        (0, What::Sequencer(vec![0, 0, 0x41, 1, 0xFF])),
        (0, What::UnknownMeta(0x4B, vec![1, 0xFE])),
        (0, text(TextKind::Reserved(0x0C), "c")),
        (0, text(TextKind::Program, "")),
    ];
    let expected = [
        &[0, 0xFF, 0x00, 2, 1, 2][..], &[0, 0xFF, 0x54, 5, 0x21, 2, 3, 4, 5], &[0, 0xFF, 0x20, 1, 9], &[0, 0xFF, 0x21, 1, 0xFF],
        &[0, 0xFF, 0x59, 2, 0xF9, 1], &[0, 0xFF, 0x60, 1, 2], &[0, 0xFF, 0x7F, 5, 0, 0, 0x41, 1, 0xFF],
        &[0, 0xFF, 0x4B, 2, 1, 0xFE], &[0, 0xFF, 0x0C, 1, b'c'], &[0, 0xFF, 0x08, 0],
    ];
    assert_eq!(one(events), (expected.concat(), vec![]));
}

#[test]
fn header() {
    let frames = |rate, ticks| Division::Frames(rate, NonZeroU8::new(ticks).unwrap());
    for (division, bytes) in [
        (frames(FrameRate::F24, 4), [0xE8, 4]), (frames(FrameRate::F25, 40), [0xE7, 0x28]),
        (frames(FrameRate::F30Drop, 80), [0xE3, 80]), (frames(FrameRate::F30, 80), [0xE2, 0x50]),
        (Division::Quarter(NonZeroU16::new(0x7FFF).unwrap()), [0x7F, 0xFF]),
    ] {
        let mut smf = smf(Format::Patterns, vec![vec![(0, END)], vec![(0, END)]]);
        smf.division = division;
        assert_eq!(write(&smf).bytes[8..14], [0, 2, 0, 2, bytes[0], bytes[1]]);
    }
    for division in [Division::Unknown([0, 0]), Division::Quarter(NonZeroU16::new(0x8000).unwrap())] {
        let mut smf = smf(Format::Other(3), vec![vec![(0, END)]]);
        smf.division = division;
        assert_eq!(refusals(&smf), [(At::File, Why::FormatUnknown), (At::File, Why::DivisionUnknown)]);
    }
    assert_eq!(refusals(&smf(Format::Together, vec![])), [(At::File, Why::NoTrack)]);
    let many = smf(Format::Together, (0..65_536).map(|_| vec![(0, END)]).collect());
    assert_eq!(refusals(&many), [(At::File, Why::TooManyTracks)]);
}

#[test]
fn one_end_of_track() {
    let missing = write(&smf(Format::Single, vec![vec![(5, message(0xC0, 1, 0))]]));
    assert_eq!(missing.bytes, file(0, &[&[5, 0xC0, 1, 0, 0xFF, 0x2F, 0]]));
    assert_eq!(missing.changes, [change(At::Track(0), ChangeKind::EndOfTrackAdded)]);

    let mut twice = smf(Format::Single, vec![vec![(5, END)]]);
    twice.tracks[0].after_end = track(vec![(9, END)]).events;
    let written = write(&twice);
    assert_eq!(written.bytes, file(0, &[&[5, 0xFF, 0x2F, 0]]));
    let place = EventPlace { track: 0, event: 0 };
    assert_eq!(written.changes, [change(At::AfterEnd(place), ChangeKind::LeftOut(LeftOut::SecondEndOfTrack))]);
}

#[test]
fn events_behind_the_end_wait_for_the_caller() {
    let make = || {
        let mut smf = smf(Format::Single, vec![vec![(0, message(0x90, 60, 100)), (5, END)]]);
        smf.tracks[0].after_end = track(vec![(9, message(0x80, 60, 64)), (9, END)]).events;
        smf
    };
    let place = |event| At::AfterEnd(EventPlace { track: 0, event });
    assert_eq!(refusals(&make()), [(at(0, 0), Why::NoteWithoutEnd), (place(0), Why::BehindEndOfTrack)]);

    let mut taken = make();
    let second = change(place(1), ChangeKind::LeftOut(LeftOut::SecondEndOfTrack));
    assert_eq!(taken.take_in_after_end().unwrap(), [change(place(0), ChangeKind::TakenIn), second]);
    assert_eq!(write(&taken).bytes, file(0, &[&[0, 0x90, 60, 100, 9, 0x80, 60, 64, 0, 0xFF, 0x2F, 0]]));

    let mut left = make();
    assert_eq!(left.leave_out_after_end().unwrap(), [change(place(0), ChangeKind::LeftOut(LeftOut::BehindEndOfTrack)), second]);
    assert_eq!(refusals(&left), [(at(0, 0), Why::NoteWithoutEnd)]);

    let inside = smf(Format::Single, vec![vec![(0, END), (1, message(0xC0, 1, 0))]]);
    assert_eq!(refusals(&inside), [(at(0, 1), Why::BehindEndOfTrack)]);
}

#[test]
fn an_escape_behind_the_end_is_no_further_part() {
    let place = |event| At::AfterEnd(EventPlace { track: 0, event });
    let taken = |own: Vec<(u64, What)>, behind: Vec<(u64, What)>| {
        let mut smf = smf(Format::Single, vec![own]);
        smf.tracks[0].after_end = track(behind).events;
        let changes = smf.take_in_after_end().unwrap();
        (smf.tracks[0].events.iter().map(|event| event.what.try_clone().unwrap()).collect::<Vec<_>>(), changes)
    };
    let taken_in = |event| change(place(event), ChangeKind::TakenIn);
    let closed = |event| change(place(event), ChangeKind::SysExClosed);
    let sysex = |bytes: &[u8]| What::SysEx(bytes.to_vec());
    let escape = |bytes: &[u8]| What::Escape(bytes.to_vec());
    let song = || escape(&[0xF3, 1]);
    // The message, or its last part, gets its end.
    assert_eq!(
        taken(vec![(0, sysex(&[1])), (5, END)], vec![(6, song())]),
        (vec![sysex(&[1, 0xF7]), song(), END], vec![taken_in(0), closed(0)]),
    );
    assert_eq!(
        taken(vec![(0, sysex(&[1])), (1, escape(&[2])), (5, END)], vec![(6, tempo(1)), (6, song())]),
        (vec![sysex(&[1]), escape(&[2, 0xF7]), tempo(1), song(), END], vec![taken_in(0), taken_in(1), closed(1)]),
    );
    // It has one, or a new message begins first: nothing to close. The writer closes the second.
    for (own, behind) in [(sysex(&[1, 0xF7]), vec![(6, song())]), (sysex(&[1]), vec![(6, sysex(&[2])), (7, escape(&[3, 0xF7]))])] {
        let count = behind.len();
        let (events, changes) = taken(vec![(0, own.try_clone().unwrap()), (5, END)], behind);
        assert_eq!((&events[0], changes), (&own, (0..count).map(taken_in).collect::<Vec<_>>()));
    }
}

#[test]
fn tempo_and_meter_go_into_the_first_track() {
    let written = write(&smf(Format::Together, vec![
        vec![(0, text(TextKind::Text, "a")), (200, text(TextKind::Text, "b")), (200, END)],
        vec![(100, tempo(600_000)), (200, meter(3)), (200, message(0xC0, 1, 0)), (300, tempo(500_000)), (400, END)],
    ]));
    let expected = file(1, &[
        // The moved ones stand behind those of the first track at the same tick, and the end moves with the last.
        &[
            0, 0xFF, 1, 1, b'a', 100, 0xFF, 0x51, 3, 0x09, 0x27, 0xC0, 100, 0xFF, 1, 1, b'b', 0, 0xFF, 0x58, 4, 3, 2, 24, 8, //
            100, 0xFF, 0x51, 3, 0x07, 0xA1, 0x20, 0, 0xFF, 0x2F, 0,
        ],
        // 200 is 81 48.
        &[0x81, 0x48, 0xC0, 1, 0x81, 0x48, 0xFF, 0x2F, 0],
    ]);
    assert_eq!(written.bytes, expected);
    let moved = |event, tick| change(at(1, event), ChangeKind::Moved { track: 0, tick });
    assert_eq!(written.changes, [moved(0, 100), moved(1, 200), moved(3, 300)]);
}

#[test]
fn of_two_tempos_at_one_tick_the_last_counts() {
    let written = write(&smf(Format::Together, vec![
        vec![(0, tempo(1)), (0, meter(4)), (0, END)],
        vec![(0, tempo(2)), (0, END)],
        vec![(0, tempo(3)), (0, END)],
    ]));
    let end = &[0, 0xFF, 0x2F, 0];
    let first = [0, 0xFF, 0x58, 4, 4, 2, 24, 8, 0, 0xFF, 0x51, 3, 0, 0, 3, 0, 0xFF, 0x2F, 0];
    assert_eq!(written.bytes, file(1, &[&first, end, end]));
    let out = ChangeKind::LeftOut(LeftOut::Overridden);
    let moved = ChangeKind::Moved { track: 0, tick: 0 };
    assert_eq!(written.changes, [change(at(0, 0), out), change(at(1, 0), out), change(at(2, 0), moved)]);

    // In format 2 each pattern has its own, and nothing moves.
    let patterns = write(&smf(Format::Patterns, vec![vec![(0, tempo(1)), (0, END)], vec![(0, tempo(2)), (0, END)]]));
    assert!(patterns.changes.is_empty());
}

#[test]
fn what_belongs_to_the_start_goes_there() {
    let moved = |place, track| change(place, ChangeKind::Moved { track, tick: 0 });
    let written = write(&smf(Format::Together, vec![
        vec![(0, text(TextKind::Name, "s")), (0, text(TextKind::Copyright, "c")), (0, message(0xC0, 1, 0)), (0, END)],
        vec![
            (0, message(0xC0, 2, 0)), (0, text(TextKind::Name, "n")), (7, text(TextKind::Device, "d")),
            (7, What::Meta(Meta::SequenceNumber(5))), (7, END),
        ],
    ]));
    let expected = file(1, &[
        &[
            0, 0xFF, 2, 1, b'c', 0, 0xFF, 0, 2, 0, 5, 0, 0xFF, 3, 1, b's', 0, 0xC0, 1, 0, 0xFF, 0x2F, 0,
        ],
        &[0, 0xFF, 3, 1, b'n', 0, 0xFF, 9, 1, b'd', 0, 0xC0, 2, 7, 0xFF, 0x2F, 0],
    ]);
    assert_eq!(written.bytes, expected);
    assert_eq!(written.changes, [moved(at(0, 1), 0), moved(at(1, 1), 1), moved(at(1, 2), 1), moved(at(1, 3), 0)]);

    // In format 2 the number stays with its pattern.
    let number = || What::Meta(Meta::SequenceNumber(5));
    assert!(write(&smf(Format::Patterns, vec![vec![(0, END)], vec![(0, number()), (0, END)]])).changes.is_empty());

    // Another one stands there already.
    let twice = smf(Format::Together, vec![
        vec![(0, text(TextKind::Copyright, "a")), (0, text(TextKind::Name, "a")), (3, text(TextKind::Name, "b")), (3, END)],
        vec![(0, text(TextKind::Copyright, "b")), (0, END)],
    ]);
    assert_eq!(refusals(&twice), [(at(0, 2), Why::Misplaced), (at(1, 0), Why::Misplaced)]);
}

#[test]
fn one_device_name_in_a_track() {
    let device = |name| text(TextKind::Device, name);
    let (bytes, changes) = one(vec![(0, text(TextKind::Text, "t")), (4, device("d")), (4, message(0xC0, 1, 0))]);
    assert_eq!(bytes, [0, 0xFF, 9, 1, b'd', 0, 0xFF, 1, 1, b't', 4, 0xC0, 1]);
    assert_eq!(changes, [change(at(0, 1), ChangeKind::Moved { track: 0, tick: 0 })]);
    let two = smf(Format::Together, vec![vec![(0, device("d")), (0, device("d")), (0, END)], vec![(0, device("d")), (0, END)]]);
    assert_eq!(refusals(&two), [(at(0, 1), Why::Misplaced)]);
}

#[test]
fn others_stay_where_they_are() {
    let events = vec![(0, message(0xC0, 1, 0)), (4, text(TextKind::Instrument, "i")), (4, text(TextKind::Program, "p"))];
    assert_eq!(one(events), (vec![0, 0xC0, 1, 4, 0xFF, 4, 1, b'i', 0, 0xFF, 8, 1, b'p'], vec![]));
}

#[test]
fn surplus_bytes_are_not_written() {
    let tempo = Meta::Tempo(Tempo::DEFAULT);
    let (bytes, changes) = one(vec![(0, What::MetaLonger(tempo, vec![9]))]);
    assert_eq!(bytes, [0, 0xFF, 0x51, 3, 7, 0xA1, 0x20]);
    assert_eq!(changes, [change(at(0, 0), ChangeKind::SurplusLeftOut)]);

    let mut header = smf(Format::Single, vec![vec![(0, END)]]);
    header.header_surplus = vec![0xAA, 0xBB];
    let written = write(&header);
    assert_eq!(written.bytes, file(0, &[&[0, 0xFF, 0x2F, 0]]));
    assert_eq!(written.changes, [change(At::File, ChangeKind::SurplusLeftOut)]);
}

#[test]
fn format_0_with_several_tracks() {
    let written = write(&smf(Format::Single, vec![vec![(0, END)], vec![(0, END)]]));
    assert_eq!(written.bytes, file(1, &[&[0, 0xFF, 0x2F, 0], &[0, 0xFF, 0x2F, 0]]));
    assert_eq!(written.changes, [change(At::File, ChangeKind::BecameFormat1)]);
}

#[test]
fn damaged_events_are_named() {
    let damaged = || What::Damaged(DamageReason::TempoZero, vec![0xFF, 0x51, 3, 0, 0, 0]);
    let make = || smf(Format::Single, vec![vec![(0, damaged()), (4, damaged()), (4, END)]]);
    let why = Why::Damaged(DamageReason::TempoZero);
    assert_eq!(refusals(&make()), [(at(0, 0), why), (at(0, 1), why)]);

    let mut less = make();
    let out = ChangeKind::LeftOut(LeftOut::Damaged);
    assert_eq!(less.leave_out_damaged().unwrap(), [change(at(0, 0), out), change(at(0, 1), out)]);
    assert_eq!(write(&less).bytes, file(0, &[&[4, 0xFF, 0x2F, 0]]));

    let mut set = make();
    let place = |event| EventPlace { track: 0, event };
    assert_eq!(set.replace(place(0), tempo(500_000)), Ok(damaged()));
    assert_eq!(set.replace(place(1), tempo(600_000)), Ok(damaged()));
    let expected = [0, 0xFF, 0x51, 3, 7, 0xA1, 0x20, 4, 0xFF, 0x51, 3, 9, 0x27, 0xC0, 0, 0xFF, 0x2F, 0];
    assert_eq!(write(&set).bytes, file(0, &[&expected]));
}

#[test]
fn notes_without_an_end_are_named() {
    let make = || smf(Format::Together, vec![
        vec![(0, message(0x90, 60, 100)), (4, message(0x90, 60, 100)), (8, message(0x80, 60, 0)), (8, END)],
        // Another channel, and another port, end nothing.
        vec![(0, message(0x91, 60, 1)), (9, message(0x92, 60, 0)), (9, END)],
        vec![(0, What::Meta(Meta::Port(1))), (9, message(0x81, 60, 0)), (9, END)],
    ]);
    // First start with first end: the second note is left.
    assert_eq!(refusals(&make()), [(at(0, 1), Why::NoteWithoutEnd), (at(1, 0), Why::NoteWithoutEnd)]);

    let mut ended = make();
    let velocity = U7::new(64);
    ended.end_notes(&[
        NewEnd { start: EventPlace { track: 1, event: 0 }, tick: 5, release: velocity },
        NewEnd { start: EventPlace { track: 0, event: 1 }, tick: 20, release: None },
    ]).unwrap();
    let bytes = write(&ended).bytes;
    let first = [0, 0x90, 60, 100, 4, 0x90, 60, 100, 4, 0x80, 60, 0, 12, 0x90, 60, 0, 0, 0xFF, 0x2F, 0];
    let second = [0, 0x91, 60, 1, 5, 0x81, 60, 64, 4, 0x92, 60, 0, 0, 0xFF, 0x2F, 0];
    let third = [0, 0xFF, 0x21, 1, 1, 9, 0x81, 60, 0, 0, 0xFF, 0x2F, 0];
    assert_eq!(bytes, file(1, &[&first, &second, &third]));

    // An end in another track, and a message that ends all notes, are ends; not in format 2.
    let across = || vec![vec![(0, message(0x90, 60, 1)), (0, END)], vec![(5, message(0x80, 60, 1)), (5, END)]];
    assert!(smf(Format::Together, across()).write(&WriteOptions::default()).is_ok());
    assert_eq!(refusals(&smf(Format::Patterns, across())), [(at(0, 0), Why::NoteWithoutEnd)]);
    assert!(one(vec![(0, message(0x90, 60, 1)), (5, message(0xB0, 123, 0))]).1.is_empty());
    let before = smf(Format::Single, vec![vec![(0, message(0xB0, 123, 0)), (0, message(0x90, 60, 1)), (0, END)]]);
    assert_eq!(refusals(&before), [(at(0, 1), Why::NoteWithoutEnd)]);
    // The message is the only one of its kind in the file, and in another track; in format 2 that is another piece.
    let apart = || vec![vec![(0, message(0x90, 60, 1)), (9, END)], vec![(5, message(0xB0, 120, 0)), (9, END)]];
    assert_eq!(write(&smf(Format::Together, apart())).changes, []);
    assert_eq!(refusals(&smf(Format::Patterns, apart())), [(at(0, 0), Why::NoteWithoutEnd)]);
    // Controller 122 ends no note, nor does a mode message on another channel.
    for other in [message(0xB0, 122, 0), message(0xB1, 123, 0)] {
        let given = smf(Format::Single, vec![vec![(0, message(0x90, 60, 1)), (5, other), (9, END)]]);
        assert_eq!(refusals(&given), [(at(0, 0), Why::NoteWithoutEnd)]);
    }
}

#[test]
fn uncertain_events_wait_for_the_caller() {
    let program = || message(0xC0, 1, 0);
    let mut smf = smf(Format::Single, vec![vec![(0, program()), (0, program()), (0, program()), (0, END)]]);
    smf.tracks[0].events[0].worsen(Level::Uncertain);
    smf.tracks[0].events[1].doubt_time();
    smf.tracks[0].events[2].worsen(Level::Repaired);
    assert_eq!(refusals(&smf), [(at(0, 0), Why::Uncertain), (at(0, 1), Why::Uncertain)]);
    assert_eq!(smf.settle(), 2);
    assert_eq!(write(&smf).bytes, file(0, &[&[0, 0xC0, 1, 0, 0xC0, 1, 0, 0xC0, 1, 0, 0xFF, 0x2F, 0]]));
}

#[test]
fn exclusive_messages_are_closed() {
    let whole = one(vec![(0, What::SysEx(vec![0x7E, 0x7F, 9, 1, 0xF7]))]);
    assert_eq!(whole, (vec![0, 0xF0, 5, 0x7E, 0x7F, 9, 1, 0xF7], vec![]));

    // The example of RP-001 p. 7, in parts: C8 is 200, 64 is 100.
    let parts = one(vec![
        (0, What::SysEx(vec![0x43, 0x12, 0])),
        (200, What::Escape(vec![0x43, 0x12, 0, 0x43, 0x12, 0])),
        (300, What::Escape(vec![0x43, 0x12, 0, 0xF7])),
    ]);
    let expected = [
        0, 0xF0, 3, 0x43, 0x12, 0, 0x81, 0x48, 0xF7, 6, 0x43, 0x12, 0, 0x43, 0x12, 0, 0x64, 0xF7, 4, 0x43, 0x12, 0, 0xF7,
    ];
    assert_eq!(parts, (expected.to_vec(), vec![]));

    // The last part gets the end; an escape by itself needs none.
    let open = one(vec![
        (0, What::Escape(vec![0xF3, 1])), (0, What::SysEx(vec![1])), (0, What::SysEx(vec![2])), (0, What::Escape(vec![3])),
    ]);
    let closed = |event| change(at(0, event), ChangeKind::SysExClosed);
    let expected = vec![0, 0xF7, 2, 0xF3, 1, 0, 0xF0, 2, 1, 0xF7, 0, 0xF0, 1, 2, 0, 0xF7, 2, 3, 0xF7];
    assert_eq!(open, (expected, vec![closed(1), closed(3)]));

    // A channel event behind a message that no part goes on is no interruption, one between two parts is.
    let behind = one(vec![(0, What::SysEx(vec![1])), (0, message(0xC0, 1, 0))]);
    assert_eq!(behind, (vec![0, 0xF0, 2, 1, 0xF7, 0, 0xC0, 1], vec![closed(0)]));
    let between = smf(Format::Single, vec![vec![
        (0, What::SysEx(vec![1])), (0, message(0xC0, 1, 0)), (0, text(TextKind::Text, "t")), (0, message(0xC0, 2, 0)),
        (0, What::Escape(vec![0xF7])), (0, END),
    ]]);
    assert_eq!(refusals(&between), [(at(0, 1), Why::SysExInterrupted), (at(0, 3), Why::SysExInterrupted)]);
}

#[test]
fn unknown_chunks_keep_their_place() {
    let mut smf = smf(Format::Together, vec![vec![(0, END)], vec![(0, END)]]);
    let one = |name: &[u8; 4], bytes: &[u8], after_tracks| Chunk { name: *name, bytes: bytes.to_vec(), after_tracks };
    smf.chunks = vec![one(b"XFIH", &[1, 2, 3], 0), one(b"CASM", b"ab", 1), one(b"XFKM", &[9], 2)];
    let end = chunk(b"MTrk", &[0, 0xFF, 0x2F, 0]);
    let head = chunk(b"MThd", &[0, 1, 0, 2, 0, 96]);
    let whole = [head, chunk(b"XFIH", &[1, 2, 3]), end.clone(), chunk(b"CASM", b"ab"), end, chunk(b"XFKM", &[9])];
    assert_eq!(parts(write(&smf)), (whole.concat(), vec![]));

    smf.chunks[2].after_tracks = 7;
    assert_eq!(parts(write(&smf)), (whole.concat(), vec![change(At::Chunk(2), ChangeKind::OrderChanged)]));
    smf.chunks[0].name = *b"MTrk";
    smf.chunks[1].name = [0; 4];
    assert_eq!(refusals(&smf), [(At::Chunk(0), Why::ChunkName), (At::Chunk(1), Why::ChunkName)]);
}

#[test]
fn values_that_cannot_be() {
    let events = vec![
        (0, What::Meta(Meta::KeySignature(KeySignature { sharps: 8, minor: false }))),
        (0, meter(0)),
        (0, What::Text(TextKind::Reserved(0x10), vec![])),
        (0, What::UnknownMeta(0x51, vec![])),
        (0, What::Sequencer(vec![])),
        (0, END),
    ];
    let expected: Vec<_> = (0..5).map(|event| (at(0, event), Why::Impossible)).collect();
    assert_eq!(refusals(&smf(Format::Single, vec![events])), expected);
    let status = smf(Format::Single, vec![vec![(0, What::SysEx(vec![1, 0x90, 0xF7])), (0, What::SysEx(vec![0xF7])), (0, END)]]);
    assert_eq!(refusals(&status), [(at(0, 0), Why::StatusInSysEx)]);
    // In a further part too, but not in an F7 event by itself.
    let further = vec![(0, What::SysEx(vec![1])), (0, What::Escape(vec![0x90, 0xF7])), (0, What::Escape(vec![0x90])), (0, END)];
    assert_eq!(refusals(&smf(Format::Single, vec![further])), [(at(0, 1), Why::StatusInSysEx)]);
    let turned = smf(Format::Single, vec![vec![(5, message(0xC0, 1, 0)), (4, message(0xC0, 1, 0)), (5, END)]]);
    assert_eq!(refusals(&turned), [(at(0, 1), Why::OutOfOrder)]);
}

#[test]
fn options_one_by_one() {
    const NEW: WriteOptions = WriteOptions::new();
    assert_eq!((NEW, NEW.texts, NEW.bridge_gaps), (WriteOptions::default(), Texts::ByTheStandard, false));
    let both = NEW.with_texts(Texts::AsTheyAre).with_bridge_gaps(true);
    assert_eq!((both.texts, both.bridge_gaps), (Texts::AsTheyAre, true));
    assert_eq!(both.with_texts(Texts::ByTheStandard).with_bridge_gaps(false), NEW);
}

#[test]
fn gaps_are_bridged_only_if_asked_for() {
    const LONGEST: u64 = 0x0FFF_FFFF;
    let make = |gap| smf(Format::Single, vec![vec![(gap, message(0xC0, 1, 0)), (gap, END)]]);
    let bridge = WriteOptions::new().with_bridge_gaps(true);
    assert!(write(&make(LONGEST)).changes.is_empty());
    assert_eq!(refusals(&make(LONGEST + 1)), [(at(0, 0), Why::GapTooLong)]);

    let written = make(2 * LONGEST + 5).write(&bridge).unwrap();
    let text = [0xFF, 0xFF, 0xFF, 0x7F, 0xFF, 1, 0];
    let track = [&text[..], &text, &[5, 0xC0, 1, 0, 0xFF, 0x2F, 0]].concat();
    assert_eq!(parts(written), (file(0, &[&track]), vec![change(at(0, 0), ChangeKind::GapBridged(2))]));
    // No bridge is longer than needed.
    assert_eq!(make(2 * LONGEST).write(&bridge).unwrap().changes, [change(at(0, 0), ChangeKind::GapBridged(1))]);

    // The longest time that an event can have would need 60 GB of texts; that is counted, not tried.
    let Err(WriteError::Refused(refused)) = make(Tick::MAX).write(&bridge) else { panic!() };
    assert_eq!((refused[0].at, refused[0].why, refused.len()), (At::Track(0), Why::TooLong, 1));
}

#[test]
fn texts_against_the_standard() {
    let texts = |lyric: &[u8]| smf(Format::Single, vec![vec![
        (0, What::Text(TextKind::Copyright, "© 2026".into())),
        (0, What::Text(TextKind::Lyric, lyric.to_vec())),
        (0, What::Text(TextKind::Marker, vec![b'c', 0xE9])),
        (0, END),
    ]]);
    // "Вечер" in Windows-1251, which no lyric can state; and "é", which without a statement is Windows-1252.
    let (cyrillic, latin) = ([0xC2, 0xE5, 0xF7, 0xE5, 0xF0], [0xE9]);
    assert_eq!(refusals(&texts(&cyrillic)), [(at(0, 0), Why::CopyrightNotAscii), (at(0, 1), Why::LyricUndeclared)]);
    assert_eq!(refusals(&texts(&latin)), [(at(0, 0), Why::CopyrightNotAscii)]);
    let options = WriteOptions::new().with_texts(Texts::AsTheyAre);
    let expected = [
        &[0, 0xFF, 2, 7, 0xC2, 0xA9][..], b" 2026", &[0, 0xFF, 5, 5], &cyrillic, &[0, 0xFF, 6, 2, b'c', 0xE9, 0, 0xFF, 0x2F, 0],
    ];
    assert_eq!(texts(&cyrillic).write(&options).unwrap().bytes, file(0, &[&expected.concat()]));

    // A declaration holds for all lyrics behind it, in all tracks.
    let lyric = |bytes: &[u8]| What::Text(TextKind::Lyric, bytes.to_vec());
    let declared = smf(Format::Together, vec![
        vec![(1, lyric(&cyrillic)), (3, lyric(&cyrillic)), (3, END)],
        vec![(2, lyric(b"{@LATIN}")), (2, END)],
    ]);
    assert_eq!(refusals(&declared), [(at(0, 0), Why::LyricUndeclared)]);
}

#[test]
fn rmid() {
    let mut smf = smf(Format::Single, vec![vec![(0, message(0xC0, 1, 0)), (0, END)]]);
    let block = |name: &[u8; 4], bytes: &[u8]| Chunk { name: *name, bytes: bytes.to_vec(), after_tracks: 0 };
    smf.riff = Some(vec![block(b"LIST", b"INFO"), block(b"vers", &[1, 2, 3])]);
    let written = write(&smf);
    // The MIDI file has 14 + 8 + 7 = 29 bytes; the RIFF 4 + (8 + 30) + (8 + 4) + (8 + 4) = 66.
    let midi = file(0, &[&[0, 0xC0, 1, 0, 0xFF, 0x2F, 0]]);
    let expected = [
        &b"RIFF"[..], &[66, 0, 0, 0], b"RMID", b"data", &[29, 0, 0, 0], &midi, &[0], b"vers", &[3, 0, 0, 0, 1, 2, 3, 0], b"LIST",
        &[4, 0, 0, 0], b"INFO",
    ];
    assert_eq!(written.bytes, expected.concat());
    assert_eq!(written.changes, [change(At::RiffBlock(1), ChangeKind::OrderChanged)]);
    smf.riff = Some(vec![block(b"data", b"")]);
    assert_eq!(refusals(&smf), [(At::RiffBlock(0), Why::ChunkName)]);
    // A reader could take it for a track.
    smf.riff = Some(vec![block(b"LIST", b"INFO"), block(b"MTrk", &[0, 0xFF, 0x2F, 0])]);
    assert_eq!(refusals(&smf), [(At::RiffBlock(1), Why::ChunkName)]);
    // Or for another MIDI file.
    smf.riff = Some(vec![block(b"MThd", b"")]);
    assert_eq!(refusals(&smf), [(At::RiffBlock(0), Why::ChunkName)]);
}

#[test]
fn the_form_of_a_notes_end_is_kept() {
    let (bytes, _) = one(vec![(0, message(0x90, 1, 1)), (0, message(0x90, 1, 0)), (0, message(0x90, 1, 1)), (0, message(0x80, 1, 64))]);
    assert_eq!(bytes, [0, 0x90, 1, 1, 0, 0x90, 1, 0, 0, 0x90, 1, 1, 0, 0x80, 1, 64]);
}

#[test]
fn the_first_end_of_track_counts() {
    let written = write(&smf(Format::Single, vec![vec![(10, END), (20, END)]]));
    assert_eq!(written.changes, [change(at(0, 1), ChangeKind::LeftOut(LeftOut::SecondEndOfTrack))]);
    assert_eq!(written.bytes, file(0, &[&[10, 0xFF, 0x2F, 0]]));
}

/// The file of one track with this content, read, and what [`Smf::leave_out_unwritable`] says of it.
fn read_and_left_out(content: &[u8]) -> (Smf, Vec<Change>) {
    let mut smf = read(&file(0, &[content]), &ReadOptions::new(1 << 20)).unwrap().into_standard().unwrap();
    let _ = smf.settle();
    let changes = smf.leave_out_unwritable().unwrap();
    (smf, changes)
}

fn left_out(event: usize, why: LeftOut) -> Change {
    change(at(0, event), ChangeKind::LeftOut(why))
}

#[test]
fn what_no_other_function_settles_is_left_out() {
    let (names, changes) = read_and_left_out(&[0, 0xFF, 3, 1, b'a', 1, 0xFF, 3, 1, b'b', 0, 0xFF, 0x2F, 0]);
    assert_eq!(changes, [left_out(1, LeftOut::Misplaced)]);
    assert_eq!(parts(write(&names)), (file(0, &[&[0, 0xFF, 3, 1, b'a', 1, 0xFF, 0x2F, 0]]), vec![]));
    // Where both stand at the start, both are written.
    let both = [0, 0xFF, 3, 1, b'a', 0, 0xFF, 3, 1, b'b', 0, 0xFF, 0x2F, 0];
    let (names, changes) = read_and_left_out(&both);
    assert_eq!((changes, parts(write(&names))), (vec![], (file(0, &[&both]), vec![])));

    let (exclusive, changes) = read_and_left_out(&[0, 0xF0, 3, 0x43, 0x90, 0xF7, 5, 0xC0, 1, 0, 0xFF, 0x2F, 0]);
    assert_eq!(changes, [left_out(0, LeftOut::StatusInSysEx)]);
    assert_eq!(parts(write(&exclusive)), (file(0, &[&[5, 0xC0, 1, 0, 0xFF, 0x2F, 0]]), vec![]));
}

/// Leaves out what cannot be written, and compares all that is left.
fn leaves(tracks: Vec<Vec<(u64, What)>>, changes: &[Change], left: Vec<Vec<(u64, What)>>) {
    let mut now = smf(Format::Together, tracks);
    assert_eq!(now.leave_out_unwritable().unwrap(), changes);
    assert_eq!(now, smf(Format::Together, left));
}

#[test]
fn each_reason_for_leaving_out() {
    let device = |name| text(TextKind::Device, name);
    let offset = |hundredths| {
        What::Meta(Meta::SmpteOffset(SmpteOffset { rate_and_hours: 0, minutes: 0, seconds: 0, frames: 0, hundredths }))
    };
    let number = || What::Meta(Meta::SequenceNumber(1));
    // One of each kind stands at the start already. A second name goes only if it cannot stay where it is.
    let first = |more: Vec<(u64, What)>| {
        let start = vec![
            (0, text(TextKind::Copyright, "c")), (0, text(TextKind::Name, "n")), (0, number()), (0, offset(1)), (0, device("d")),
            (0, message(0xC0, 1, 0)),
        ];
        start.into_iter().chain(more).chain([(9, END)]).collect::<Vec<_>>()
    };
    let more = vec![(1, text(TextKind::Copyright, "c")), (1, text(TextKind::Name, "n")), (1, number()), (1, offset(1)), (1, device("e"))];
    let misplaced = |track, event| change(at(track, event), ChangeKind::LeftOut(LeftOut::Misplaced));
    leaves(
        vec![first(more), vec![(0, text(TextKind::Name, "2")), (0, number()), (0, device("f")), (0, device("f")), (0, END)]],
        &[(0, 6), (0, 7), (0, 8), (0, 9), (0, 10), (1, 1), (1, 3)].map(|(track, event)| misplaced(track, event)),
        vec![first(vec![]), vec![(0, text(TextKind::Name, "2")), (0, device("f")), (0, END)]],
    );

    let impossible = vec![
        (0, What::Meta(Meta::KeySignature(KeySignature { sharps: 8, minor: false }))), (0, meter(0)), (0, offset(100)),
        (0, What::Text(TextKind::Reserved(0x10), vec![])), (0, What::UnknownMeta(0x51, vec![])), (0, What::Sequencer(vec![])),
        (1, message(0xC0, 1, 0)), (1, END),
    ];
    let gone: Vec<_> = (0..6).map(|event| left_out(event, LeftOut::Impossible)).collect();
    leaves(vec![impossible], &gone, vec![vec![(1, message(0xC0, 1, 0)), (1, END)]]);

    // One byte more than a length can state. With its `F7` the first message has as many too.
    let long = vec![
        (0, What::SysEx(vec![0; 0x0FFF_FFFF])), (1, What::UnknownMeta(0x10, vec![0; 0x1000_0000])), (2, message(0xC0, 1, 0)), (2, END),
    ];
    leaves(vec![long], &[0, 1].map(|event| left_out(event, LeftOut::TooLong)), vec![vec![(2, message(0xC0, 1, 0)), (2, END)]]);
}

#[test]
fn a_message_is_left_out_with_all_its_parts() {
    let part = |bytes: &[u8]| What::Escape(bytes.to_vec());
    let begin = |bytes: &[u8]| What::SysEx(bytes.to_vec());
    let gone = |events: &[usize]| events.iter().map(|event| left_out(*event, LeftOut::StatusInSysEx)).collect::<Vec<_>>();
    // Whichever part it is. What stands between the parts stays, and so does an escape behind the message.
    for wrong in 0..3 {
        let bytes = |number: usize, end: &[u8]| [&[if number == wrong { 0x90 } else { 1 }], end].concat();
        let events = vec![
            (0, begin(&[2, 0xF7])), (1, begin(&bytes(0, &[]))), (2, text(TextKind::Text, "t")), (3, part(&bytes(1, &[]))),
            (3, message(0xC0, 1, 0)), (4, part(&bytes(2, &[0xF7]))), (5, part(&[0xF3, 1])), (6, begin(&[3, 0xF7])), (6, END),
        ];
        let left = vec![
            (0, begin(&[2, 0xF7])), (2, text(TextKind::Text, "t")), (3, message(0xC0, 1, 0)), (5, part(&[0xF3, 1])),
            (6, begin(&[3, 0xF7])), (6, END),
        ];
        leaves(vec![events], &gone(&[1, 3, 5]), vec![left]);
    }
    // The message before has no end. It gets one, else the escape would become its next part.
    let events = vec![(0, begin(&[1])), (1, begin(&[0x90, 0xF7])), (2, part(&[0xF3])), (2, END)];
    let changes = [left_out(1, LeftOut::StatusInSysEx), change(at(0, 2), ChangeKind::SysExClosed)];
    leaves(vec![events], &changes, vec![vec![(0, begin(&[1, 0xF7])), (2, part(&[0xF3])), (2, END)]]);
}

#[test]
fn what_stays_though_it_cannot_be_written() {
    let stays = |smf: Smf| {
        let mut same = smf.try_clone().unwrap();
        assert_eq!((same.leave_out_unwritable().unwrap(), &same), (vec![], &smf));
    };
    let mut whole = smf(Format::Other(3), vec![vec![
        (0, What::Damaged(DamageReason::TempoZero, vec![0xFF, 0x51, 3, 0, 0, 0])), (0, text(TextKind::Copyright, "é")),
        (0, What::NewLyric("{@JP}la".into())), (0, message(0x90, 60, 1)), (0, What::SysEx(vec![1])), (0, message(0xC0, 1, 0)),
        (0, What::Escape(vec![0xF7])), (5, message(0xC0, 1, 0)), (4, message(0xC0, 1, 0)), (1 << 40, END), (1 << 40, message(0xC0, 1, 0)),
    ]]);
    whole.tracks[0].after_end = track(vec![(1 << 40, What::SysEx(vec![0x90, 0xF7]))]).events;
    whole.division = Division::Unknown([0, 0]);
    whole.chunks = vec![Chunk { name: [0; 4], bytes: vec![], after_tracks: 0 }];
    let whys: Vec<_> = refusals(&whole).into_iter().map(|(_, why)| why).collect();
    for why in [
        Why::FormatUnknown, Why::DivisionUnknown, Why::Damaged(DamageReason::TempoZero), Why::CopyrightNotAscii, Why::Impossible,
        Why::NoteWithoutEnd, Why::SysExInterrupted, Why::OutOfOrder, Why::GapTooLong, Why::BehindEndOfTrack, Why::ChunkName,
    ] {
        assert!(whys.contains(&why), "{why:?}: {whys:?}");
    }
    stays(whole);
    // And a file against which nothing stands, though it is written otherwise than it is.
    let good = smf(Format::Single, vec![vec![(0, message(0xC0, 1, 0)), (3, text(TextKind::Name, "n")), (3, What::SysEx(vec![1]))]]);
    assert_eq!(write(&good).changes.len(), 3);
    stays(good);
}

#[test]
fn a_type_is_unknown_to_the_writer_if_the_reader_does_not_know_it() {
    let mut unknown = 0;
    for kind in 0..=0xFF {
        let read_as = {
            let track = [&[0, 0xFF, kind, 6, 1, 1, 1, 1, 1, 1][..], b"\0\xFF\x2F\0"].concat();
            let smf = read(&file(0, &[&track]), &ReadOptions::new(1000)).unwrap().into_standard().unwrap();
            matches!(smf.tracks[0].events[0].what, What::UnknownMeta(..))
        };
        let written = smf(Format::Single, vec![vec![(0, What::UnknownMeta(kind, vec![1; 6])), (0, END)]]).write(&WriteOptions::default());
        assert_eq!(written.is_ok(), read_as, "{kind:02X}");
        unknown += u32::from(read_as);
    }
    // 10 to 7E are 111, without 20, 21, 2F, 51, 54, 58, 59 and 60.
    assert_eq!(unknown, 103);
}

#[test]
fn empty_damaged_track_and_demanded_encoding_refusals() {
    use midi_format::{
        smf::edit::{EditError, OpenEnd},
        text::Encoding,
    };
    // Track 1 has no readable events because its very first byte is unreadable (`0xF4`), while Track 0 is clean (`timing_certain == true`).
    let bad = file(1, &[b"\0\xFF\x2F\0", b"\0\xF4\x00"]);
    let mut damaged = read(&bad, &ReadOptions::new(1000)).unwrap().into_standard().unwrap();
    assert!(damaged.timing_certain && damaged.tracks[1].events.is_empty());
    assert_eq!(refusals(&damaged), [(At::Track(1), Why::Uncertain)]);
    let _ = damaged.settle();
    assert!(damaged.write(&WriteOptions::default()).is_ok());

    // `Texts::In(Encoding::Utf8)` on a BOM-declared UTF-8 lyric with invalid byte `0xFF` refuses it (`Why::NoLetter`) rather than copying invalid UTF-8 verbatim.
    let bad_utf8 = smf(Format::Single, vec![vec![(0, What::Text(TextKind::Lyric, vec![0xEF, 0xBB, 0xBF, 0xFF])), (0, END)]]);
    assert!(matches!(
        bad_utf8.write(&WriteOptions::default().with_texts(Texts::In(Encoding::Utf8))),
        Err(WriteError::Refused(refusals)) if refusals.iter().any(|r| matches!(r.why, Why::NoLetter(_)))
    ));

    // `Texts::In(Encoding::Utf16Be)` must not leave a UTF-16LE BOM lyric verbatim.
    let utf16le = smf(Format::Single, vec![vec![(0, What::Text(TextKind::Lyric, vec![0xFF, 0xFE, b'A', 0])), (0, END)]]);
    let written = utf16le.write(&WriteOptions::default().with_texts(Texts::In(Encoding::Utf16Be))).unwrap();
    let back = read(&written.bytes, &ReadOptions::new(1000)).unwrap().into_standard().unwrap();
    assert_eq!(back.tracks[0].events[0].what, What::Text(TextKind::Lyric, vec![0xFE, 0xFF, 0, b'A']));

    // `end_open_notes` collects `EditError::SysExParted` across ALL offending tracks, not only the first.
    let mut two_parting = smf(
        Format::Together,
        vec![
            vec![(0, message(0x90, 60, 64)), (1, What::SysEx(vec![1])), (1, message(0x90, 60, 64)), (2, What::Escape(vec![0xF7])), (2, END)],
            vec![(0, message(0x90, 62, 64)), (1, What::SysEx(vec![2])), (1, message(0x90, 62, 64)), (2, What::Escape(vec![0xF7])), (2, END)],
        ],
    );
    let err = two_parting.end_open_notes(OpenEnd::AtNextStart).unwrap_err();
    assert_eq!(err, EditError::SysExParted(vec![EventPlace { track: 0, event: 2 }, EventPlace { track: 1, event: 2 }]));
}
