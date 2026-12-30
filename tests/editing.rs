//! Changing a whole file: specification 3.2. Times and changes are worked out by hand.
#![cfg(feature = "alloc")]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]

use std::num::NonZeroU16;

use midi_format::{
    message::ChannelMessage,
    music::ChannelState,
    report::Level,
    smf::{
        Chunk, DamageReason, Division, Event, Format, KeySignature, Meta, Smf, Tempo, TextKind,
        Tick, TimeSignature, Track, What,
        build::NewEnd,
        edit::{AtEdge, Difference, Edges, EditError, Inexact, OpenEnd},
        write::{At, Change, ChangeKind, EventPlace, LeftOut, Rounding, WriteOptions},
    },
    text::Encoding,
    value::{Channel, U7},
};

const END: What = What::Meta(Meta::EndOfTrack);
const KEEP: Edges = Edges {
    start: AtEdge::Cut,
    end: AtEdge::Cut,
};

fn track(events: Vec<(u64, What)>) -> Track {
    let events = events.into_iter().map(|(at, what)| {
        Event::new(Tick { at, certain: true }, 0..0, Level::Exact, what).unwrap()
    });
    let mut track = Track::default();
    track.events = events.collect();
    track
}

fn ticks(ticks: u16) -> NonZeroU16 {
    NonZeroU16::new(ticks).unwrap()
}

fn smf(format: Format, tracks: Vec<Vec<(u64, What)>>) -> Smf {
    let mut smf = Smf::new(Format::Together, Division::Quarter(ticks(96))).unwrap();
    smf.format = format;
    smf.tracks = tracks.into_iter().map(track).collect();
    smf
}

fn message(status: u8, first: u8, second: u8) -> ChannelMessage {
    ChannelMessage::from_parts(status, U7::new(first).unwrap(), U7::new(second).unwrap()).unwrap()
}

fn sent(status: u8, first: u8, second: u8) -> What {
    What::Channel(message(status, first, second))
}

fn on(key: u8) -> What {
    sent(0x90, key, 100)
}

fn off(key: u8) -> What {
    sent(0x80, key, 64)
}

fn text(kind: TextKind, text: &str) -> What {
    What::Text(kind, text.as_bytes().to_vec())
}

fn tempo(micros: u32) -> What {
    What::Meta(Meta::Tempo(Tempo::new(micros).unwrap()))
}

fn meter(numerator: u8) -> What {
    What::Meta(Meta::TimeSignature(TimeSignature {
        numerator,
        denominator_power: 2,
        clocks_in_click: 24,
        thirty_seconds: 8,
    }))
}

fn key(sharps: i8) -> What {
    What::Meta(Meta::KeySignature(KeySignature {
        sharps,
        minor: false,
    }))
}

fn port(port: u8) -> What {
    What::Meta(Meta::Port(port))
}

fn prefix(channel: u8) -> What {
    What::Meta(Meta::ChannelPrefix(Channel::new(channel).unwrap()))
}

fn place(track: usize, event: usize) -> EventPlace {
    EventPlace { track, event }
}

fn change(track: usize, event: usize, kind: ChangeKind) -> Change {
    Change {
        at: At::Event(place(track, event)),
        kind,
    }
}

fn left_out(track: usize, event: usize, why: LeftOut) -> Change {
    change(track, event, ChangeKind::LeftOut(why))
}

/// The file must hold exactly these tracks, and the writer must take it.
#[track_caller]
fn expect(found: &Smf, format: Format, tracks: Vec<Vec<(u64, What)>>) {
    let mut wanted = smf(format, tracks);
    wanted.division = found.division;
    assert_eq!(wanted.tracks.len(), found.tracks.len());
    for (number, (found, wanted)) in found.tracks.iter().zip(&wanted.tracks).enumerate() {
        let told = |track: &Track| {
            track
                .events
                .iter()
                .map(|event| format!("{} {:?}", event.tick().at, event.what))
                .collect::<Vec<_>>()
        };
        assert_eq!(told(found), told(wanted), "track {number}");
    }
    assert_eq!(found.format, format);
    if let Err(error) = found.write(&WriteOptions::default()) {
        panic!("{error:?}");
    }
}

/// The edit must fail in this way, and leave the file as it was.
#[track_caller]
fn refused<T: std::fmt::Debug>(
    smf: &mut Smf,
    edit: impl FnOnce(&mut Smf) -> Result<T, EditError>,
) -> EditError {
    let before = smf.try_clone().unwrap();
    let error = edit(smf).unwrap_err();
    assert_eq!(*smf, before);
    error
}

#[test]
fn the_first_difference() {
    let make = || {
        let mut smf = smf(
            Format::Together,
            vec![
                vec![(0, tempo(9)), (0, END)],
                vec![(0, on(60)), (5, off(60)), (5, END)],
            ],
        );
        smf.chunks = vec![Chunk {
            name: *b"XFIH",
            bytes: vec![1],
            after_tracks: 1,
        }];
        smf
    };
    let differs = |change: fn(&mut Smf)| {
        let mut other = make();
        change(&mut other);
        assert_eq!(make().same_content(&other), other.same_content(&make()));
        make().same_content(&other)
    };
    assert_eq!(differs(|_| {}), Ok(()));
    assert_eq!(
        differs(|smf| smf.tracks[1].events[0].worsen(Level::Repaired)),
        Ok(())
    );
    assert_eq!(
        differs(|smf| smf.format = Format::Patterns),
        Err(Difference::Format)
    );
    assert_eq!(
        differs(|smf| smf.division = Division::Quarter(ticks(97))),
        Err(Difference::Division)
    );
    assert_eq!(
        differs(|smf| smf.header_surplus.push(0)),
        Err(Difference::HeaderSurplus)
    );
    // The two forms of a note's end are different.
    assert_eq!(
        differs(|smf| smf.tracks[1].events[1].what = sent(0x90, 60, 0)),
        Err(Difference::Event(place(1, 1)))
    );
    assert_eq!(
        differs(|smf| drop(smf.tracks[1].events.pop())),
        Err(Difference::Event(place(1, 2)))
    );
    assert_eq!(
        differs(|smf| smf.tracks[0].after_end = track(vec![(9, END)]).events),
        Err(Difference::AfterEnd(place(0, 0)))
    );
    assert_eq!(
        differs(|smf| smf.tracks.push(Track::default())),
        Err(Difference::Track(2))
    );
    assert_eq!(
        differs(|smf| smf.chunks[0].after_tracks = 2),
        Err(Difference::Chunk(0))
    );
    assert_eq!(
        differs(|smf| smf.riff = Some(vec![])),
        Err(Difference::Riff)
    );
}

#[test]
fn nothing_is_edited_before_it_is_settled() {
    let mut file = smf(
        Format::Single,
        vec![vec![(0, on(60)), (5, off(60)), (5, END)]],
    );
    file.tracks[0].events[1].doubt_time();
    file.tracks[0].after_end = track(vec![(9, END)]).events;
    let unsettled = EditError::Unsettled(vec![At::Event(place(0, 1)), At::AfterEnd(place(0, 0))]);
    assert_eq!(refused(&mut file, Smf::to_format_1), unsettled);
    assert_eq!(refused(&mut file, Smf::leave_out_repeats), unsettled);
    assert_eq!(
        refused(&mut file, |smf| smf.move_in_key(None, 1, &[])),
        unsettled
    );
    let mut good = smf(Format::Single, vec![vec![(0, END)]]);
    let next = EditError::NextUnsettled(vec![At::Event(place(0, 1)), At::AfterEnd(place(0, 0))]);
    assert_eq!(
        refused(&mut good, |smf| smf.append(&file, Inexact::Refuse)),
        next
    );

    let mut turned = smf(
        Format::Single,
        vec![vec![(5, on(60)), (4, off(60)), (5, END)]],
    );
    assert_eq!(
        refused(&mut turned, Smf::to_format_1),
        EditError::OutOfOrder(vec![place(0, 1)])
    );
}

#[test]
fn format_0_to_1() {
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, text(TextKind::Name, "song")),
            (0, tempo(500_000)),
            (0, sent(0xC1, 5, 0)),
            (0, on(60)),
            (4, prefix(1)),
            (4, text(TextKind::Text, "for 1")),
            (4, prefix(7)),
            (4, text(TextKind::Text, "for 7")),
            (6, sent(0x91, 40, 9)),
            (8, off(60)),
            (8, sent(0x81, 40, 0)),
            (9, text(TextKind::Marker, "m")),
            (12, END),
        ]],
    );
    file.chunks = vec![Chunk {
        name: *b"XFIH",
        bytes: vec![],
        after_tracks: 1,
    }];
    // The text for channel 1 comes behind the one for 7 now, and the channel event that ended the prefix 7 before the marker is
    // in another track.
    let changes = vec![
        change(0, 7, ChangeKind::OrderChanged),
        change(0, 11, ChangeKind::BehindPrefix),
    ];
    assert_eq!(file.to_format_1(), Ok(changes));
    expect(
        &file,
        Format::Together,
        vec![
            // Channel 7 has no events, so its text stays, with its prefix.
            vec![
                (0, text(TextKind::Name, "song")),
                (0, tempo(500_000)),
                (4, prefix(7)),
                (4, text(TextKind::Text, "for 7")),
                (9, text(TextKind::Marker, "m")),
                (12, END),
            ],
            vec![(0, on(60)), (8, off(60)), (12, END)],
            vec![
                (0, sent(0xC1, 5, 0)),
                (4, prefix(1)),
                (4, text(TextKind::Text, "for 1")),
                (6, sent(0x91, 40, 9)),
                (8, sent(0x81, 40, 0)),
                (12, END),
            ],
        ],
    );
    // It stood behind all tracks, and still does.
    assert_eq!(file.chunks[0].after_tracks, 3);
    assert_eq!(file.to_format_1(), Ok(vec![]));
    let mut patterns = smf(Format::Patterns, vec![vec![(0, END)]]);
    assert_eq!(
        refused(&mut patterns, Smf::to_format_1),
        EditError::WrongFormat
    );
}

#[test]
fn one_track_split_by_port_and_channel() {
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, END)],
            vec![
                (0, on(60)),
                (3, off(60)),
                (4, port(2)),
                (4, on(60)),
                (5, off(60)),
                (5, END),
            ],
            vec![(0, text(TextKind::Name, "last")), (0, END)],
        ],
    );
    // The first track of each port says which it is, as the old one did on its way.
    let written = change(1, 2, ChangeKind::StateWritten);
    assert_eq!(file.split_by_channel(1), Ok(vec![written, written]));
    expect(
        &file,
        Format::Together,
        vec![
            vec![(0, END)],
            vec![(4, port(2)), (5, END)],
            vec![(0, port(0)), (0, on(60)), (3, off(60)), (5, END)],
            vec![(0, port(2)), (4, on(60)), (5, off(60)), (5, END)],
            vec![(0, text(TextKind::Name, "last")), (0, END)],
        ],
    );
    assert_eq!(
        refused(&mut file, |smf| smf.split_by_channel(5)),
        EditError::NoSuchTrack
    );
}

#[test]
fn format_1_to_0() {
    let mut file = smf(
        Format::Together,
        vec![
            vec![
                (0, text(TextKind::Name, "song")),
                (0, tempo(500_000)),
                (4, text(TextKind::Marker, "m")),
                (4, END),
            ],
            vec![
                (0, text(TextKind::Name, "right")),
                (0, on(60)),
                (4, off(60)),
                (4, on(62)),
                (8, off(62)),
                (9, END),
            ],
            vec![
                (0, text(TextKind::Name, "left")),
                (0, sent(0x91, 40, 9)),
                (4, sent(0x81, 40, 0)),
                (4, END),
            ],
        ],
    );
    let names = vec![
        left_out(1, 0, LeftOut::NothingToName),
        left_out(2, 0, LeftOut::NothingToName),
    ];
    assert_eq!(file.to_format_0(), Ok(names));
    // By tick, then by track, then by place.
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, text(TextKind::Name, "song")),
            (0, tempo(500_000)),
            (0, on(60)),
            (0, sent(0x91, 40, 9)),
            (4, text(TextKind::Marker, "m")),
            (4, off(60)),
            (4, on(62)),
            (4, sent(0x81, 40, 0)),
            (8, off(62)),
            (9, END),
        ]],
    );
}

#[test]
fn an_end_of_track_that_no_track_had_is_listed() {
    let make = |first: Vec<(u64, What)>| {
        smf(
            Format::Together,
            vec![first, vec![(0, text(TextKind::Name, "b")), (4, off(60))]],
        )
    };
    let mut file = make(vec![(0, on(60))]);
    let added = Change {
        at: At::Track(0),
        kind: ChangeKind::EndOfTrackAdded,
    };
    let name = left_out(1, 0, LeftOut::NothingToName);
    let changes = file.to_format_0().unwrap();
    assert_eq!(
        (
            changes.len(),
            changes.contains(&added),
            changes.contains(&name)
        ),
        (2, true, true)
    );
    assert!(changes.is_sorted_by_key(|change| change.at));
    expect(
        &file,
        Format::Single,
        vec![vec![(0, on(60)), (4, off(60)), (4, END)]],
    );
    // One end is enough.
    assert_eq!(
        make(vec![(0, on(60)), (0, END)]).to_format_0(),
        Ok(vec![name])
    );
}

#[test]
fn several_ports_do_not_fit_into_one_track() {
    let note = |first: What| vec![(0, first), (0, on(60)), (1, off(60)), (1, END)];
    let mut ports = smf(
        Format::Together,
        vec![vec![(0, END)], note(port(0)), note(port(1)), note(port(0))],
    );
    assert_eq!(
        refused(&mut ports, Smf::to_format_0),
        EditError::SeveralPorts(vec![2])
    );
    let device = |name| note(text(TextKind::Device, name));
    let mut devices = smf(Format::Together, vec![device("a"), device("b")]);
    assert_eq!(
        refused(&mut devices, Smf::to_format_0),
        EditError::SeveralPorts(vec![1])
    );

    let mut same = smf(
        Format::Together,
        vec![vec![(0, END)], note(port(1)), note(port(1))],
    );
    assert_eq!(
        same.to_format_0(),
        Ok(vec![left_out(2, 0, LeftOut::Repeated)])
    );
    expect(
        &same,
        Format::Single,
        vec![vec![
            (0, port(1)),
            (0, on(60)),
            (0, on(60)),
            (1, off(60)),
            (1, off(60)),
            (1, END),
        ]],
    );
}

#[test]
fn prefixes_and_exclusive_messages_in_one_track() {
    let words = |word| text(TextKind::Text, word);
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, prefix(1)), (2, words("a")), (2, END)],
            vec![(1, prefix(2)), (3, words("b")), (3, END)],
            vec![(4, words("c")), (4, END)],
        ],
    );
    // Text a stands behind the prefix of the second track now, and gets its own again; c gets one that it never had.
    let changes = [
        change(0, 1, ChangeKind::StateWritten),
        change(1, 1, ChangeKind::StateWritten),
        change(2, 0, ChangeKind::BehindPrefix),
    ];
    assert_eq!(file.to_format_0().unwrap(), changes);
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, prefix(1)),
            (1, prefix(2)),
            (2, prefix(1)),
            (2, words("a")),
            (3, prefix(2)),
            (3, words("b")),
            (4, words("c")),
            (4, END),
        ]],
    );

    let parts = |event: Vec<(u64, What)>| {
        smf(
            Format::Together,
            vec![
                vec![
                    (0, What::SysEx(vec![1])),
                    (4, What::Escape(vec![2, 0xF7])),
                    (4, END),
                ],
                event,
            ],
        )
    };
    let mut parted = parts(vec![(2, sent(0xC0, 1, 0)), (2, END)]);
    assert_eq!(
        refused(&mut parted, Smf::to_format_0),
        EditError::SysExParted(vec![place(1, 0)])
    );
    assert_eq!(
        parts(vec![(2, words("t")), (5, sent(0xC0, 1, 0)), (5, END)]).to_format_0(),
        Ok(vec![])
    );
}

#[test]
fn another_division() {
    let make = || {
        smf(
            Format::Single,
            vec![vec![
                (0, on(60)),
                (1, off(60)),
                (3, on(62)),
                (4, off(62)),
                (96, END),
            ]],
        )
    };
    let mut finer = make();
    assert_eq!(
        finer.set_ticks_per_quarter(ticks(480), Inexact::Refuse),
        Ok(vec![])
    );
    assert_eq!(finer.division, Division::Quarter(ticks(480)));
    expect(
        &finer,
        Format::Single,
        vec![vec![
            (0, on(60)),
            (5, off(60)),
            (15, on(62)),
            (20, off(62)),
            (480, END),
        ]],
    );
    assert_eq!(
        finer.set_ticks_per_quarter(ticks(96), Inexact::Refuse),
        Ok(vec![])
    );
    assert_eq!(finer.same_content(&make()), Ok(()));

    // To a half: 0.5 and 1.5 are rounded up to 1 and 2.
    let mut coarser = make();
    let odd = vec![place(0, 1), place(0, 2)];
    assert_eq!(
        refused(&mut coarser, |smf| smf
            .set_ticks_per_quarter(ticks(48), Inexact::Refuse)),
        EditError::NotExact(odd)
    );
    let rounded = coarser
        .set_ticks_per_quarter(ticks(48), Inexact::Round)
        .unwrap();
    // 48 / 96 of an odd number: 48 of 96 parts are missing.
    let half = ChangeKind::Rounded(Rounding {
        above: 48,
        parts: 96,
    });
    assert_eq!(rounded, [change(0, 1, half), change(0, 2, half)]);
    expect(
        &coarser,
        Format::Single,
        vec![vec![
            (0, on(60)),
            (1, off(60)),
            (2, on(62)),
            (2, off(62)),
            (48, END),
        ]],
    );

    let mut late = smf(Format::Single, vec![vec![(Tick::MAX, END)]]);
    assert_eq!(
        refused(&mut late, |smf| smf
            .set_ticks_per_quarter(ticks(97), Inexact::Round)),
        EditError::TimeTooLarge
    );
    let too_many = |smf: &mut Smf| smf.set_ticks_per_quarter(ticks(0x8000), Inexact::Round);
    assert_eq!(refused(&mut late, too_many), EditError::WrongDivision);
}

#[test]
fn files_one_after_the_other() {
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, tempo(600_000)), (0, meter(3)), (0, END)],
            vec![
                (0, text(TextKind::Name, "a")),
                (0, on(60)),
                (8, off(60)),
                (10, END),
            ],
        ],
    );
    let mut next = smf(
        Format::Together,
        vec![
            vec![
                (0, text(TextKind::Copyright, "c")),
                (0, text(TextKind::Name, "next")),
                (0, meter(6)),
                (0, END),
            ],
            vec![
                (0, text(TextKind::Name, "b")),
                (0, on(62)),
                (4, off(62)),
                (4, END),
            ],
            vec![
                (0, text(TextKind::Name, "new")),
                (2, on(64)),
                (4, off(64)),
                (6, END),
            ],
        ],
    );
    next.division = Division::Quarter(ticks(48));
    let changes = [
        // No tempo is stated: 120.
        Change {
            at: At::File,
            kind: ChangeKind::StateWritten,
        },
        change(0, 0, ChangeKind::Moved { track: 0, tick: 0 }),
        left_out(0, 1, LeftOut::NothingToName),
        left_out(1, 0, LeftOut::NothingToName),
    ];
    assert_eq!(file.append(&next, Inexact::Refuse).unwrap(), changes);
    // It begins at 10, the last end of all tracks, and its ticks count double.
    expect(
        &file,
        Format::Together,
        vec![
            vec![
                (0, text(TextKind::Copyright, "c")),
                (0, tempo(600_000)),
                (0, meter(3)),
                (10, tempo(500_000)),
                (10, meter(6)),
                (10, END),
            ],
            vec![
                (0, text(TextKind::Name, "a")),
                (0, on(60)),
                (8, off(60)),
                (10, on(62)),
                (18, off(62)),
                (18, END),
            ],
            vec![
                (0, text(TextKind::Name, "new")),
                (14, on(64)),
                (18, off(64)),
                (22, END),
            ],
        ],
    );
}

#[test]
fn files_that_do_not_go_together() {
    let make = |events| smf(Format::Single, vec![events]);
    let mut open = make(vec![(0, on(60)), (4, END)]);
    let end = make(vec![(0, END)]);
    assert_eq!(
        refused(&mut open, |smf| smf.append(&end, Inexact::Refuse)),
        EditError::OpenNotes(vec![place(0, 0)])
    );
    let mut together = smf(Format::Together, vec![vec![(0, END)]]);
    assert_eq!(
        refused(&mut together, |smf| smf.append(&end, Inexact::Refuse)),
        EditError::WrongFormat
    );

    let device = |name| {
        make(vec![
            (0, text(TextKind::Device, name)),
            (0, sent(0xC0, 1, 0)),
            (0, END),
        ])
    };
    let mut first = device("a");
    assert_eq!(
        refused(&mut first, |smf| smf.append(&device("b"), Inexact::Refuse)),
        EditError::SeveralPorts(vec![0])
    );
    let again = first.append(&device("a"), Inexact::Refuse).unwrap();
    let stated = Change {
        at: At::File,
        kind: ChangeKind::StateWritten,
    };
    assert_eq!(again, [stated, stated, left_out(0, 0, LeftOut::Repeated)]);

    // Patterns stand beside one another, each from its own tick 0.
    let pattern = |tick| {
        smf(
            Format::Patterns,
            vec![vec![(tick, sent(0xC0, 1, 0)), (tick, END)]],
        )
    };
    let mut patterns = pattern(5);
    assert_eq!(patterns.append(&pattern(7), Inexact::Refuse), Ok(vec![]));
    let program = || sent(0xC0, 1, 0);
    expect(
        &patterns,
        Format::Patterns,
        vec![
            vec![(5, program()), (5, END)],
            vec![(7, program()), (7, END)],
        ],
    );
}

/// One tick before the passage of 10 to 20, over its edges, inside, and exactly at them.
fn long() -> Smf {
    smf(
        Format::Together,
        vec![
            vec![
                (0, text(TextKind::Name, "song")),
                (0, tempo(1)),
                (0, meter(3)),
                (0, key(1)),
                (5, tempo(2)),
                (10, meter(4)),
                (12, tempo(3)),
                (20, tempo(4)),
                (30, END),
            ],
            vec![
                (0, port(1)),
                (0, program(0, 7)),
                (0, on(1)),
                (5, on(2)),
                (10, off(1)),
                (10, on(3)),
                (15, off(2)),
                (18, on(4)),
                (20, off(3)),
                (20, on(5)),
                (25, off(4)),
                (26, off(5)),
                (30, END),
            ],
        ],
    )
}

#[test]
fn a_passage() {
    let whole = long();
    let cut = whole.passage(10, 20, KEEP).unwrap();
    // Note 1 ends exactly where the passage begins, note 5 begins where it ends: both are not in it.
    let cut_there = [
        written_into(1),
        change(1, 3, ChangeKind::NoteBegunLater),
        change(1, 7, ChangeKind::NoteEnded { tick: 10 }),
    ];
    assert_eq!(cut.changes, cut_there);
    expect(
        &cut.smf,
        Format::Together,
        vec![
            vec![
                (0, text(TextKind::Name, "song")),
                (0, tempo(2)),
                (0, key(1)),
                (0, meter(4)),
                (2, tempo(3)),
                (10, END),
            ],
            vec![
                (0, port(1)),
                (0, program(0, 7)),
                (0, on(2)),
                (0, on(3)),
                (5, off(2)),
                (8, on(4)),
                (10, off(3)),
                (10, off(4)),
                (10, END),
            ],
        ],
    );
    assert_eq!(whole, long());

    let edges = Edges {
        start: AtEdge::LeaveOut,
        end: AtEdge::LeaveOut,
    };
    let left = whole.passage(10, 20, edges).unwrap();
    assert_eq!(
        left.changes,
        [
            written_into(1),
            left_out(1, 3, LeftOut::OverEdge),
            left_out(1, 7, LeftOut::OverEdge)
        ]
    );
    expect(
        &left.smf,
        Format::Together,
        vec![
            vec![
                (0, text(TextKind::Name, "song")),
                (0, tempo(2)),
                (0, key(1)),
                (0, meter(4)),
                (2, tempo(3)),
                (10, END),
            ],
            vec![
                (0, port(1)),
                (0, program(0, 7)),
                (0, on(3)),
                (10, off(3)),
                (10, END),
            ],
        ],
    );

    assert_eq!(whole.passage(10, 10, KEEP), Err(EditError::WrongRange));
}

#[test]
fn a_passage_longer_than_the_largest_time() {
    for format in [Format::Single, Format::Patterns] {
        let whole = smf(format, vec![vec![(0, on(60)), (5, off(60)), (9, END)]]);
        for (from, to) in [(0, u64::MAX), (4, u64::MAX), (0, Tick::MAX + 1)] {
            assert_eq!(
                whole.passage(from, to, KEEP),
                Err(EditError::TimeTooLarge),
                "{from} to {to}"
            );
        }
        // The largest time is the last that an End of Track can have.
        for (from, to) in [(0, Tick::MAX), (7, Tick::MAX + 7)] {
            let cut = whole.passage(from, to, KEEP).unwrap().smf;
            assert_eq!(cut.tracks[0].events.last().unwrap().tick().at, Tick::MAX);
        }
    }
}

/// A message for a channel, written into this track at the start of a passage.
fn written_into(track: usize) -> Change {
    Change {
        at: At::Track(track),
        kind: ChangeKind::StateWritten,
    }
}

fn control(number: u8, value: u8) -> What {
    sent(0xB0, number, value)
}

/// The state of channel 0 on port 0 at a tick.
fn state_at(smf: &Smf, tick: u64) -> ChannelState {
    let music = smf.music().unwrap();
    let cursor = music[0].state_at(tick).unwrap();
    cursor
        .states()
        .get(None, Channel::MIN)
        .unwrap()
        .try_clone()
        .unwrap()
}

#[test]
fn what_holds_comes_before_the_first_note() {
    // The note stands in an earlier track than the program that it sounds with.
    let whole = smf(
        Format::Together,
        vec![
            vec![(20, END)],
            vec![(1, on(60)), (20, off(60)), (20, END)],
            vec![
                (0, program(0, 5)),
                (0, control(7, 20)),
                (0, program(1, 9)),
                (20, END),
            ],
        ],
    );
    let cut = whole.passage(10, 20, KEEP).unwrap();
    let begun = change(1, 0, ChangeKind::NoteBegunLater);
    assert_eq!(
        cut.changes,
        [written_into(1), written_into(1), written_into(2), begun]
    );
    expect(
        &cut.smf,
        Format::Together,
        vec![
            vec![(10, END)],
            vec![
                (0, program(0, 5)),
                (0, control(7, 20)),
                (0, on(60)),
                (10, off(60)),
                (10, END),
            ],
            vec![(0, program(1, 9)), (10, END)],
        ],
    );
    // Each pattern has its own.
    let pattern = |number| {
        vec![
            (0, program(0, number)),
            (12, on(60)),
            (13, off(60)),
            (20, END),
        ]
    };
    let cut = smf(Format::Patterns, vec![pattern(1), pattern(2)])
        .passage(10, 20, KEEP)
        .unwrap();
    let cut_pattern = |number| {
        vec![
            (0, program(0, number)),
            (2, on(60)),
            (3, off(60)),
            (10, END),
        ]
    };
    expect(
        &cut.smf,
        Format::Patterns,
        vec![cut_pattern(1), cut_pattern(2)],
    );
    // Two devices, both on port 0: each has its own volume.
    let named = |name, value, start| {
        vec![
            (0, text(TextKind::Device, name)),
            (start, control(7, value)),
            (12, on(60)),
            (13, off(60)),
            (20, END),
        ]
    };
    let cut = smf(Format::Together, vec![named("a", 20, 0), named("b", 99, 1)])
        .passage(10, 20, KEEP)
        .unwrap();
    let cut_named = |name, value| {
        vec![
            (0, text(TextKind::Device, name)),
            (0, control(7, value)),
            (2, on(60)),
            (3, off(60)),
            (10, END),
        ]
    };
    expect(
        &cut.smf,
        Format::Together,
        vec![cut_named("a", 20), cut_named("b", 99)],
    );
    // What an exclusive message sets back at the start stays set back.
    let reset = || What::SysEx(vec![0x7E, 0x7F, 9, 1, 0xF7]);
    let whole = smf(
        Format::Together,
        vec![
            vec![(10, reset()), (20, END)],
            vec![(0, control(7, 1)), (20, END)],
        ],
    );
    let cut = whole.passage(10, 20, KEEP).unwrap();
    expect(
        &cut.smf,
        Format::Together,
        vec![
            vec![(0, control(7, 1)), (0, reset()), (10, END)],
            vec![(10, END)],
        ],
    );
}

#[test]
fn all_that_holds_on_a_channel() {
    let whole = |events: Vec<What>| {
        smf(
            Format::Single,
            vec![
                events
                    .into_iter()
                    .map(|what| (3, what))
                    .chain([(20, END)])
                    .collect(),
            ],
        )
    };
    let cut = |events| {
        let cut = whole(events).passage(10, 20, KEEP).unwrap();
        let written: Vec<_> = cut.smf.tracks[0]
            .events
            .iter()
            .filter(|event| event.what != END)
            .collect();
        assert!(written.iter().all(|event| event.tick().at == 0));
        assert_eq!(
            cut.changes
                .iter()
                .filter(|change| **change == written_into(0))
                .count(),
            written.len()
        );
        cut.smf
    };
    let set = || {
        vec![
            // A program with its bank, and a bank for the next one.
            control(0, 1),
            control(32, 2),
            program(0, 5),
            control(0, 3),
            // A registered parameter, then none; another, which stays chosen.
            control(101, 0),
            control(100, 0),
            control(6, 12),
            control(101, 127),
            control(100, 127),
            control(99, 1),
            control(98, 2),
            control(6, 3),
            control(38, 4),
            // A pair; pedals; modes; bend and pressure.
            control(1, 5),
            control(33, 6),
            control(64, 127),
            control(126, 4),
            control(124, 0),
            control(122, 0),
            sent(0xE0, 1, 70),
            sent(0xD0, 9, 0),
            sent(0xA0, 60, 7),
        ]
    };
    assert_eq!(state_at(&cut(set()), 0), state_at(&whole(set()), 9));
    // Without controller 121 its 128 keys would each need a message.
    let reset = || {
        vec![
            control(7, 100),
            control(11, 5),
            control(121, 0),
            control(1, 3),
            sent(0xA0, 60, 7),
        ]
    };
    let after = cut(reset());
    assert_eq!(state_at(&after, 0), state_at(&whole(reset()), 9));
    expect(
        &after,
        Format::Single,
        vec![
            [
                control(121, 0),
                control(1, 3),
                control(7, 100),
                sent(0xA0, 60, 7),
            ]
            .map(|what| (0, what))
            .into_iter()
            .chain([(10, END)])
            .collect(),
        ],
    );
    // How far the steps of a maker's parameter go, nobody can tell: its value is lost, and that is listed.
    let steps = whole(vec![
        control(99, 1),
        control(98, 2),
        control(6, 3),
        control(96, 0),
    ])
    .passage(10, 20, KEEP)
    .unwrap();
    assert_eq!(
        steps.changes,
        [
            written_into(0),
            written_into(0),
            left_out(0, 3, LeftOut::OverEdge)
        ]
    );
    expect(
        &steps.smf,
        Format::Single,
        vec![vec![(0, control(99, 1)), (0, control(98, 2)), (10, END)]],
    );
}

#[test]
fn what_belongs_to_a_note_over_the_edge() {
    let whole = smf(
        Format::Single,
        vec![vec![
            // 88: the low bits of the next velocity. 66: holds the notes that sound when it is pressed.
            (0, control(88, 5)),
            (0, sent(0xA0, 60, 3)),
            (0, on(60)),
            (1, sent(0xA0, 60, 9)),
            (2, control(66, 127)),
            (3, on(62)),
            (4, control(88, 7)),
            (20, off(60)),
            (20, off(62)),
            (20, END),
        ]],
    );
    let cut = whole.passage(10, 20, KEEP).unwrap();
    assert_eq!(
        cut.changes,
        [
            written_into(0),
            change(0, 2, ChangeKind::NoteBegunLater),
            change(0, 2, ChangeKind::StateWritten),
            change(0, 2, ChangeKind::StateWritten),
            change(0, 2, ChangeKind::OrderChanged),
            change(0, 5, ChangeKind::NoteBegunLater),
            // It was for a note to come, but the ones that sound already would take it.
            left_out(0, 6, LeftOut::OverEdge),
        ]
    );
    expect(
        &cut.smf,
        Format::Single,
        vec![vec![
            (0, control(66, 127)),
            (0, control(88, 5)),
            (0, on(60)),
            (0, sent(0xA0, 60, 9)),
            (0, on(62)),
            (10, off(60)),
            (10, off(62)),
            (10, END),
        ]],
    );
    // Without such a note it waits, as controller 84 does; one that a note has used is over.
    let whole = |used: Vec<(u64, What)>| {
        smf(
            Format::Single,
            vec![
                used.into_iter()
                    .chain([(12, on(60)), (13, off(60)), (20, END)])
                    .collect(),
            ],
        )
    };
    let cut = whole(vec![(0, control(84, 50)), (0, control(88, 7))])
        .passage(10, 20, KEEP)
        .unwrap();
    expect(
        &cut.smf,
        Format::Single,
        vec![vec![
            (0, control(84, 50)),
            (0, control(88, 7)),
            (2, on(60)),
            (3, off(60)),
            (10, END),
        ]],
    );
    let cut = whole(vec![
        (0, control(84, 50)),
        (0, control(88, 7)),
        (0, on(61)),
        (1, off(61)),
    ])
    .passage(10, 20, KEEP)
    .unwrap();
    assert_eq!(cut.changes, []);
    expect(
        &cut.smf,
        Format::Single,
        vec![vec![(2, on(60)), (3, off(60)), (10, END)]],
    );
}

#[test]
fn exclusive_messages_over_an_edge() {
    let whole = smf(
        Format::Single,
        vec![vec![
            (0, What::SysEx(vec![1])),
            (5, What::Escape(vec![2, 0xF7])),
            (6, What::SysEx(vec![3])),
            (7, What::Escape(vec![0xF7])),
            (8, What::SysEx(vec![4])),
            (12, What::Escape(vec![0xF7])),
            (12, END),
        ]],
    );
    let cut = whole.passage(5, 10, KEEP).unwrap();
    // The first part stands before the passage. What it set, nobody can tell.
    assert_eq!(
        cut.changes,
        [0, 1, 4].map(|event| left_out(0, event, LeftOut::OverEdge))
    );
    expect(
        &cut.smf,
        Format::Single,
        vec![vec![
            (1, What::SysEx(vec![3])),
            (2, What::Escape(vec![0xF7])),
            (5, END),
        ]],
    );
}

#[test]
fn exclusive_messages_before_the_passage() {
    // GM System On, a drum part by GS, an escape: all of them may have set something.
    let whole = smf(
        Format::Together,
        vec![
            vec![
                (0, What::SysEx(vec![0x7E, 0x7F, 9, 1, 0xF7])),
                (1, What::SysEx(vec![0x41])),
                (2, What::Escape(vec![0x10, 0xF7])),
                (9, END),
            ],
            vec![
                (3, What::Escape(vec![0xF3, 1])),
                (5, What::SysEx(vec![0x7E, 0x7F, 9, 1, 0xF7])),
                (9, END),
            ],
        ],
    );
    let cut = whole.passage(5, 9, KEEP).unwrap();
    let over = |track, event| left_out(track, event, LeftOut::OverEdge);
    assert_eq!(
        cut.changes,
        [over(0, 0), over(0, 1), over(0, 2), over(1, 0)]
    );
    assert_eq!(whole.passage(0, 9, KEEP).unwrap().changes, []);
}

#[test]
fn a_note_over_the_edge_keeps_its_program() {
    let begun = |track, event| change(track, event, ChangeKind::NoteBegunLater);
    let own = |track, event| change(track, event, ChangeKind::StateWritten);
    let single = |events: Vec<(u64, What)>| smf(Format::Single, vec![events]);
    // Three notes: each has its own, and what comes behind them the last one.
    let whole = single(vec![
        (0, program(0, 1)),
        (10, on(60)),
        (20, program(0, 2)),
        (30, on(62)),
        (50, program(0, 48)),
        (60, on(64)),
        (200, off(60)),
        (200, off(62)),
        (200, off(64)),
        (200, END),
    ]);
    let cut = whole.passage(100, 200, KEEP).unwrap();
    assert_eq!(
        cut.changes,
        [
            written_into(0),
            begun(0, 1),
            own(0, 1),
            own(0, 1),
            begun(0, 3),
            own(0, 3),
            own(0, 3),
            begun(0, 5)
        ]
    );
    expect(
        &cut.smf,
        Format::Single,
        vec![vec![
            (0, program(0, 48)),
            (0, program(0, 1)),
            (0, on(60)),
            (0, program(0, 48)),
            (0, program(0, 2)),
            (0, on(62)),
            (0, program(0, 48)),
            (0, on(64)),
            (100, off(60)),
            (100, off(62)),
            (100, off(64)),
            (100, END),
        ]],
    );
    // The bank belongs to it. One waits for the next program, and does so again behind the note.
    let whole = single(vec![
        (0, control(0, 1)),
        (0, control(32, 2)),
        (0, program(0, 5)),
        (0, on(60)),
        (1, control(0, 3)),
        (1, program(0, 5)),
        (2, control(0, 4)),
        (20, off(60)),
        (20, END),
    ]);
    let cut = whole.passage(10, 20, KEEP).unwrap();
    expect(
        &cut.smf,
        Format::Single,
        vec![vec![
            (0, control(0, 3)),
            (0, control(32, 2)),
            (0, program(0, 5)),
            (0, control(0, 4)),
            (0, control(0, 1)),
            (0, control(32, 2)),
            (0, program(0, 5)),
            (0, on(60)),
            (0, control(0, 3)),
            (0, control(32, 2)),
            (0, program(0, 5)),
            (0, control(0, 4)),
            (10, off(60)),
            (10, END),
        ]],
    );
    // Without a program or a bank of its own, nothing can take the later one back.
    for (before, behind) in [
        (words("none"), program(0, 1)),
        (program(0, 1), control(0, 1)),
    ] {
        let whole = single(vec![
            (0, before),
            (0, on(60)),
            (1, behind),
            (2, program(0, 3)),
            (20, off(60)),
            (20, END),
        ]);
        let cut = whole.passage(10, 20, KEEP).unwrap();
        let written = cut
            .changes
            .iter()
            .filter(|change| **change == written_into(0))
            .count();
        assert_eq!(
            cut.changes[written..],
            [begun(0, 1), change(0, 1, ChangeKind::OrderChanged)]
        );
    }
    // A program that comes at the edge in an earlier track holds behind the note.
    let whole = smf(
        Format::Together,
        vec![
            vec![(10, program(0, 9)), (20, END)],
            vec![(0, program(0, 1)), (0, on(60)), (20, off(60)), (20, END)],
        ],
    );
    let cut = whole.passage(10, 20, KEEP).unwrap();
    assert_eq!(
        cut.changes,
        [
            written_into(0),
            begun(1, 1),
            own(1, 1),
            own(1, 1),
            change(1, 1, ChangeKind::OrderChanged),
        ]
    );
    expect(
        &cut.smf,
        Format::Together,
        vec![
            vec![(0, program(0, 1)), (0, program(0, 9)), (10, END)],
            vec![
                (0, program(0, 1)),
                (0, on(60)),
                (0, program(0, 9)),
                (10, off(60)),
                (10, END),
            ],
        ],
    );
}

#[test]
fn notes_that_only_a_pedal_holds() {
    let hold = |value| control(64, value);
    let sostenuto = |value| control(66, value);
    // The note is on from 1 to 20, the passage begins at 100.
    let note = |others: Vec<(u64, What)>| {
        let mut events: Vec<_> = [(1, on(60)), (20, off(60))]
            .into_iter()
            .chain(others)
            .collect();
        events.sort_by_key(|event| event.0);
        events.push((300, END));
        smf(Format::Single, vec![events])
    };
    let is_listed = |whole: &Smf| {
        let start = whole.tracks[0]
            .events
            .iter()
            .position(|event| event.what == on(60))
            .unwrap();
        let cut = whole.passage(100, 300, KEEP).unwrap();
        assert!(
            !cut.smf.tracks[0]
                .events
                .iter()
                .any(|event| event.what == on(60))
        );
        cut.changes.contains(&left_out(0, start, LeftOut::OverEdge))
    };
    for held in [
        vec![(0, hold(127)), (200, hold(0))],
        vec![(19, hold(64))],
        vec![(2, sostenuto(127)), (200, sostenuto(0))],
        // The second takes it over from the first.
        vec![(2, sostenuto(127)), (30, hold(127)), (40, sostenuto(0))],
        // It ends by a mode message or exactly at the edge.
        vec![(0, hold(127)), (10, control(123, 0))],
        vec![(0, hold(127)), (15, off(60)), (30, sent(0xB1, 64, 0))],
        // Hold 2 holds like the first one, and 121 does not release it.
        vec![(0, control(69, 127)), (200, control(69, 0))],
        vec![(0, control(69, 127)), (30, control(121, 0))],
        vec![(0, control(69, 127)), (0, hold(127)), (30, hold(0))],
        vec![
            (2, sostenuto(127)),
            (30, control(69, 127)),
            (40, control(121, 0)),
        ],
    ] {
        let told = format!("{held:?}");
        assert!(is_listed(&note(held)), "{told}");
    }
    for free in [
        vec![],
        vec![(0, hold(63))],
        vec![(21, hold(127))],
        vec![(0, hold(127)), (50, hold(0)), (60, hold(127))],
        // Pressed before the note, or behind its end, it does not hold it.
        vec![(0, sostenuto(127))],
        vec![(21, sostenuto(127))],
        vec![(2, sostenuto(127)), (30, sostenuto(0))],
        vec![(0, hold(127)), (30, control(120, 0))],
        vec![(0, hold(127)), (30, control(121, 0))],
        vec![(0, control(69, 127)), (30, control(69, 0))],
        // Silent before its own end comes.
        vec![(0, hold(127)), (10, control(120, 0))],
        vec![(2, sostenuto(127)), (10, control(120, 0))],
        // It sounds up to the edge, but not in the passage.
        vec![(0, hold(127)), (100, hold(0))],
    ] {
        let told = format!("{free:?}");
        assert!(!is_listed(&note(free)), "{told}");
    }
    let at_the_edge = smf(
        Format::Single,
        vec![vec![
            (0, hold(127)),
            (1, on(60)),
            (100, off(60)),
            (300, END),
        ]],
    );
    assert!(is_listed(&at_the_edge));
}

#[test]
fn a_controller_for_a_note_that_is_not_there() {
    let over = |event| left_out(0, event, LeftOut::OverEdge);
    let single = |events: Vec<(u64, What)>| smf(Format::Single, vec![events]);
    let next = || [(150, on(62)), (160, off(62)), (200, END)];
    // 88 stands before the end of a note that is over, at the edge or before it.
    for tick in [100, 90] {
        let whole = single(
            [(0, on(60)), (tick, control(88, 33)), (100, off(60))]
                .into_iter()
                .chain(next())
                .collect(),
        );
        let cut = whole.passage(100, 200, KEEP).unwrap();
        assert_eq!(cut.changes, [over(1)], "{tick}");
        expect(
            &cut.smf,
            Format::Single,
            vec![vec![(50, on(62)), (60, off(62)), (100, END)]],
        );
    }
    // The note is left out at either edge: 84 waits for its start, 88 for its start or its end.
    let whole = single(vec![
        (0, on(60)),
        (110, control(84, 50)),
        (110, control(88, 1)),
        (110, off(60)),
        (120, control(84, 51)),
        (120, control(88, 2)),
        (120, on(61)),
        (130, control(88, 3)),
        (130, on(62)),
        (140, off(62)),
        (300, off(61)),
        (300, END),
    ]);
    let edges = Edges {
        start: AtEdge::LeaveOut,
        end: AtEdge::LeaveOut,
    };
    let cut = whole.passage(100, 200, edges).unwrap();
    // The 84 at 110 would have gone to the note at 120 too, had not another come.
    assert_eq!(cut.changes, [0, 1, 2, 4, 5, 6].map(over));
    expect(
        &cut.smf,
        Format::Single,
        vec![vec![
            (30, control(88, 3)),
            (30, on(62)),
            (40, off(62)),
            (100, END),
        ]],
    );
    // Its note begins behind the passage; the end that is written there would take it.
    let whole = single(vec![
        (0, on(60)),
        (190, control(88, 1)),
        (205, on(62)),
        (210, off(62)),
        (210, off(60)),
        (210, END),
    ]);
    let cut = whole.passage(0, 200, KEEP).unwrap();
    assert_eq!(
        cut.changes,
        [change(0, 0, ChangeKind::NoteEnded { tick: 200 }), over(1)]
    );
    // For the end of its own note it stays.
    let whole = single(vec![
        (0, on(60)),
        (190, control(88, 1)),
        (205, off(60)),
        (205, END),
    ]);
    let cut = whole.passage(0, 200, KEEP).unwrap();
    expect(
        &cut.smf,
        Format::Single,
        vec![vec![
            (0, on(60)),
            (190, control(88, 1)),
            (200, off(60)),
            (200, END),
        ]],
    );
    // The same where only the end is left out.
    let mut file = single(vec![
        (0, control(88, 1)),
        (0, off(60)),
        (1, on(60)),
        (2, off(60)),
        (2, END),
    ]);
    assert_eq!(
        file.leave_out_loose_ends(),
        Ok([0, 1]
            .map(|event| left_out(0, event, LeftOut::EndWithoutNote))
            .to_vec())
    );
}

#[test]
fn low_velocity_bits_at_the_end_of_a_passage() {
    let single = |events: Vec<(u64, What)>| smf(Format::Single, vec![events]);
    // The ends stand in the order of the old ones, so 88 is for the same.
    for ends in [
        [(200, off(62)), (200, off(60))],
        [(200, off(62)), (201, off(60))],
        [(205, off(62)), (206, off(60))],
    ] {
        let whole = single(
            [(0, on(60)), (1, on(62)), (190, control(88, 33))]
                .into_iter()
                .chain(ends)
                .chain([(300, END)])
                .collect(),
        );
        let cut = whole.passage(0, 200, KEEP).unwrap();
        assert!(
            !cut.changes
                .iter()
                .any(|change| matches!(change.kind, ChangeKind::LeftOut(_)))
        );
        expect(
            &cut.smf,
            Format::Single,
            vec![vec![
                (0, on(60)),
                (1, on(62)),
                (190, control(88, 33)),
                (200, off(62)),
                (200, off(60)),
                (200, END),
            ]],
        );
    }
    // Here another end comes first.
    let whole = smf(
        Format::Together,
        vec![
            vec![(0, on(60)), (300, off(60)), (300, END)],
            vec![
                (0, on(62)),
                (190, control(88, 33)),
                (205, off(62)),
                (300, END),
            ],
        ],
    );
    let cut = whole.passage(0, 200, KEEP).unwrap();
    let ended = |track| change(track, 0, ChangeKind::NoteEnded { tick: 200 });
    assert_eq!(
        cut.changes,
        [ended(0), ended(1), left_out(1, 1, LeftOut::OverEdge)]
    );
    // An end that is written for a mode message would take what waits for a later note, or for none.
    for behind in [vec![], vec![(300, on(64)), (301, off(64))]] {
        let first = [(0, on(60)), (190, control(88, 33)), (250, control(123, 0))];
        let cut = single(
            first
                .into_iter()
                .chain(behind)
                .chain([(400, END)])
                .collect(),
        )
        .passage(0, 200, KEEP)
        .unwrap();
        assert_eq!(cut.changes, [ended(0), left_out(0, 1, LeftOut::OverEdge)]);
    }
}

#[test]
fn a_controller_at_the_edge_that_a_begun_note_would_take() {
    for controller in [84, 88] {
        let whole = |first: Vec<(u64, What)>| {
            smf(
                Format::Together,
                vec![
                    first.into_iter().chain([(20, END)]).collect(),
                    vec![
                        (0, on(60)),
                        (10, on(62)),
                        (20, off(60)),
                        (20, off(62)),
                        (20, END),
                    ],
                ],
            )
        };
        let cut = whole(vec![(10, control(controller, 33))])
            .passage(10, 20, KEEP)
            .unwrap();
        assert_eq!(
            cut.changes,
            [
                left_out(0, 0, LeftOut::OverEdge),
                change(1, 0, ChangeKind::NoteBegunLater)
            ]
        );
        expect(
            &cut.smf,
            Format::Together,
            vec![
                vec![(10, END)],
                vec![
                    (0, on(60)),
                    (0, on(62)),
                    (10, off(60)),
                    (10, off(62)),
                    (10, END),
                ],
            ],
        );
        // Its note stands before the one that is cut: it stays with it.
        let cut = whole(vec![
            (10, control(controller, 33)),
            (10, on(64)),
            (11, off(64)),
        ])
        .passage(10, 20, KEEP)
        .unwrap();
        assert_eq!(
            cut.changes,
            [
                change(1, 0, ChangeKind::NoteBegunLater),
                change(1, 0, ChangeKind::OrderChanged)
            ]
        );
    }
}

#[test]
fn devices_share_no_order() {
    let device = |name: &[u8]| (0, What::Text(TextKind::Device, name.to_vec()));
    let whole = |name| {
        smf(
            Format::Together,
            vec![
                vec![
                    device(b"a"),
                    (10, program(0, 1)),
                    (10, What::SysEx(vec![1, 0xF7])),
                    (20, END),
                ],
                vec![device(name), (0, on(60)), (20, off(60)), (20, END)],
            ],
        )
    };
    let begun = change(1, 1, ChangeKind::NoteBegunLater);
    assert_eq!(whole(b"b").passage(10, 20, KEEP).unwrap().changes, [begun]);
    assert_eq!(
        whole(b"a").passage(10, 20, KEEP).unwrap().changes,
        [begun, change(1, 1, ChangeKind::OrderChanged)]
    );
    // An exclusive message alone reaches its port too.
    for (port_there, listed) in [(0, true), (1, false)] {
        let whole = smf(
            Format::Together,
            vec![
                vec![
                    (0, port(port_there)),
                    (10, What::SysEx(vec![1, 0xF7])),
                    (20, END),
                ],
                vec![(0, on(60)), (20, off(60)), (20, END)],
            ],
        );
        let cut = whole.passage(10, 20, KEEP).unwrap();
        assert_eq!(
            cut.changes
                .contains(&change(1, 0, ChangeKind::OrderChanged)),
            listed
        );
    }
}

#[test]
fn patterns_share_no_time() {
    let note = || vec![(0, on(60)), (10, program(0, 1)), (20, off(60)), (20, END)];
    let cut = smf(Format::Patterns, vec![note(), note()])
        .passage(10, 20, KEEP)
        .unwrap();
    assert_eq!(
        cut.changes,
        [
            change(0, 0, ChangeKind::NoteBegunLater),
            change(1, 0, ChangeKind::NoteBegunLater)
        ]
    );
}

#[test]
fn pressure_that_was_set_back_at_the_edge() {
    let whole = |first| {
        smf(
            Format::Together,
            vec![
                vec![(10, first), (20, END)],
                vec![
                    (0, on(60)),
                    (1, sent(0xA0, 60, 9)),
                    (20, off(60)),
                    (20, END),
                ],
            ],
        )
    };
    let cut = whole(control(121, 0)).passage(10, 20, KEEP).unwrap();
    assert_eq!(
        cut.changes,
        [
            change(1, 0, ChangeKind::NoteBegunLater),
            change(1, 0, ChangeKind::OrderChanged)
        ]
    );
    expect(
        &cut.smf,
        Format::Together,
        vec![
            vec![(0, control(121, 0)), (10, END)],
            vec![(0, on(60)), (10, off(60)), (10, END)],
        ],
    );
    // Another value in its place holds.
    let cut = whole(sent(0xA0, 60, 5)).passage(10, 20, KEEP).unwrap();
    expect(
        &cut.smf,
        Format::Together,
        vec![
            vec![(0, sent(0xA0, 60, 5)), (10, END)],
            vec![
                (0, on(60)),
                (0, sent(0xA0, 60, 5)),
                (10, off(60)),
                (10, END),
            ],
        ],
    );
}

#[test]
fn moving_in_time() {
    let make = || {
        smf(
            Format::Together,
            vec![
                vec![(0, tempo(1)), (4, tempo(2)), (4, END)],
                vec![
                    (0, text(TextKind::Name, "n")),
                    (0, sent(0xC0, 1, 0)),
                    (3, on(60)),
                    (5, off(60)),
                    (5, END),
                ],
            ],
        )
    };
    let mut later = make();
    assert_eq!(later.move_in_time(None, 10), Ok(vec![]));
    let name = || text(TextKind::Name, "n");
    expect(
        &later,
        Format::Together,
        vec![
            vec![(0, tempo(1)), (14, tempo(2)), (14, END)],
            vec![
                (0, name()),
                (10, sent(0xC0, 1, 0)),
                (13, on(60)),
                (15, off(60)),
                (15, END),
            ],
        ],
    );
    let mut earlier = make();
    assert_eq!(
        earlier.move_in_time(Some(1), -3),
        Ok(vec![change(1, 1, ChangeKind::HeldAtStart)])
    );
    expect(
        &earlier,
        Format::Together,
        vec![
            vec![(0, tempo(1)), (4, tempo(2)), (4, END)],
            vec![
                (0, name()),
                (0, sent(0xC0, 1, 0)),
                (0, on(60)),
                (2, off(60)),
                (2, END),
            ],
        ],
    );
    assert_eq!(
        refused(&mut earlier, |smf| smf.move_in_time(None, -1)),
        EditError::DoNotFit(vec![place(1, 2)])
    );
    assert_eq!(
        refused(&mut earlier, |smf| smf.move_in_time(None, i64::MAX)),
        EditError::TimeTooLarge
    );
    assert_eq!(
        refused(&mut earlier, |smf| smf.move_in_time(None, i64::MIN)),
        EditError::DoNotFit(vec![place(1, 2)])
    );
    assert_eq!(
        refused(&mut earlier, |smf| smf.move_in_time(Some(2), 1)),
        EditError::NoSuchTrack
    );
}

#[test]
fn events_that_meet_at_the_start_can_change_their_order() {
    let turned = |track, event| change(track, event, ChangeKind::OrderChanged);
    let held = |track, event| change(track, event, ChangeKind::HeldAtStart);
    // The first track at tick 96, the second at 48: at tick 0 the first is played first.
    let moved = |format, first: What, second: Vec<What>| {
        let second = second.into_iter().map(|what| {
            (
                if matches!(what, What::Meta(Meta::Port(_))) {
                    0
                } else {
                    48
                },
                what,
            )
        });
        let mut file = smf(
            format,
            vec![
                vec![(96, first), (200, END)],
                second.chain([(200, END)]).collect(),
            ],
        );
        file.move_in_time(None, -96).unwrap()
    };
    let reset = || What::SysEx(vec![0x7E, 0x7F, 9, 1, 0xF7]);
    let song = || What::Escape(vec![0xF3, 1]);
    let together = Format::Together;
    assert_eq!(
        moved(together, program(0, 1), vec![program(0, 5)]),
        [turned(0, 0), held(1, 0)]
    );
    assert_eq!(
        moved(together, program(0, 1), vec![reset()]),
        [turned(0, 0), held(1, 0)]
    );
    assert_eq!(
        moved(together, song(), vec![program(0, 5)]),
        [turned(0, 0), held(1, 0)]
    );
    assert_eq!(
        moved(together, tempo(1), vec![tempo(2)]),
        [turned(0, 0), held(1, 0)]
    );
    assert_eq!(
        moved(together, meter(3), vec![meter(4)]),
        [turned(0, 0), held(1, 0)]
    );
    assert_eq!(
        moved(together, key(1), vec![key(2)]),
        [turned(0, 0), held(1, 0)]
    );
    assert_eq!(
        moved(together, words("a"), vec![words("b")]),
        [turned(0, 0), held(1, 0)]
    );
    // Another channel, another port, another kind, or two patterns: neither changes what the other does.
    assert_eq!(
        moved(together, program(0, 1), vec![program(1, 5)]),
        [held(1, 0)]
    );
    assert_eq!(
        moved(together, program(0, 1), vec![port(1), program(0, 5)]),
        [held(1, 1)]
    );
    assert_eq!(moved(together, tempo(1), vec![program(0, 5)]), [held(1, 0)]);
    assert_eq!(
        moved(Format::Patterns, program(0, 1), vec![program(0, 5)]),
        [held(1, 0)]
    );

    // A program before a note, which had it: the note is played first now.
    let mut file = smf(
        together,
        vec![
            vec![(96, on(60)), (100, off(60)), (100, END)],
            vec![(48, program(0, 5)), (100, END)],
        ],
    );
    assert_eq!(
        file.move_in_time(None, -96),
        Ok(vec![turned(0, 0), held(1, 0)])
    );
    // With one that is at tick 0 already, and both lists for one event, sorted.
    let mut file = smf(
        together,
        vec![
            vec![(30, program(0, 1)), (60, END)],
            vec![(0, program(0, 5)), (60, END)],
        ],
    );
    let both = file.move_in_time(None, -40).unwrap();
    assert_eq!(
        both.iter()
            .filter(|change| change.kind == ChangeKind::OrderChanged)
            .collect::<Vec<_>>(),
        [&turned(0, 0)]
    );
    assert!(
        both.contains(&held(0, 0))
            && both.contains(&held(1, 0))
            && both.len() == 3
            && both.is_sorted_by_key(|change| change.at)
    );
    // The order of the tracks was the order before, at different ticks and at the same one.
    for second in [96, 97] {
        let mut file = smf(
            together,
            vec![
                vec![(96, program(0, 1)), (200, END)],
                vec![(second, program(0, 5)), (200, END)],
            ],
        );
        assert!(
            file.move_in_time(None, -100)
                .unwrap()
                .iter()
                .all(|change| change.kind == ChangeKind::HeldAtStart)
        );
    }
}

#[test]
fn events_that_rounding_brings_together_can_change_their_order() {
    let half = ChangeKind::Rounded(Rounding {
        above: 48,
        parts: 96,
    });
    // 3 and 4 of 96 ticks are both 2 of 48.
    let make = |format, second| {
        smf(
            format,
            vec![
                vec![(4, program(0, 1)), (96, END)],
                vec![(3, second), (96, END)],
            ],
        )
    };
    let coarser = |mut smf: Smf| {
        smf.set_ticks_per_quarter(ticks(48), Inexact::Round)
            .unwrap()
    };
    let turned = change(0, 0, ChangeKind::OrderChanged);
    assert_eq!(
        coarser(make(Format::Together, program(0, 5))),
        [turned, change(1, 0, half)]
    );
    assert_eq!(
        coarser(make(Format::Together, program(1, 5))),
        [change(1, 0, half)]
    );
    assert_eq!(
        coarser(make(Format::Patterns, program(0, 5))),
        [change(1, 0, half)]
    );

    // The same where a file is added, once for each event.
    let next = || {
        let mut next = make(Format::Together, program(0, 5));
        next.tracks[0]
            .events
            .splice(0..0, track(vec![(0, tempo(1)), (0, meter(4))]).events);
        next
    };
    let mut file = smf(Format::Together, vec![vec![(0, END)], vec![(0, END)]]);
    file.division = Division::Quarter(ticks(48));
    assert_eq!(
        file.append(&next(), Inexact::Round).unwrap(),
        [change(0, 2, ChangeKind::OrderChanged), change(1, 0, half)]
    );
}

#[test]
fn devices_and_ports_of_tracks_that_send_nothing() {
    let device = |name| (0, text(TextKind::Device, name));
    let silent = |start: Vec<(u64, What)>| start.into_iter().chain([(4, END)]).collect::<Vec<_>>();
    let sounding = |start: Vec<(u64, What)>| {
        start
            .into_iter()
            .chain([(0, on(60)), (4, off(60)), (4, END)])
            .collect::<Vec<_>>()
    };
    // The track is at device B when it ends, so the notes for A cannot come behind it; nor can those that change to B.
    let two = || silent(vec![device("A"), (1, text(TextKind::Device, "B"))]);
    for (first, next) in [
        (two(), sounding(vec![device("A")])),
        (
            silent(vec![device("A")]),
            sounding(vec![device("A"), device("B")]),
        ),
    ] {
        let mut file = smf(Format::Single, vec![first]);
        let next = smf(Format::Single, vec![next]);
        assert_eq!(
            refused(&mut file, |file| append(file, &next)),
            EditError::SeveralPorts(vec![0])
        );
    }
    // A name for which nothing is played goes, and is no repetition of another one.
    for (name, why) in [("A", LeftOut::Repeated), ("B", LeftOut::NothingToName)] {
        let mut file = smf(Format::Single, vec![silent(vec![device("A")])]);
        let next = smf(Format::Single, vec![silent(vec![device(name)])]);
        assert_eq!(
            append(&mut file, &next),
            Ok(vec![STATED, STATED, left_out(0, 0, why)])
        );
    }

    // In one track the first name and the first port stay, though nothing is sent.
    let mut file = smf(
        Format::Together,
        vec![
            silent(vec![device("A"), (0, port(1))]),
            silent(vec![device("A"), (0, port(2))]),
            silent(vec![device("B"), (0, port(1))]),
        ],
    );
    assert_eq!(
        file.to_format_0(),
        Ok(vec![
            left_out(1, 0, LeftOut::Repeated),
            left_out(1, 1, LeftOut::NothingToName),
            left_out(2, 0, LeftOut::NothingToName),
            left_out(2, 1, LeftOut::Repeated),
        ])
    );
    expect(
        &file,
        Format::Single,
        vec![silent(vec![device("A"), (0, port(1))])],
    );
}

#[test]
fn a_damaged_prefix_ends_the_one_before_it() {
    let cut = |damaged: What| {
        let whole = smf(
            Format::Single,
            vec![vec![
                (0, prefix(4)),
                (1, damaged),
                (6, words("t")),
                (9, END),
            ]],
        );
        let cut = whole.passage(5, 9, KEEP).unwrap();
        cut.smf.tracks[0]
            .events
            .iter()
            .map(|event| (event.tick().at, event.what.try_clone().unwrap()))
            .collect::<Vec<_>>()
    };
    let damaged = |reason, bytes: &[u8]| What::Damaged(reason, bytes.to_vec());
    for (reason, bytes) in [
        (DamageReason::DataByteAbove127, &[0x90, 60, 0x80][..]),
        (DamageReason::ChannelPrefix, &[0xFF, 0x20, 1, 16]),
        (DamageReason::MetaTooShort, &[0xFF, 0x20, 0]),
    ] {
        assert_eq!(
            cut(damaged(reason, bytes)),
            [(1, words("t")), (4, END)],
            "{reason:?}"
        );
    }
    // Another meta event that is damaged leaves it.
    assert_eq!(
        cut(damaged(DamageReason::MetaTooShort, &[0xFF, 0x59, 0])),
        [(0, prefix(4)), (1, words("t")), (4, END)]
    );
}

#[test]
fn moving_in_key() {
    let drums = Channel::new(9).unwrap();
    let make = || {
        smf(
            Format::Single,
            vec![vec![
                (0, key(2)),
                (0, on(120)),
                (0, sent(0x99, 126, 9)),
                (1, sent(0xA0, 120, 5)),
                (1, sent(0xB0, 7, 7)),
                (2, off(120)),
                (2, sent(0x89, 126, 0)),
                (2, END),
            ]],
        )
    };
    let mut file = make();
    assert_eq!(
        file.move_in_key(None, 7, &[drums]),
        Ok(vec![change(0, 0, ChangeKind::KeySignatureKept)])
    );
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, key(2)),
            (0, on(127)),
            (0, sent(0x99, 126, 9)),
            (1, sent(0xA0, 127, 5)),
            (1, sent(0xB0, 7, 7)),
            (2, off(127)),
            (2, sent(0x89, 126, 0)),
            (2, END),
        ]],
    );
    let outside = EditError::DoNotFit(vec![place(0, 1), place(0, 3), place(0, 5)]);
    assert_eq!(
        refused(&mut file, |smf| smf.move_in_key(None, 1, &[drums])),
        outside
    );
    // By 0 keys nothing moves, so there is nothing to tell.
    assert_eq!(make().move_in_key(None, 0, &[]), Ok(vec![]));
    file.move_in_key(Some(0), -7, &[drums]).unwrap();
    assert_eq!(file.same_content(&make()), Ok(()));
}

#[test]
fn loose_ends_and_empty_tracks() {
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, END)],
            vec![
                (0, off(60)),
                (1, on(60)),
                (2, off(60)),
                (3, off(60)),
                (3, END),
            ],
            vec![(3, END)],
            vec![(9, END)],
            vec![(0, sent(0xC0, 1, 0)), (0, END)],
        ],
    );
    file.chunks = vec![Chunk {
        name: *b"XFIH",
        bytes: vec![],
        after_tracks: 3,
    }];
    let loose = vec![
        left_out(1, 0, LeftOut::EndWithoutNote),
        left_out(1, 3, LeftOut::EndWithoutNote),
    ];
    assert_eq!(file.leave_out_loose_ends(), Ok(loose));
    let empty = Change {
        at: At::Track(2),
        kind: ChangeKind::LeftOut(LeftOut::EmptyTrack),
    };
    // The end of track 3 is the end of the whole.
    assert_eq!(file.leave_out_empty_tracks(), Ok(vec![empty]));
    expect(
        &file,
        Format::Together,
        vec![
            vec![(0, END)],
            vec![(1, on(60)), (2, off(60)), (3, END)],
            vec![(9, END)],
            vec![(0, sent(0xC0, 1, 0)), (0, END)],
        ],
    );
    assert_eq!(file.chunks[0].after_tracks, 2);
    let mut patterns = smf(Format::Patterns, vec![vec![(0, END)], vec![(0, END)]]);
    assert_eq!(
        refused(&mut patterns, Smf::leave_out_empty_tracks),
        EditError::WrongFormat
    );
}

#[test]
fn repeated_settings() {
    let volume = |value| sent(0xB0, 7, value);
    // 3/4 at 96 ticks: a bar has 288.
    let mut file = smf(
        Format::Together,
        vec![
            vec![
                (0, tempo(5)),
                (0, meter(3)),
                (7, tempo(5)),
                (100, meter(3)),
                (388, meter(3)),
                (388, END),
            ],
            vec![
                (0, volume(9)),
                (1, volume(9)),
                (2, volume(8)),
                (3, volume(9)),
                (4, sent(0xB1, 7, 9)),
                (5, sent(0xE0, 0, 64)),
                (6, sent(0xE0, 0, 64)),
                (7, sent(0xB0, 6, 1)),
                (8, sent(0xB0, 6, 1)),
                (9, What::SysEx(vec![0xF7])),
                (10, volume(9)),
                (11, sent(0xB0, 121, 0)),
                (12, volume(9)),
                (13, volume(9)),
                (13, END),
            ],
            // It sounds together with the track before.
            vec![(14, volume(9)), (14, END)],
        ],
    );
    let repeated = [(0, 2), (0, 4), (1, 1), (1, 6), (1, 13), (2, 0)]
        .map(|(track, event)| left_out(track, event, LeftOut::Repeated));
    assert_eq!(file.leave_out_repeats().unwrap(), repeated);
    assert_eq!(file.leave_out_repeats(), Ok(vec![]));
}

#[test]
fn ending_open_notes() {
    let make = || {
        smf(
            Format::Single,
            vec![vec![(0, on(60)), (4, on(60)), (6, on(62)), (10, END)]],
        )
    };
    let ended = |ticks: [u64; 3]| {
        vec![0, 1, 2]
            .into_iter()
            .map(|event| change(0, event, ChangeKind::NoteEnded { tick: ticks[event] }))
            .collect::<Vec<_>>()
    };
    let end = |key| sent(0x90, key, 0);
    let mut file = make();
    assert_eq!(
        file.end_open_notes(OpenEnd::AtNextStart),
        Ok(ended([4, 10, 10]))
    );
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, on(60)),
            (4, end(60)),
            (4, on(60)),
            (6, on(62)),
            (10, end(60)),
            (10, end(62)),
            (10, END),
        ]],
    );
    let mut file = make();
    assert_eq!(
        file.end_open_notes(OpenEnd::After(5)),
        Ok(ended([5, 9, 11]))
    );
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, on(60)),
            (4, on(60)),
            (5, end(60)),
            (6, on(62)),
            (9, end(60)),
            (11, end(62)),
            (11, END),
        ]],
    );
    assert_eq!(
        make().end_open_notes(OpenEnd::AtEndOfTrack),
        Ok(ended([10, 10, 10]))
    );
    assert_eq!(
        refused(&mut make(), |smf| smf
            .end_open_notes(OpenEnd::After(u64::MAX))),
        EditError::TimeTooLarge
    );
}

#[test]
fn an_end_goes_to_the_port_of_its_note() {
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, port(1)),
            (0, on(60)),
            (4, port(2)),
            (4, on(62)),
            (8, off(62)),
            (9, END),
        ]],
    );
    let changes = [
        change(0, 1, ChangeKind::StateWritten),
        change(0, 1, ChangeKind::NoteEnded { tick: 9 }),
    ];
    assert_eq!(file.end_open_notes(OpenEnd::AtEndOfTrack).unwrap(), changes);
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, port(1)),
            (0, on(60)),
            (4, port(2)),
            (4, on(62)),
            (8, off(62)),
            (9, port(1)),
            (9, sent(0x90, 60, 0)),
            (9, port(2)),
            (9, END),
        ]],
    );

    // The first note is ended by a mode message. It keeps its end there, though the second gets one of its own.
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, on(60)),
            (3, sent(0xB0, 123, 0)),
            (5, on(60)),
            (9, END),
        ]],
    );
    let changes = [
        change(0, 0, ChangeKind::NoteEnded { tick: 3 }),
        change(0, 2, ChangeKind::NoteEnded { tick: 9 }),
    ];
    assert_eq!(file.end_open_notes(OpenEnd::AtEndOfTrack).unwrap(), changes);
    let end = || sent(0x90, 60, 0);
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, on(60)),
            (3, end()),
            (3, sent(0xB0, 123, 0)),
            (5, on(60)),
            (9, end()),
            (9, END),
        ]],
    );
}

fn program(channel: u8, program: u8) -> What {
    sent(0xC0 | channel, program, 0)
}

fn words(words: &str) -> What {
    text(TextKind::Text, words)
}

/// One of the states that the standard sets for a file that says nothing.
const STATED: Change = Change {
    at: At::File,
    kind: ChangeKind::StateWritten,
};

fn append(one: &mut Smf, next: &Smf) -> Result<Vec<Change>, EditError> {
    one.append(next, Inexact::Refuse)
}

#[test]
fn a_doubtful_file_makes_no_certain_one() {
    let mut next = smf(Format::Single, vec![vec![(0, END)]]);
    next.timing_certain = false;
    let mut file = smf(Format::Single, vec![vec![(0, END)]]);
    assert_eq!(
        refused(&mut file, |file| append(file, &next)),
        EditError::NextUnsettled(vec![At::File])
    );
    let _ = next.settle();
    append(&mut file, &next).unwrap();
}

#[test]
fn an_end_of_track_behind_the_largest_time() {
    let long = |end| smf(Format::Single, vec![vec![(end, END)]]);
    // Only the end of the next file is too late: it states tempo and meter itself, so nothing else is written.
    let next = |end| {
        smf(
            Format::Single,
            vec![vec![(0, tempo(1)), (0, meter(4)), (end, END)]],
        )
    };
    for (first, second) in [(Tick::MAX, 1), (1, Tick::MAX), (Tick::MAX, Tick::MAX)] {
        assert_eq!(
            refused(&mut long(first), |file| append(file, &next(second))),
            EditError::TimeTooLarge
        );
    }
    for (first, second) in [(Tick::MAX, 0), (1, Tick::MAX - 1)] {
        let mut file = long(first);
        append(&mut file, &next(second)).unwrap();
        assert_eq!(file.tracks[0].events.last().unwrap().tick().at, Tick::MAX);
    }
    // The same if the times are converted to twice as many ticks.
    let mut half = next(Tick::MAX / 2);
    half.division = Division::Quarter(ticks(48));
    assert_eq!(
        refused(&mut long(2), |file| append(file, &half)),
        EditError::TimeTooLarge
    );
}

#[test]
fn notes_keep_their_ends_where_files_meet() {
    // The start behind the mode message closes the note before it.
    let mut file = smf(
        Format::Single,
        vec![vec![(0, on(60)), (5, sent(0xB0, 123, 0)), (5, END)]],
    );
    let next = smf(
        Format::Single,
        vec![vec![(0, on(60)), (3, off(60)), (3, END)]],
    );
    assert_eq!(append(&mut file, &next), Ok(vec![STATED, STATED]));
    let music = file.music().unwrap();
    let spans: Vec<_> = music[0]
        .notes()
        .all()
        .iter()
        .map(|note| (note.start.at, note.end.unwrap().tick.at))
        .collect();
    assert_eq!(spans, [(0, 5), (5, 8)]);

    // An end without a start would end it later.
    let mut file = smf(
        Format::Single,
        vec![vec![(0, on(60)), (5, sent(0xB0, 123, 0)), (5, END)]],
    );
    let loose = smf(Format::Single, vec![vec![(3, off(60)), (3, END)]]);
    assert_eq!(
        refused(&mut file, |file| append(file, &loose)),
        EditError::NotesWouldChange(vec![place(0, 0)])
    );

    // Its end stands in the other track; the next note in its own track would take the first end that comes there.
    let mut file = smf(
        Format::Together,
        vec![vec![(0, on(60)), (5, END)], vec![(5, off(60)), (5, END)]],
    );
    let next = smf(
        Format::Together,
        vec![vec![(0, on(60)), (3, off(60)), (3, END)]],
    );
    assert_eq!(
        refused(&mut file, |file| append(file, &next)),
        EditError::NotesWouldChange(vec![place(0, 0)])
    );
    // With an end of its own it can be done.
    let changes = file
        .end_notes(&[NewEnd {
            start: place(0, 0),
            tick: 5,
            release: None,
        }])
        .unwrap();
    assert_eq!(
        changes,
        [
            change(0, 0, ChangeKind::NoteEnded { tick: 5 }),
            left_out(1, 0, LeftOut::EndWithoutNote)
        ]
    );
    assert_eq!(append(&mut file, &next), Ok(vec![STATED, STATED]));
    expect(
        &file,
        Format::Together,
        vec![
            vec![
                (0, on(60)),
                (5, sent(0x90, 60, 0)),
                (5, tempo(500_000)),
                (5, meter(4)),
                (5, on(60)),
                (8, off(60)),
                (8, END),
            ],
            vec![(5, END)],
        ],
    );
}

#[test]
fn an_end_takes_no_fine_velocity_of_the_next_file() {
    // Controller 88 is for the next note message on its channel, start or end.
    let fine = || sent(0xB0, 88, 5);
    let make = || {
        smf(
            Format::Together,
            vec![vec![(5, END)], vec![(0, on(60)), (5, off(60)), (5, END)]],
        )
    };
    let waiting = smf(
        Format::Together,
        vec![
            vec![(0, fine()), (0, END)],
            vec![(0, on(62)), (3, off(62)), (3, END)],
        ],
    );
    assert_eq!(
        refused(&mut make(), |file| append(file, &waiting)),
        EditError::OrderWouldChange(vec![place(1, 1)])
    );
    // The same with an end that ends no note.
    let mut loose = smf(
        Format::Together,
        vec![vec![(5, END)], vec![(5, off(61)), (5, END)]],
    );
    assert_eq!(
        refused(&mut loose, |file| append(file, &waiting)),
        EditError::OrderWouldChange(vec![place(1, 0)])
    );
    // On another channel it is not in the way, nor where its own note comes first.
    let other = smf(
        Format::Together,
        vec![vec![(0, sent(0xB1, 88, 5)), (0, END)], vec![(0, END)]],
    );
    assert!(append(&mut make(), &other).is_ok());
    let used = smf(
        Format::Together,
        vec![
            vec![(0, fine()), (0, on(62)), (3, off(62)), (3, END)],
            vec![(0, END)],
        ],
    );
    let mut file = make();
    assert!(append(&mut file, &used).is_ok());
    let music = file.music().unwrap();
    let low: Vec<_> = music[0]
        .notes()
        .all()
        .iter()
        .map(|note| {
            (
                note.key.unwrap().get(),
                note.velocity.unwrap().low.map(U7::get),
            )
        })
        .collect();
    assert_eq!(low, [(60, None), (62, Some(5))]);
}

#[test]
fn the_earliest_choice_of_the_port_stays() {
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, END)],
            vec![(50, port(3)), (50, on(50)), (60, off(50)), (60, END)],
            vec![(0, port(3)), (0, on(40)), (99, off(40)), (99, END)],
        ],
    );
    assert_eq!(
        file.to_format_0(),
        Ok(vec![left_out(1, 0, LeftOut::Repeated)])
    );
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, port(3)),
            (0, on(40)),
            (50, on(50)),
            (60, off(50)),
            (99, off(40)),
            (99, END),
        ]],
    );
}

#[test]
fn each_file_keeps_its_ports() {
    let mut file = smf(Format::Single, vec![vec![(0, port(3)), (9, END)]]);
    let next = smf(
        Format::Single,
        vec![vec![(0, on(60)), (5, off(60)), (5, END)]],
    );
    // The next track plays on port 0, since it chooses none.
    assert_eq!(
        append(&mut file, &next),
        Ok(vec![STATED, STATED, change(0, 0, ChangeKind::StateWritten)])
    );
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, port(3)),
            (9, tempo(500_000)),
            (9, meter(4)),
            (9, port(0)),
            (9, on(60)),
            (14, off(60)),
            (14, END),
        ]],
    );
}

#[test]
fn moving_keeps_events_on_their_ports() {
    let both = |tick| {
        vec![
            (0, port(0)),
            (tick, program(0, 1)),
            (tick, port(1)),
            (tick, program(0, 2)),
            (9 + tick, END),
        ]
    };
    let make = || smf(Format::Single, vec![both(0)]);
    let mut file = make();
    assert_eq!(file.move_in_time(None, 0), Ok(vec![]));
    assert_eq!(file, make());
    assert_eq!(file.move_in_time(None, 5), Ok(vec![]));
    expect(&file, Format::Single, vec![both(5)]);
    assert_eq!(file.move_in_time(None, -5), Ok(vec![]));
    expect(&file, Format::Single, vec![both(0)]);

    // The name stays, and so does the channel that it is for.
    let name = || text(TextKind::Name, "n");
    let mut file = smf(
        Format::Single,
        vec![vec![(0, prefix(4)), (0, name()), (0, words("t")), (0, END)]],
    );
    assert_eq!(
        file.move_in_time(None, 5),
        Ok(vec![change(0, 1, ChangeKind::StateWritten)])
    );
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, prefix(4)),
            (0, name()),
            (5, prefix(4)),
            (5, words("t")),
            (5, END),
        ]],
    );
}

#[test]
fn what_belongs_to_the_start_goes_there() {
    let name = || text(TextKind::Name, "n");
    let mut file = smf(Format::Together, vec![vec![(100, END)]]);
    let next = smf(
        Format::Together,
        vec![
            vec![(0, END)],
            vec![(0, program(0, 1)), (50, name()), (50, END)],
        ],
    );
    assert_eq!(
        append(&mut file, &next),
        Ok(vec![
            STATED,
            STATED,
            change(1, 1, ChangeKind::Moved { track: 1, tick: 0 })
        ])
    );
    expect(
        &file,
        Format::Together,
        vec![
            vec![(100, tempo(500_000)), (100, meter(4)), (100, END)],
            vec![(0, name()), (100, program(0, 1)), (150, END)],
        ],
    );

    let copyright = |letter| text(TextKind::Copyright, letter);
    let pattern = |letter| {
        smf(
            Format::Patterns,
            vec![vec![(0, copyright(letter)), (0, name()), (4, END)]],
        )
    };
    let mut file = pattern("a");
    assert_eq!(
        append(&mut file, &pattern("b")),
        Ok(vec![change(0, 0, ChangeKind::Moved { track: 0, tick: 0 })])
    );
    expect(
        &file,
        Format::Patterns,
        vec![
            vec![
                (0, copyright("a")),
                (0, copyright("b")),
                (0, name()),
                (4, END),
            ],
            vec![(0, name()), (4, END)],
        ],
    );
}

#[test]
fn texts_keep_their_channels() {
    let behind = |event| change(0, event, ChangeKind::BehindPrefix);
    // F10: the channel event had ended the prefix.
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, prefix(4)),
            (1, off(60)),
            (2, words("t")),
            (2, END),
        ]],
    );
    assert_eq!(
        file.leave_out_loose_ends(),
        Ok(vec![left_out(0, 1, LeftOut::EndWithoutNote), behind(2)])
    );

    let whole = smf(
        Format::Single,
        vec![vec![
            (0, on(60)),
            (5, prefix(4)),
            (5, off(60)),
            (6, words("t")),
            (9, END),
        ]],
    );
    let cut = whole.passage(5, 9, KEEP).unwrap();
    assert_eq!(cut.changes, [behind(3)]);
    let edges = Edges {
        start: AtEdge::LeaveOut,
        end: AtEdge::LeaveOut,
    };
    let whole = smf(
        Format::Single,
        vec![vec![
            (0, prefix(4)),
            (1, on(60)),
            (2, words("t")),
            (9, off(60)),
            (9, END),
        ]],
    );
    let cut = whole.passage(0, 5, edges).unwrap();
    assert_eq!(cut.changes, [left_out(0, 1, LeftOut::OverEdge), behind(2)]);

    let mut file = smf(
        Format::Single,
        vec![vec![(0, on(60)), (1, prefix(3)), (5, words("t")), (5, END)]],
    );
    let changes = file.end_note(place(0, 0), 3, None).unwrap();
    assert_eq!(
        changes,
        [
            change(0, 0, ChangeKind::NoteEnded { tick: 3 }),
            change(0, 2, ChangeKind::StateWritten)
        ]
    );
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, on(60)),
            (1, prefix(3)),
            (3, sent(0x90, 60, 0)),
            (5, prefix(3)),
            (5, words("t")),
            (5, END),
        ]],
    );

    // The port changes between the prefix and the text.
    let mut file = smf(
        Format::Together,
        vec![vec![
            (0, program(1, 1)),
            (1, prefix(1)),
            (2, port(2)),
            (2, words("t")),
            (3, program(1, 2)),
            (3, END),
        ]],
    );
    let written = |event| change(0, event, ChangeKind::StateWritten);
    assert_eq!(
        file.split_by_channel(0),
        Ok(vec![written(2), written(2), written(3)])
    );
    expect(
        &file,
        Format::Together,
        vec![
            vec![(2, port(2)), (3, END)],
            vec![(0, port(0)), (0, program(1, 1)), (1, prefix(1)), (3, END)],
            vec![
                (0, port(2)),
                (2, prefix(1)),
                (2, words("t")),
                (3, program(1, 2)),
                (3, END),
            ],
        ],
    );
}

#[test]
fn a_device_name_behind_a_prefix_stays_with_its_track() {
    let device = || text(TextKind::Device, "d");
    let song = || What::Escape(vec![0xF3, 1]);
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, prefix(1)),
            (0, device()),
            (0, program(1, 1)),
            (1, song()),
            (1, END),
        ]],
    );
    file.to_format_1().unwrap();
    expect(
        &file,
        Format::Together,
        vec![
            vec![(0, device()), (1, song()), (1, END)],
            vec![(0, device()), (0, prefix(1)), (0, program(1, 1)), (1, END)],
        ],
    );
}

#[test]
fn an_end_inside_an_exclusive_message() {
    let parts = || {
        vec![
            (0, on(60)),
            (3, What::SysEx(vec![1])),
            (6, What::Escape(vec![2, 0xF7])),
            (9, END),
        ]
    };
    let mut file = smf(Format::Single, vec![parts()]);
    assert_eq!(
        refused(&mut file, |file| file.end_open_notes(OpenEnd::After(4))),
        EditError::SysExParted(vec![place(0, 0)])
    );
    file.end_open_notes(OpenEnd::After(3)).unwrap();
    // Before or at the first part, and behind the last one, there is room.
    let _ = file.write(&WriteOptions::default()).unwrap();
}

#[test]
fn an_exclusive_message_before_a_program() {
    let reset = || What::SysEx(vec![0x7E, 0x7F, 9, 1, 0xF7]);
    let mut file = smf(
        Format::Single,
        vec![vec![(0, program(0, 5)), (0, reset()), (0, END)]],
    );
    assert_eq!(
        file.to_format_1(),
        Ok(vec![change(0, 1, ChangeKind::OrderChanged)])
    );
    // The other way round, and at another tick, the order stays.
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, reset()),
            (0, program(0, 5)),
            (0, program(1, 5)),
            (1, reset()),
            (1, END),
        ]],
    );
    assert_eq!(file.to_format_1(), Ok(vec![]));
}

#[test]
fn an_escape_goes_on_with_no_foreign_message() {
    let song = || What::Escape(vec![0xF3, 1]);
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, What::SysEx(vec![1])),
            (1, prefix(2)),
            (2, What::SysEx(vec![2, 0xF7])),
            (3, program(2, 1)),
            (4, song()),
            (4, END),
        ]],
    );
    assert_eq!(
        file.to_format_1(),
        Ok(vec![change(0, 4, ChangeKind::SysExClosed)])
    );
    expect(
        &file,
        Format::Together,
        vec![
            vec![(0, What::SysEx(vec![1, 0xF7])), (4, song()), (4, END)],
            vec![
                (1, prefix(2)),
                (2, What::SysEx(vec![2, 0xF7])),
                (3, program(2, 1)),
                (4, END),
            ],
        ],
    );

    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, What::SysEx(vec![1])),
            (1, program(0, 1)),
            (1, END),
        ]],
    );
    let next = smf(Format::Single, vec![vec![(0, song()), (0, END)]]);
    assert_eq!(
        append(&mut file, &next),
        Ok(vec![STATED, STATED, change(0, 0, ChangeKind::SysExClosed)])
    );
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, What::SysEx(vec![1, 0xF7])),
            (1, program(0, 1)),
            (1, tempo(500_000)),
            (1, meter(4)),
            (1, song()),
            (1, END),
        ]],
    );
}

#[test]
fn the_next_file_has_the_last_word_at_its_start() {
    let make = |last: What| {
        smf(
            Format::Together,
            vec![vec![(9, END)], vec![(9, last), (9, END)]],
        )
    };
    let next = |first: What| smf(Format::Together, vec![vec![(0, first), (0, END)]]);
    let volume = |value| sent(0xB0, 7, value);
    // F16: at one tick the later track counts.
    for (last, first) in [
        (tempo(700_000), tempo(500_000)),
        (tempo(700_000), words("no tempo")),
        (volume(1), volume(2)),
        (program(0, 1), on(60)),
        (What::SysEx(vec![0xF7]), program(3, 1)),
        (volume(1), What::SysEx(vec![0xF7])),
    ] {
        let (mut file, next) = (make(last), next(first));
        assert_eq!(
            refused(&mut file, |file| append(file, &next)),
            EditError::OrderWouldChange(vec![place(1, 0)])
        );
        // One tick more, and nothing stands against it.
        let mut adding = file.at_track(0).unwrap();
        adding.end_at(10).unwrap();
        adding.done().unwrap();
        append(&mut file, &next).unwrap();
    }
    // A note of no length would sound with the program of the next file.
    let mut file = smf(
        Format::Together,
        vec![vec![(9, END)], vec![(9, on(60)), (9, off(60)), (9, END)]],
    );
    assert_eq!(
        refused(&mut file, |file| append(file, &next(program(0, 1)))),
        EditError::OrderWouldChange(vec![place(1, 0)])
    );
    // An end without a note would end the first one of the next file.
    let mut file = make(off(60));
    let long = smf(
        Format::Together,
        vec![vec![(0, on(60)), (5, off(60)), (5, END)]],
    );
    assert_eq!(
        refused(&mut file, |file| append(file, &long)),
        EditError::OrderWouldChange(vec![place(1, 0)])
    );
    let ended = || {
        smf(
            Format::Together,
            vec![vec![(9, END)], vec![(0, on(60)), (9, off(60)), (9, END)]],
        )
    };
    assert_eq!(append(&mut ended(), &long), Ok(vec![STATED, STATED]));
    // A pedal would hold a note on that is to end there.
    let pedal = next(sent(0xB0, 64, 127));
    assert_eq!(
        refused(&mut ended(), |file| append(file, &pedal)),
        EditError::OrderWouldChange(vec![place(1, 1)])
    );
    for (last, first) in [
        (volume(1), sent(0xB1, 7, 2)),
        (off(60), volume(2)),
        (tempo(1), volume(2)),
    ] {
        let is_tempo = last == tempo(1);
        assert_eq!(append(&mut make(last), &next(first)).is_ok(), !is_tempo);
    }
}

#[test]
fn a_passage_says_what_it_leaves_out() {
    let mut whole = smf(
        Format::Together,
        vec![vec![(0, key(0)), (9, END)], vec![(0, key(2)), (9, END)]],
    );
    whole.header_surplus = vec![1];
    let cut = whole.passage(4, 9, KEEP).unwrap();
    assert_eq!(
        cut.changes,
        [Change {
            at: At::File,
            kind: ChangeKind::SurplusLeftOut
        }]
    );
    // Each track has the key signature that it had.
    expect(
        &cut.smf,
        Format::Together,
        vec![vec![(0, key(0)), (5, END)], vec![(0, key(2)), (5, END)]],
    );

    // Each pattern has its own tempo.
    let whole = smf(
        Format::Patterns,
        vec![vec![(0, tempo(1)), (9, END)], vec![(0, tempo(2)), (9, END)]],
    );
    let cut = whole.passage(4, 9, KEEP).unwrap();
    expect(
        &cut.smf,
        Format::Patterns,
        vec![vec![(0, tempo(1)), (5, END)], vec![(0, tempo(2)), (5, END)]],
    );
}

#[test]
fn a_note_and_its_end_stay_together() {
    let mut file = smf(
        Format::Together,
        vec![vec![(0, on(60)), (5, END)], vec![(5, off(60)), (5, END)]],
    );
    let note = || EditError::NotesWouldChange(vec![place(0, 0)]);
    for track in [0, 1] {
        assert_eq!(
            refused(&mut file, |file| file.move_in_time(Some(track), 10)),
            note()
        );
        assert_eq!(
            refused(&mut file, |file| file.move_in_key(Some(track), 1, &[])),
            note()
        );
    }
    assert_eq!(file.move_in_time(None, 10), Ok(vec![]));
    assert_eq!(file.move_in_key(None, 1, &[]), Ok(vec![]));
    // The mode message stands in the other track.
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, on(60)), (5, END)],
            vec![(5, sent(0xB0, 123, 0)), (5, END)],
        ],
    );
    assert_eq!(
        refused(&mut file, |file| file.move_in_time(Some(0), 10)),
        note()
    );
    // Ticks 3 and 4 come to 2 (1.5, up); then the end in track 0 stands before the start in track 1.
    let mut file = smf(
        Format::Together,
        vec![vec![(4, off(60)), (4, END)], vec![(3, on(60)), (4, END)]],
    );
    let lost = EditError::NotesWouldChange(vec![place(1, 0)]);
    assert_eq!(
        refused(&mut file, |file| file
            .set_ticks_per_quarter(ticks(48), Inexact::Round)),
        lost
    );
}

#[test]
fn overlapping_notes_in_one_track() {
    let ended = |track, tick| change(track, 0, ChangeKind::NoteEnded { tick });
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, on(60)), (100, off(60)), (100, END)],
            vec![(10, on(60)), (20, off(60)), (20, END)],
        ],
    );
    assert_eq!(file.to_format_0(), Ok(vec![ended(0, 20), ended(1, 100)]));

    // 0 to 5 by the mode message, 3 to 9. In one track the first start has the first end, and the other ends at the message.
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, on(60)), (5, sent(0xB0, 123, 0)), (5, END)],
            vec![(3, on(60)), (9, off(60)), (9, END)],
        ],
    );
    assert_eq!(file.to_format_0(), Ok(vec![ended(0, 9), ended(1, 5)]));
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, on(60)),
            (3, on(60)),
            (5, sent(0xB0, 123, 0)),
            (9, off(60)),
            (9, END),
        ]],
    );
}

#[test]
fn ends_from_other_tracks() {
    // The first note ends in the other track. If the second gets an end, the first would take it.
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, on(60)), (6, on(60)), (9, END)],
            vec![(5, sent(0x80, 60, 7)), (9, END)],
        ],
    );
    let changes = [
        change(0, 1, ChangeKind::NoteEnded { tick: 9 }),
        change(1, 0, ChangeKind::Moved { track: 0, tick: 5 }),
    ];
    assert_eq!(file.end_open_notes(OpenEnd::AtEndOfTrack).unwrap(), changes);
    expect(
        &file,
        Format::Together,
        vec![
            vec![
                (0, on(60)),
                (5, sent(0x80, 60, 7)),
                (6, on(60)),
                (9, sent(0x90, 60, 0)),
                (9, END),
            ],
            vec![(9, END)],
        ],
    );

    // The first start has the first end, whatever note that was meant for, and the list says so.
    let mut file = smf(
        Format::Single,
        vec![vec![(0, on(60)), (4, on(60)), (10, off(60)), (10, END)]],
    );
    let ended = [
        change(0, 0, ChangeKind::NoteEnded { tick: 6 }),
        change(0, 1, ChangeKind::NoteEnded { tick: 10 }),
    ];
    assert_eq!(file.end_note(place(0, 1), 6, None).unwrap(), ended);
}

#[test]
fn a_note_over_the_edge_behind_an_earlier_track() {
    let whole = |first, second| {
        smf(
            Format::Together,
            vec![
                vec![(5, first), (9, END)],
                vec![(0, on(60)), (5, second), (9, off(60)), (9, END)],
            ],
        )
    };
    // At tick 0 the program of track 0 comes before the note now; that of its own track does not.
    let cut = whole(program(0, 1), words("t"))
        .passage(5, 9, KEEP)
        .unwrap();
    assert_eq!(
        cut.changes,
        [
            change(1, 0, ChangeKind::NoteBegunLater),
            change(1, 0, ChangeKind::OrderChanged)
        ]
    );
    let cut = whole(program(1, 1), program(0, 1))
        .passage(5, 9, KEEP)
        .unwrap();
    assert_eq!(cut.changes, [change(1, 0, ChangeKind::NoteBegunLater)]);
}

/// In Shift-JIS `83 5C`.
const SO: &str = "ソ";

/// "Вечер" in Windows-1251.
const EVENING: &[u8] = b"\xC2\xE5\xF7\xE5\xF0";

fn lyric(bytes: &[u8]) -> What {
    What::Text(TextKind::Lyric, bytes.to_vec())
}

fn sung(smf: &Smf) -> Vec<String> {
    let music = smf.music().unwrap();
    let all = music
        .iter()
        .flat_map(|music| music.texts(None).unwrap())
        .map(|text| text.content.text);
    all.filter(|text| !text.starts_with("{@")).collect()
}

#[test]
fn lyrics_say_the_same_after_each_edit() {
    let japanese = || {
        vec![
            (0, lyric(b"{@JP}")),
            (10, lyric(b"\x83\x5C")),
            (100, lyric(b"\x83\x5C")),
            (120, END),
        ]
    };
    let french = || {
        smf(
            Format::Together,
            vec![vec![(0, lyric(b"\xE9t\xE9 ")), (9, END)]],
        )
    };
    let kept = |change: &Change| matches!(change.kind, ChangeKind::KeptAsCharacters(_));

    // `83 5C` and `E9 74 E9 20` say something else in each other's code set.
    let mut both = smf(Format::Together, vec![japanese()]);
    assert_eq!(
        both.append(&french(), Inexact::Refuse)
            .unwrap()
            .iter()
            .filter(|change| kept(change))
            .count(),
        1
    );
    assert_eq!(sung(&both), [SO, SO, "été "]);
    let mut both = french();
    both.append(&smf(Format::Together, vec![japanese()]), Inexact::Refuse)
        .unwrap();
    assert_eq!(sung(&both), ["été ", SO, SO]);

    // Nothing states a code set, but all lyrics together would be taken for Western ones.
    let mut both = smf(Format::Together, vec![vec![(0, lyric(EVENING)), (5, END)]]);
    assert_eq!(
        both.append(&french(), Inexact::Refuse)
            .unwrap()
            .iter()
            .filter(|change| kept(change))
            .count(),
        1
    );
    assert_eq!(sung(&both), ["Вечер", "été "]);
    assert_eq!(
        both.tracks[0]
            .events
            .iter()
            .filter(|event| event.what == lyric(EVENING))
            .count(),
        1
    );
    // All are read as they were: every byte stays.
    let mut both = french();
    assert!(
        !both
            .append(&french(), Inexact::Refuse)
            .unwrap()
            .iter()
            .any(kept)
    );
    assert_eq!(
        both.tracks[0]
            .events
            .iter()
            .filter(|event| event.what == lyric(b"\xE9t\xE9 "))
            .count(),
        2
    );

    // The statement stands before the passage.
    let passage = smf(Format::Together, vec![japanese()])
        .passage(50, 120, KEEP)
        .unwrap();
    assert_eq!(sung(&passage.smf), [SO]);
    assert_eq!(
        passage.changes.iter().filter(|change| kept(change)).count(),
        1
    );

    // The statement moves behind a lyric of another track.
    let mut moved = smf(
        Format::Together,
        vec![
            vec![(0, lyric(b"{@JP}")), (9, END)],
            vec![(1, lyric(b"\x83\x5C")), (9, END)],
        ],
    );
    moved.move_in_time(Some(0), 5).unwrap();
    assert_eq!(sung(&moved), [SO]);

    // It goes with its channel into a track behind.
    let all = vec![
        (0, prefix(3)),
        (0, lyric(b"{@JP}")),
        (0, sent(0x93, 60, 1)),
        (1, lyric(b"\x83\x5C")),
        (2, sent(0x83, 60, 1)),
        (9, END),
    ];
    let mut split = smf(Format::Single, vec![all]);
    assert_eq!(sung(&split), [SO]);
    split.to_format_1().unwrap();
    assert_eq!(split.tracks.len(), 2);
    assert_eq!(sung(&split), [SO]);
}

#[test]
fn guessed_lyrics_are_not_guessed_anew() {
    let unknown = |track, event| EditError::CodeSetUnknown(vec![At::Event(place(track, event))]);
    let french = || {
        smf(
            Format::Together,
            vec![vec![
                (0, lyric(b"\xE9t\xE9 ")),
                (1, lyric(b"d\xE9j\xE0 ")),
                (2, lyric(b"pr\xE8s ")),
                (3, lyric(b"\xEAtre ")),
                (9, END),
            ]],
        )
    };
    // Beside so much French the Russian word would be a French one too, and `write` would no longer refuse it.
    let evening = smf(
        Format::Together,
        vec![vec![(0, words("t")), (0, lyric(EVENING)), (5, END)]],
    );
    assert_eq!(
        refused(&mut french(), |file| append(file, &evening)),
        unknown(0, 1)
    );
    // Alone E0 is "à", in this file "а".
    let whole = smf(
        Format::Single,
        vec![vec![(0, lyric(EVENING)), (10, lyric(b"\xE0 ")), (30, END)]],
    );
    assert_eq!(whole.passage(8, 15, KEEP), Err(unknown(0, 1)));
    // Only the name of the track shows that the lyric is Russian, and in format 0 it is gone.
    let name = || What::Text(TextKind::Name, EVENING.to_vec());
    let mut file = smf(
        Format::Together,
        vec![
            vec![(5, lyric(b"\xE0 ")), (30, END)],
            vec![(0, name()), (30, END)],
        ],
    );
    assert_eq!(refused(&mut file, Smf::to_format_0), unknown(0, 0));
    file.confirm_encoding(Encoding::Windows1251).unwrap();
    file.to_format_0().unwrap();
    assert_eq!(sung(&file), ["а "]);

    // Texts of the next file that are no lyrics count for the guess too.
    let markers = smf(
        Format::Together,
        vec![vec![
            (
                0,
                What::Text(TextKind::Marker, [EVENING, EVENING].join(&b' ')),
            ),
            (5, END),
        ]],
    );
    let mut western = smf(
        Format::Together,
        vec![vec![(0, lyric(b"\xE9t\xE9 ")), (5, END)]],
    );
    let own = EditError::LyricsWouldChange(vec![At::Event(place(0, 0))]);
    assert_eq!(refused(&mut western, |file| append(file, &markers)), own);
    western.confirm_encoding(Encoding::Windows1252).unwrap();
    append(&mut western, &markers).unwrap();
    assert_eq!(sung(&western), ["été ", "Вечер Вечер"]);

    // Two rows that change their order are still read alike.
    let row = |tick, bytes| vec![(tick, lyric(bytes)), (9, END)];
    let mut file = smf(
        Format::Together,
        vec![row(1, b"\xE9t\xE9 "), row(2, b"\xEAtre ")],
    );
    assert_eq!(file.move_in_time(Some(0), 5), Ok(vec![]));
}

#[test]
fn a_statement_that_is_rounded_behind_its_lyric() {
    let make = || {
        smf(
            Format::Together,
            vec![
                vec![(2, lyric(b"\x83\x5C")), (9, END)],
                vec![(1, lyric(b"{@JP}")), (9, END)],
            ],
        )
    };
    let mut file = make();
    file.set_ticks_per_quarter(ticks(192), Inexact::Round)
        .unwrap();
    assert_eq!(file.tracks[0].events[0].what, lyric(b"\x83\x5C"));
    // 0.5 goes up to 1, where the lyric of the first track stands.
    let mut file = make();
    let changes = file
        .set_ticks_per_quarter(ticks(48), Inexact::Round)
        .unwrap();
    assert!(changes.contains(&change(
        0,
        0,
        ChangeKind::KeptAsCharacters(Encoding::ShiftJis)
    )));
    assert_eq!(sung(&file), [SO]);
}

#[test]
fn a_ruby_that_ends_behind_the_end_of_its_track() {
    let make = |behind: &[u8]| {
        let mut file = smf(Format::Together, vec![vec![(1, lyric(b"a[ru")), (2, END)]]);
        file.tracks[0].after_end = track(vec![(5, lyric(behind))]).events;
        file
    };
    let said = |file: &Smf| {
        let music = file.music().unwrap();
        let lyrics = music[0].lyrics(None).unwrap();
        lyrics
            .iter()
            .map(|lyric| format!("{:?}", lyric.pieces))
            .collect::<Vec<_>>()
    };
    let mut ruby = make(b"by]");
    assert_eq!(
        refused(&mut ruby, Smf::leave_out_after_end),
        EditError::LyricsParted(vec![place(0, 0)])
    );
    // Taken in it says the same.
    let before = said(&ruby);
    ruby.take_in_after_end().unwrap();
    assert_eq!(said(&ruby), before);
    // This one closes nothing.
    assert_eq!(make(b"la").leave_out_after_end().unwrap().len(), 1);
}

#[test]
fn a_statement_behind_the_end_of_its_track() {
    let mut file = smf(
        Format::Together,
        vec![vec![(1, END)], vec![(9, lyric(b"\x83\x5C")), (9, END)]],
    );
    file.tracks[0].after_end = track(vec![(5, lyric(b"{@JP}"))]).events;
    assert_eq!(sung(&file), [SO]);
    let gone = Change {
        at: At::AfterEnd(place(0, 0)),
        kind: ChangeKind::LeftOut(LeftOut::BehindEndOfTrack),
    };
    let kept = change(1, 0, ChangeKind::KeptAsCharacters(Encoding::ShiftJis));
    assert_eq!(file.leave_out_after_end(), Ok(vec![kept, gone]));
    assert_eq!(sung(&file), [SO]);
}

#[test]
fn a_note_of_the_next_file_keeps_its_end() {
    let mut file = smf(
        Format::Together,
        vec![vec![(0, on(60)), (9, END)], vec![(9, off(60)), (9, END)]],
    );
    // Its first event ends no note there, but it ends one here; so the end of its own note would be another one.
    let next = smf(
        Format::Together,
        vec![
            vec![(0, off(60)), (0, on(60)), (5, END)],
            vec![(5, off(60)), (5, END)],
        ],
    );
    assert_eq!(
        refused(&mut file, |file| append(file, &next)),
        EditError::NextNotesWouldChange(vec![place(0, 1)])
    );
    // Rounded, the end comes before its note: in the next file, not in this one.
    let mut next = smf(
        Format::Together,
        vec![vec![(4, off(60)), (4, END)], vec![(3, on(60)), (4, END)]],
    );
    next.division = Division::Quarter(ticks(192));
    let lost = EditError::NextNotesWouldChange(vec![place(1, 0)]);
    let mut empty = smf(Format::Together, vec![vec![(0, END)]]);
    assert_eq!(
        refused(&mut empty, |file| file.append(&next, Inexact::Round)),
        lost
    );
}

#[test]
fn the_lyrics_of_a_track_are_one_row() {
    let end = || lyric(b"\r");
    // The note has ended the prefix, but the end of the line still belongs to the word.
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, prefix(0)),
            (0, lyric(b"a[ru")),
            (0, on(60)),
            (0, lyric(b"by]b")),
            (0, end()),
            (9, off(60)),
            (9, END),
        ]],
    );
    assert_eq!(file.to_format_1(), Ok(vec![]));
    expect(
        &file,
        Format::Together,
        vec![
            vec![(9, END)],
            vec![
                (0, prefix(0)),
                (0, lyric(b"a[ru")),
                (0, on(60)),
                (0, lyric(b"by]b")),
                (0, end()),
                (9, off(60)),
                (9, END),
            ],
        ],
    );
    // With words for two channels it stays where it is, each with its channel.
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, prefix(0)),
            (0, lyric(b"la")),
            (0, prefix(1)),
            (0, lyric(b"lo")),
            (1, program(0, 1)),
            (1, program(1, 1)),
            (1, END),
        ]],
    );
    assert_eq!(
        file.to_format_1(),
        Ok(vec![
            change(0, 1, ChangeKind::StateWritten),
            change(0, 3, ChangeKind::StateWritten)
        ])
    );
    expect(
        &file,
        Format::Together,
        vec![
            vec![
                (0, prefix(0)),
                (0, lyric(b"la")),
                (0, prefix(1)),
                (0, lyric(b"lo")),
                (1, END),
            ],
            vec![(0, prefix(0)), (1, program(0, 1)), (1, END)],
            vec![(0, prefix(1)), (1, program(1, 1)), (1, END)],
        ],
    );
    // Other texts of one tick change their order, and that is listed.
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, prefix(0)),
            (0, words("t")),
            (0, program(0, 1)),
            (0, text(TextKind::Marker, "m")),
            (0, END),
        ]],
    );
    assert_eq!(
        file.to_format_1(),
        Ok(vec![change(0, 3, ChangeKind::OrderChanged)])
    );

    // In one track the word of the second would stand in the ruby of the first.
    let make = |tick| {
        smf(
            Format::Together,
            vec![
                vec![(0, lyric(b"a[ru")), (5, lyric(b"by]b")), (9, END)],
                vec![(tick, lyric(b"la")), (9, END)],
            ],
        )
    };
    assert_eq!(
        refused(&mut make(3), Smf::to_format_0),
        EditError::LyricsParted(vec![place(1, 0)])
    );
    assert_eq!(make(6).to_format_0(), Ok(vec![]));
    // A passage would hold only its end, or only its beginning.
    assert_eq!(
        make(3).passage(4, 9, KEEP),
        Err(EditError::LyricsParted(vec![place(0, 1)]))
    );
    assert_eq!(
        make(3).passage(0, 5, KEEP),
        Err(EditError::LyricsParted(vec![place(0, 0)]))
    );
    assert_eq!(sung(&make(3).passage(0, 6, KEEP).unwrap().smf).len(), 3);
    // A bracket that is not closed would find its end in the next file.
    let mut open = smf(
        Format::Together,
        vec![vec![(0, words("t")), (0, lyric(b"a[ru")), (9, END)]],
    );
    for bytes in [&b"by]b"[..], b"\r"] {
        let next = smf(Format::Together, vec![vec![(0, lyric(bytes)), (9, END)]]);
        assert_eq!(
            refused(&mut open, |file| append(file, &next)),
            EditError::LyricsParted(vec![place(0, 1)])
        );
    }
    // A statement of a code set ends a bracket. As characters the lyrics have none, and it would stay open: text, no ruby.
    let ended = || {
        smf(
            Format::Together,
            vec![vec![
                (0, lyric("é".as_bytes())),
                (0, lyric(b"{@JP}")),
                (1, lyric(b"a[ru")),
                (2, lyric(b"{@LATIN}\xE9")),
                (9, END),
            ]],
        )
    };
    let parted = vec![place(0, 2)];
    let japanese = || {
        smf(
            Format::Together,
            vec![vec![
                (0, lyric(b"{@JP}")),
                (1, lyric(b"\x83\x5C")),
                (9, END),
            ]],
        )
    };
    assert_eq!(
        refused(&mut japanese(), |file| append(file, &ended())),
        EditError::NextLyricsParted(parted.clone())
    );
    let mut moved = ended();
    moved
        .tracks
        .push(track(vec![(0, lyric(b"\x83\x5C")), (9, END)]));
    assert_eq!(
        refused(&mut moved, |file| file.move_in_time(Some(1), 3)),
        EditError::LyricsParted(parted)
    );
}

#[test]
fn what_the_file_before_has_left_set() {
    let single = |events: Vec<(u64, What)>| smf(Format::Single, vec![events]);
    let stays = |event| change(0, event, ChangeKind::StateStays);
    let joined = |first: Vec<(u64, What)>, next: Vec<(u64, What)>| {
        let end = first.last().map_or(0, |last| last.0);
        let mut file = single(first.into_iter().chain([(end, END)]).collect());
        append(
            &mut file,
            &single(next.into_iter().chain([(9, END)]).collect()),
        )
        .unwrap()
    };
    let note = || vec![(1, on(60)), (2, off(60)), (3, on(60)), (4, off(60))];
    for (left, set) in [
        (control(64, 127), control(64, 0)),
        (control(7, 1), control(7, 2)),
        (program(0, 1), program(0, 1)),
        (sent(0xE0, 0, 1), sent(0xE0, 0, 64)),
        (sent(0xD0, 1, 0), sent(0xD0, 0, 0)),
        (control(126, 1), control(127, 0)),
        // These two are for the next note only.
        (control(84, 50), control(84, 51)),
        (control(88, 1), control(88, 2)),
    ] {
        assert_eq!(
            joined(vec![(0, left.try_clone().unwrap())], note()),
            [STATED, STATED, stays(0)],
            "{left:?}"
        );
        // It sets that itself; or it has no note.
        let own = [(0, set)].into_iter().chain(note()).collect();
        assert_eq!(
            joined(vec![(0, left.try_clone().unwrap())], own),
            [STATED, STATED],
            "{left:?}"
        );
        assert_eq!(
            joined(vec![(0, left)], vec![(0, program(0, 1))]),
            [STATED, STATED]
        );
    }
    // The value for a parameter that nobody chose sets nothing.
    assert_eq!(
        joined(vec![(0, control(6, 1)), (0, control(38, 1))], note()),
        [STATED, STATED]
    );
    // A note has used them up.
    let used = [(0, control(84, 50)), (0, control(88, 1))]
        .into_iter()
        .chain(note())
        .collect();
    assert_eq!(joined(used, note()), [STATED, STATED]);
    // The range of the bend was set, and the next file sets another parameter, in another order.
    let parameter = |number, value| {
        [
            (0, control(101, 0)),
            (0, control(100, number)),
            (0, control(6, value)),
        ]
    };
    let both = |first, second| parameter(first, 1).into_iter().chain(parameter(second, 1));
    assert_eq!(
        joined(both(0, 1).collect(), both(0, 1).chain(note()).collect()),
        [STATED, STATED]
    );
    assert_eq!(
        joined(both(0, 1).collect(), both(2, 1).chain(note()).collect()),
        [STATED, STATED, stays(6)]
    );
    // In another order, with the other one chosen in the end.
    assert_eq!(
        joined(both(0, 1).collect(), both(1, 0).chain(note()).collect()),
        [STATED, STATED]
    );

    // A step from a value that is not known, or of a parameter of the maker, leaves one that is not known.
    let chosen = |high, low| [(0, control(99, high)), (0, control(98, low))];
    let null = || chosen(127, 127);
    let stepped = || {
        chosen(1, 8)
            .into_iter()
            .chain([(0, control(6, 64)), (0, control(96, 0))])
            .chain(null())
            .collect()
    };
    assert_eq!(
        joined(stepped(), null().into_iter().chain(note()).collect()),
        [STATED, STATED, stays(2)]
    );
    let own = |number| {
        chosen(1, 8)
            .into_iter()
            .chain([(0, control(number, 64))])
            .chain(null())
            .chain(note())
            .collect()
    };
    assert_eq!(joined(stepped(), own(6)), [STATED, STATED]);
    assert_eq!(joined(stepped(), own(96)), [STATED, STATED, stays(5)]);
    // The next file steps on from a value of the first.
    let set = || {
        chosen(1, 8)
            .into_iter()
            .chain([(0, control(6, 64))])
            .chain(null())
            .collect()
    };
    assert_eq!(joined(set(), own(97)), [STATED, STATED, stays(5)]);
    assert_eq!(
        joined(null().into_iter().collect(), own(97)),
        [STATED, STATED]
    );

    // One entry for each port and channel.
    let mut file = smf(
        Format::Together,
        vec![vec![
            (0, control(7, 1)),
            (0, program(1, 1)),
            (0, port(1)),
            (0, control(7, 1)),
            (0, END),
        ]],
    );
    let next = smf(
        Format::Together,
        vec![
            vec![(5, on(60)), (6, off(60)), (9, END)],
            vec![
                (1, on(60)),
                (2, off(60)),
                (3, sent(0x92, 60, 1)),
                (4, sent(0x82, 60, 1)),
                (5, port(1)),
                (5, on(60)),
                (6, off(60)),
                (9, END),
            ],
        ],
    );
    // The first track of `file` ends on port 1.
    let written = change(0, 0, ChangeKind::StateWritten);
    assert_eq!(
        append(&mut file, &next),
        Ok(vec![
            STATED,
            STATED,
            written,
            change(1, 0, ChangeKind::StateStays),
            change(1, 5, ChangeKind::StateStays),
        ])
    );
    // Patterns do not come one after the other.
    let pattern = || smf(Format::Patterns, vec![vec![(0, control(7, 1)), (0, END)]]);
    let with_note = smf(
        Format::Patterns,
        vec![note().into_iter().chain([(9, END)]).collect()],
    );
    assert_eq!(append(&mut pattern(), &with_note), Ok(vec![]));
}

#[test]
fn texts_and_keys_where_files_meet() {
    // F16: at one tick the text of the next file comes first, since it stands in an earlier track.
    let mut file = smf(
        Format::Together,
        vec![
            vec![(9, END)],
            vec![(9, words("last")), (9, key(1)), (9, END)],
        ],
    );
    let next = smf(
        Format::Together,
        vec![vec![(0, words("first")), (0, key(2)), (0, END)]],
    );
    let turned = |event| change(0, event, ChangeKind::OrderChanged);
    assert_eq!(
        append(&mut file, &next),
        Ok(vec![STATED, STATED, turned(0), turned(1)])
    );
}

#[test]
fn a_glide_moves_with_the_notes() {
    // The value of controller 84 is the key from which the next note glides.
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, control(84, 60)),
            (0, on(64)),
            (5, off(64)),
            (5, END),
        ]],
    );
    assert_eq!(file.move_in_key(None, 2, &[]), Ok(vec![]));
    expect(
        &file,
        Format::Single,
        vec![vec![
            (0, control(84, 62)),
            (0, on(66)),
            (5, off(66)),
            (5, END),
        ]],
    );
    assert_eq!(
        refused(&mut file, |smf| smf.move_in_key(None, -63, &[])),
        EditError::DoNotFit(vec![place(0, 0)])
    );
}

#[test]
fn chunks_of_the_next_file() {
    let chunk = |byte, after_tracks| Chunk {
        name: *b"XFIH",
        bytes: vec![byte],
        after_tracks,
    };
    let mut file = smf(Format::Together, vec![vec![(9, END)]]);
    file.chunks = vec![chunk(1, 1)];
    let mut next = smf(Format::Together, vec![vec![(9, END)], vec![(9, END)]]);
    next.chunks = vec![chunk(2, 1), chunk(3, 2)];
    next.riff = Some(vec![chunk(4, 0), chunk(5, 0)]);
    let moved = Change {
        at: At::Chunk(0),
        kind: ChangeKind::OrderChanged,
    };
    let block = |number| Change {
        at: At::RiffBlock(number),
        kind: ChangeKind::LeftOut(LeftOut::NothingToName),
    };
    assert_eq!(
        append(&mut file, &next),
        Ok(vec![STATED, STATED, moved, block(0), block(1)])
    );
    // What stood behind all tracks still does.
    assert_eq!(file.chunks, [chunk(1, 2), chunk(2, 2), chunk(3, 2)]);
    assert_eq!(file.riff, None);
}

#[test]
fn a_high_part_behind_a_low_one_is_no_repeat() {
    // It sets the low part to 0.
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, control(1, 5)),
            (1, control(33, 6)),
            (2, control(1, 5)),
            (3, control(1, 5)),
            (4, control(33, 0)),
            (5, control(1, 5)),
            (6, END),
        ]],
    );
    let repeated = [3, 5].map(|event| left_out(0, event, LeftOut::Repeated));
    assert_eq!(file.leave_out_repeats().unwrap(), repeated);
    // The low part of another device is not that of this one.
    let mut file = smf(
        Format::Together,
        vec![
            vec![
                (0, control(1, 5)),
                (1, control(33, 6)),
                (3, control(1, 5)),
                (4, END),
            ],
            vec![
                (0, text(TextKind::Device, "b")),
                (2, control(33, 0)),
                (4, END),
            ],
        ],
    );
    assert_eq!(file.leave_out_repeats(), Ok(vec![]));
}

#[test]
fn the_places_in_an_error_are_sorted() {
    let doubt =
        |file: &mut Smf, track: usize, event: usize| file.tracks[track].events[event].doubt_time();
    // What is after End of Track comes behind the events of all tracks.
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, on(60)), (5, off(60)), (5, END)],
            vec![(1, words("a")), (5, END)],
        ],
    );
    doubt(&mut file, 0, 1);
    doubt(&mut file, 1, 0);
    file.tracks[0].after_end = track(vec![(9, END)]).events;
    let mut unsettled = vec![
        At::Event(place(0, 1)),
        At::Event(place(1, 0)),
        At::AfterEnd(place(0, 0)),
    ];
    assert_eq!(
        refused(&mut file, Smf::to_format_0),
        EditError::Unsettled(unsettled.clone())
    );

    // The file comes first. Event 1 is named once, though it is now out of order too, as is the end behind it.
    let mut next = file;
    next.timing_certain = false;
    next.tracks[0].events[0] = track(vec![(7, on(60))]).events.pop().unwrap();
    let mut good = smf(Format::Together, vec![vec![(0, END)]]);
    unsettled.insert(0, At::File);
    unsettled.insert(2, At::Event(place(0, 2)));
    assert_eq!(
        refused(&mut good, |good| append(good, &next)),
        EditError::NextUnsettled(unsettled)
    );

    // In the order of playing the second track comes first in all that follows.
    let parts = vec![
        (0, What::SysEx(vec![1])),
        (9, What::Escape(vec![2, 0xF7])),
        (9, END),
    ];
    let mut parted = smf(
        Format::Together,
        vec![
            vec![(5, sent(0xC0, 1, 0)), (5, END)],
            vec![(2, sent(0xC1, 1, 0)), (2, END)],
            parts,
        ],
    );
    assert_eq!(
        refused(&mut parted, Smf::to_format_0),
        EditError::SysExParted(vec![place(0, 0), place(1, 0)])
    );

    // In each track a note without an end takes that of one in the other.
    let mut open = smf(
        Format::Together,
        vec![
            vec![(0, on(60)), (4, on(61)), (5, off(61)), (5, END)],
            vec![(1, on(60)), (2, off(60)), (3, on(61)), (5, END)],
        ],
    );
    assert_eq!(
        refused(&mut open, Smf::to_format_0),
        EditError::NotesWouldChange(vec![place(0, 1), place(1, 0)])
    );

    let name = || What::Text(TextKind::Marker, vec![0xE9, b't', 0xE9]);
    let mut texts = smf(
        Format::Together,
        vec![vec![(5, name()), (5, END)], vec![(2, name()), (2, END)]],
    );
    let wrong = EditError::NotInEncoding(vec![At::Event(place(0, 0)), At::Event(place(1, 0))]);
    assert_eq!(
        refused(&mut texts, |texts| texts.confirm_encoding(Encoding::Utf8)),
        wrong
    );
}

#[test]
fn append_keeps_the_bars_of_both_files() {
    let mut one = smf(Format::Together, vec![vec![(0, meter(4)), (2000, END)]]);
    one.division = Division::Quarter(ticks(480));
    let mut two = smf(
        Format::Together,
        vec![vec![
            (0, meter(4)),
            (0, on(60)),
            (480, off(60)),
            (1920, END),
        ]],
    );
    two.division = Division::Quarter(ticks(480));
    let changes = one.append(&two, Inexact::Refuse).unwrap();
    assert!(changes.contains(&Change {
        at: At::File,
        kind: ChangeKind::StateWritten
    }));
    let music = one.music().unwrap();
    let lines: Vec<u64> = music[0]
        .bars()
        .bar_lines(0, 6000, 10)
        .unwrap()
        .map(|line| line.tick)
        .collect();
    assert_eq!(lines, [0, 1920, 2000, 3920, 5840]);

    // When `next` omits a tick-0 meter and places 4/4 at tick 480, tick 480 still begins a bar.
    let mut first = smf(Format::Together, vec![vec![(0, meter(4)), (1920, END)]]);
    first.division = Division::Quarter(ticks(480));
    let mut second = smf(Format::Together, vec![vec![(480, meter(4)), (1920, END)]]);
    second.division = Division::Quarter(ticks(480));
    let _ = first.append(&second, Inexact::Refuse).unwrap();
    let music = first.music().unwrap();
    let lines: Vec<u64> = music[0]
        .bars()
        .bar_lines(0, 5000, 10)
        .unwrap()
        .map(|line| line.tick)
        .collect();
    assert_eq!(lines, [0, 1920, 2400, 4320]);

    // When `next` omits a tick-0 meter and places 4/4 more than one bar later (2400), earlier bar lines are preserved too.
    let mut first = smf(Format::Together, vec![vec![(0, meter(4)), (1920, END)]]);
    first.division = Division::Quarter(ticks(480));
    let mut second = smf(Format::Together, vec![vec![(2400, meter(4)), (4800, END)]]);
    second.division = Division::Quarter(ticks(480));
    let _ = first.append(&second, Inexact::Refuse).unwrap();
    let music = first.music().unwrap();
    let lines: Vec<u64> = music[0]
        .bars()
        .bar_lines(0, 6500, 10)
        .unwrap()
        .map(|line| line.tick)
        .collect();
    assert_eq!(lines, [0, 1920, 3840, 4320, 6240]);

    // Mid-bar click change in `first`: the bridge at 1920 keeps the click in force at 1920 (24), not the later 12.
    let ts = |n, p, c, t| {
        What::Meta(Meta::TimeSignature(TimeSignature {
            numerator: n,
            denominator_power: p,
            clocks_in_click: c,
            thirty_seconds: t,
        }))
    };
    let mut click_file = smf(
        Format::Together,
        vec![vec![
            (0, ts(4, 2, 24, 8)),
            (2400, ts(4, 2, 12, 8)),
            (2880, END),
        ]],
    );
    click_file.division = Division::Quarter(ticks(480));
    let mut next_4 = smf(
        Format::Together,
        vec![vec![(0, ts(4, 2, 24, 8)), (1920, END)]],
    );
    next_4.division = Division::Quarter(ticks(480));
    let _ = click_file.append(&next_4, Inexact::Refuse).unwrap();
    let music = click_file.music().unwrap();
    assert_eq!(music[0].bars().meter_at(1920).signature.clocks_in_click, 24);
    assert_eq!(music[0].bars().meter_at(2400).signature.clocks_in_click, 12);

    // Mid-bar notated 32nds change in `first` must not create a false bar line inside `0..960`.
    let mut wide_file = smf(
        Format::Together,
        vec![vec![
            (0, ts(4, 2, 24, 8)),
            (480, ts(4, 2, 24, 4)),
            (960, END),
        ]],
    );
    wide_file.division = Division::Quarter(ticks(480));
    let _ = wide_file.append(&next_4, Inexact::Refuse).unwrap();
    let music = wide_file.music().unwrap();
    let lines: Vec<u64> = music[0]
        .bars()
        .bar_lines(0, 3000, 10)
        .unwrap()
        .map(|line| line.tick)
        .collect();
    assert_eq!(lines, [0, 960, 2880]);

    // Fractional bar start (1 TPQ, 3/8 => 1.5 ticks per bar, end at 2) is bridged cleanly so `next` starts on tick 2.
    let mut frac1 = smf(Format::Together, vec![vec![(0, ts(3, 3, 24, 8)), (2, END)]]);
    frac1.division = Division::Quarter(ticks(1));
    let mut frac2 = smf(
        Format::Together,
        vec![vec![(0, ts(3, 3, 24, 8)), (10, END)]],
    );
    frac2.division = Division::Quarter(ticks(1));
    let _ = frac1.append(&frac2, Inexact::Refuse).unwrap();
    let music = frac1.music().unwrap();
    let lines: Vec<u64> = music[0]
        .bars()
        .bar_lines(0, 10, 10)
        .unwrap()
        .map(|line| line.tick)
        .collect();
    assert_eq!(lines, [0, 2, 4, 5, 7, 8]);

    // Mid-bar thirty_seconds change where stepping back one bar hits bar 0 of the continuing section must rewind to tick 0.
    let mut rewind1 = smf(
        Format::Together,
        vec![vec![
            (0, ts(4, 2, 24, 8)),
            (1, ts(4, 2, 24, 16)),
            (961, END),
        ]],
    );
    rewind1.division = Division::Quarter(ticks(480));
    let _ = rewind1.append(&next_4, Inexact::Refuse).unwrap();
    let music = rewind1.music().unwrap();
    let lines: Vec<u64> = music[0]
        .bars()
        .bar_lines(0, 3000, 10)
        .unwrap()
        .map(|line| line.tick)
        .collect();
    assert_eq!(lines, [0, 961, 2881]);

    // Scaling a tick-1 tempo/meter down to tick 0 must not also emit default 120 BPM / 4/4 at the join tick.
    let mut coarse = smf(Format::Together, vec![vec![(0, meter(4)), (10, END)]]);
    coarse.division = Division::Quarter(ticks(1));
    let mut fine = smf(
        Format::Together,
        vec![vec![(1, tempo(600_000)), (1, meter(3)), (480, END)]],
    );
    fine.division = Division::Quarter(ticks(480));
    let changes = coarse.append(&fine, Inexact::Round).unwrap();
    assert!(!changes.iter().any(|c| c.kind == ChangeKind::StateWritten));
    let music = coarse.music().unwrap();
    assert!(music[0].tempo_map().is_certain_at(10));
    assert!(music[0].bars().is_certain_at(10));

    // Bridging also adjusts a `What::MetaLonger` time signature.
    let longer = What::MetaLonger(
        Meta::TimeSignature(TimeSignature {
            numerator: 4,
            denominator_power: 2,
            clocks_in_click: 24,
            thirty_seconds: 8,
        }),
        vec![0],
    );
    let mut with_longer = smf(Format::Together, vec![vec![(0, longer), (480, END)]]);
    with_longer.division = Division::Quarter(ticks(480));
    let _ = with_longer.append(&next_4, Inexact::Refuse).unwrap();
    let music = with_longer.music().unwrap();
    let lines: Vec<u64> = music[0]
        .bars()
        .bar_lines(0, 3000, 10)
        .unwrap()
        .map(|line| line.tick)
        .collect();
    assert_eq!(lines, [0, 480, 2400]);
}

#[test]
fn key_signatures_keep_their_channel_prefix() {
    let ch = |n| Channel::new(n).unwrap();
    let prefix = |n| What::Meta(Meta::ChannelPrefix(ch(n)));
    let key = |sharps| {
        What::Meta(Meta::KeySignature(KeySignature {
            sharps,
            minor: false,
        }))
    };
    let mut file = smf(
        Format::Together,
        vec![
            vec![(0, prefix(1)), (2, key(2)), (4, END)],
            vec![(1, prefix(2)), (3, text(TextKind::Text, "a")), (4, END)],
        ],
    );
    let changes = file.to_format_0().unwrap();
    assert_eq!(
        changes,
        [
            change(0, 1, ChangeKind::StateWritten),
            change(1, 1, ChangeKind::StateWritten)
        ]
    );
    let music = file.music().unwrap();
    let events: Vec<_> = music[0].events().unwrap().collect();
    let key_event = events.iter().find(|e| e.event.what == key(2)).unwrap();
    assert_eq!(key_event.prefix, Some(ch(1)));

    // `passage` preserves separate channel-prefixed key signatures before `from`.
    let with_keys = smf(
        Format::Single,
        vec![vec![
            (0, prefix(1)),
            (0, key(2)),
            (0, prefix(2)),
            (0, key(3)),
            (50, on(60)),
            (100, off(60)),
            (100, END),
        ]],
    );
    let cut = with_keys
        .passage(
            50,
            100,
            Edges {
                start: AtEdge::Cut,
                end: AtEdge::Cut,
            },
        )
        .unwrap();
    let music = cut.smf.music().unwrap();
    let keys: Vec<_> = music[0]
        .events()
        .unwrap()
        .filter_map(|e| match e.event.what {
            What::Meta(Meta::KeySignature(k)) => Some((e.tick.at, e.prefix, k.sharps)),
            _ => None,
        })
        .collect();
    assert_eq!(keys, [(0, Some(ch(1)), 2), (0, Some(ch(2)), 3)]);

    // `passage` emits `OrderChanged` when moving an unprefixed key signature ahead of an earlier prefixed one.
    let reordered = smf(
        Format::Single,
        vec![vec![
            (0, prefix(1)),
            (0, key(2)),
            (10, on(60)),
            (20, off(60)),
            (30, key(-3)),
            (50, on(60)),
            (100, off(60)),
            (100, END),
        ]],
    );
    let cut = reordered
        .passage(
            50,
            100,
            Edges {
                start: AtEdge::Cut,
                end: AtEdge::Cut,
            },
        )
        .unwrap();
    assert!(
        cut.changes
            .contains(&change(0, 1, ChangeKind::OrderChanged)),
        "{:?}",
        cut.changes
    );

    // `MetaLonger(KeySignature)` also heeds its channel prefix.
    let longer_key = What::MetaLonger(
        Meta::KeySignature(KeySignature {
            sharps: 4,
            minor: false,
        }),
        vec![0],
    );
    let mut file_longer = smf(
        Format::Together,
        vec![
            vec![
                (0, prefix(1)),
                (2, longer_key.try_clone().unwrap()),
                (4, END),
            ],
            vec![(1, prefix(2)), (3, text(TextKind::Text, "a")), (4, END)],
        ],
    );
    let changes = file_longer.to_format_0().unwrap();
    assert_eq!(
        changes,
        [
            change(0, 1, ChangeKind::StateWritten),
            change(1, 1, ChangeKind::StateWritten)
        ]
    );
}

#[test]
fn edits_refuse_uncertain_timing() {
    let mut file = smf(
        Format::Single,
        vec![vec![(0, on(60)), (10, off(60)), (10, END)]],
    );
    file.timing_certain = false;
    assert_eq!(
        file.passage(0, 10, KEEP).unwrap_err(),
        EditError::Unsettled(vec![At::File])
    );
    assert_eq!(
        file.move_in_time(None, 5).unwrap_err(),
        EditError::Unsettled(vec![At::File])
    );
    assert_eq!(
        file.leave_out_repeats().unwrap_err(),
        EditError::Unsettled(vec![At::File])
    );
    assert_eq!(
        file.end_open_notes(OpenEnd::AtEndOfTrack).unwrap_err(),
        EditError::Unsettled(vec![At::File])
    );
}

#[test]
fn leave_out_repeats_respects_notated_thirty_seconds() {
    // 480 TPQ, 4/4 with 4 notated 32nds per quarter => one bar is 3840 ticks, so 1920 is mid-bar and 3840 starts a bar.
    let wide = What::Meta(Meta::TimeSignature(TimeSignature {
        numerator: 4,
        denominator_power: 2,
        clocks_in_click: 24,
        thirty_seconds: 4,
    }));
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, wide.try_clone().unwrap()),
            (1920, wide.try_clone().unwrap()),
            (3840, wide),
            (4000, END),
        ]],
    );
    file.division = Division::Quarter(ticks(480));
    let changes = file.leave_out_repeats().unwrap();
    assert_eq!(changes, []);
    let mut on_bar = smf(
        Format::Single,
        vec![vec![
            (
                0,
                What::Meta(Meta::TimeSignature(TimeSignature {
                    numerator: 4,
                    denominator_power: 2,
                    clocks_in_click: 24,
                    thirty_seconds: 4,
                })),
            ),
            (
                3840,
                What::Meta(Meta::TimeSignature(TimeSignature {
                    numerator: 4,
                    denominator_power: 2,
                    clocks_in_click: 24,
                    thirty_seconds: 4,
                })),
            ),
            (4000, END),
        ]],
    );
    on_bar.division = Division::Quarter(ticks(480));
    assert_eq!(
        on_bar.leave_out_repeats().unwrap(),
        [left_out(0, 1, LeftOut::Repeated)]
    );
}

#[test]
fn move_in_time_backward_keeps_tick_zero_order() {
    let mut file = smf(
        Format::Single,
        vec![vec![
            (0, text(TextKind::Lyric, "a")),
            (0, text(TextKind::Name, "Song")),
            (20, on(60)),
            (30, off(60)),
            (30, END),
        ]],
    );
    let _ = file.move_in_time(None, -10).unwrap();
    assert_eq!(file.tracks[0].events[0].what, text(TextKind::Lyric, "a"));
    assert_eq!(file.tracks[0].events[1].what, text(TextKind::Name, "Song"));
}

#[test]
fn meter_tracker_passage_key_order_format1_and_new_lyric_nul() {
    // Mid-bar click-only change keeps bar phase: 4/4 @0 (click 24), 4/4 @480 (click 12), 4/4 @1920 (click 12, on bar line -> repeat),
    // while 4/4 @2400 (click 12, 1920 after 480 but beat 2 of bar 2) is NOT a repeat.
    let m = |click| {
        What::Meta(Meta::TimeSignature(TimeSignature {
            numerator: 4,
            denominator_power: 2,
            clocks_in_click: click,
            thirty_seconds: 8,
        }))
    };
    let mut click = smf(
        Format::Single,
        vec![vec![(0, m(24)), (480, m(12)), (1920, m(12)), (2400, m(12)), (3000, END)]],
    );
    click.division = Division::Quarter(ticks(480));
    assert_eq!(click.leave_out_repeats().unwrap(), [left_out(0, 2, LeftOut::Repeated)]);

    // Channel-prefixed key signatures keep original event order in `passage` without spurious `OrderChanged`.
    let key = |sharps| What::Meta(Meta::KeySignature(KeySignature { sharps, minor: false }));
    let pref = |ch| What::Meta(Meta::ChannelPrefix(Channel::new(ch).unwrap()));
    let keys_file = smf(
        Format::Single,
        vec![vec![
            (0, pref(3)),
            (0, key(1)),
            (0, pref(1)),
            (0, key(2)),
            (100, on(60)),
            (200, off(60)),
            (200, END),
        ]],
    );
    let cut = keys_file.passage(100, 200, Edges { start: AtEdge::Cut, end: AtEdge::Cut }).unwrap();
    assert!(!cut.changes.iter().any(|c| c.kind == ChangeKind::OrderChanged), "{:?}", cut.changes);

    // `to_format_1` refuses unsettled `Format::Together`, and does not emit `BecameFormat1` on a 1-track `Format::Single`.
    let bad = b"MThd\0\0\0\x06\0\x01\0\x01\0\x60MTrk\0\0\0\x03\0\xF4\0";
    let mut unsettled = midi_format::read::read(bad, &midi_format::read::ReadOptions::new(1000))
        .unwrap()
        .into_standard()
        .unwrap();
    assert_eq!(unsettled.to_format_1(), Err(EditError::Unsettled(vec![At::File, At::Track(0)])));
    let mut one_track = smf(Format::Single, vec![vec![(0, on(60)), (10, off(60)), (10, END)]]);
    assert!(one_track.to_format_1().unwrap().is_empty());

    // `same_content` matches `NewLyric("hi\0")` with `Text(Lyric, b"hi\0\0")` (writer appends a second NUL so one trailing NUL is stripped back to `"hi\0"`).
    let a = smf(Format::Single, vec![vec![(0, What::NewLyric("hi\0".into())), (0, END)]]);
    let b = smf(Format::Single, vec![vec![(0, What::Text(TextKind::Lyric, b"hi\0\0".to_vec())), (0, END)]]);
    let c = smf(Format::Single, vec![vec![(0, What::Text(TextKind::Lyric, b"hi\0".to_vec())), (0, END)]]);
    assert_eq!(a.same_content(&b), Ok(()));
    assert!(a.same_content(&c).is_err());
}
