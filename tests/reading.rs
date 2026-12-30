//! The hand-made files of the survey, and the two files of the standard: what each must give.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod survey;

use std::time::Duration;

use common::{
    Told, channel, content, end, expect_all_certain, expect_faults, expect_none_certain, meta, note, note_and_end, open, smf, sysex,
};
use midi_format::{
    habit::{Habit, Habits},
    program::Program,
    read::{ReadOptions, RefusedKind, read},
    report::{FindingKind, Level, StretchKind},
    smf::{DamageReason, Division, Format, What},
};
use survey::{files, refsmf};

#[test]
fn sound_files_are_exact() {
    let files = files::good();
    assert_eq!(files.len(), 41);
    for (name, bytes) in files {
        let good = refsmf::read(&bytes).unwrap_or_else(|bad| panic!("{name}: {bad:?}"));
        assert!(good.irregular.is_empty(), "{name}: {:?}", good.irregular);
        for accept in [Habits::NONE, common::every_habit()] {
            let reading = open(&bytes, accept);
            // 2.1: the level of a file is that of its worst finding; notes at Exact may stand in the report.
            assert_eq!(reading.report.worst(), Level::Exact, "{name}: {:?}", reading.report.findings());
            assert_eq!(common::difference(&good.canon, smf(&reading)), None, "{name}");
            for event in common::all_events(&reading) {
                assert!(event.level() == Level::Exact && event.tick().certain, "{name}: {event:?}");
            }
        }
    }
}

#[test]
fn account_of_a_plain_file() {
    let reading = open(&files::one(files::NOTE), Habits::NONE);
    let account = reading.report.account().iter().map(|stretch| (stretch.bytes.start, stretch.bytes.end, stretch.kind)).collect::<Vec<_>>();
    // 2.2: header of the file, first eight bytes of the chunk, the events.
    assert_eq!(account, [(0, 14, StretchKind::Header), (14, 22, StretchKind::Header), (22, 34, StretchKind::Events(3))]);
    assert_eq!(smf(&reading).tracks[0].bytes, 14..34);
}

#[test]
fn other_chunks_keep_their_place() {
    let (_, bytes) = files::good().into_iter().find(|(name, _)| name.starts_with("chunks of other kinds")).unwrap();
    let reading = open(&bytes, Habits::NONE);
    let chunks = smf(&reading).chunks.iter().map(|chunk| (chunk.name, chunk.after_tracks)).collect::<Vec<_>>();
    assert_eq!(chunks, [(*b"XFIH", 0), (*b"CASM", 1), (*b"XFKM", 2)]);
}

#[test]
fn the_content_can_be_borrowed_and_the_largest_size_set() {
    let bytes = files::one(files::NOTE);
    let clip = [&b"SMF2CLIP"[..], &[0, 0x40, 0, 0, 0, 0x30, 0, 96, 0, 0x40, 0, 0, 0xF0, 0x20], &[0; 14], &[0, 0x40, 0, 0, 0xF0, 0x21], &[0; 14]].concat();
    for (bytes, is_clip) in [(&bytes, false), (&clip, true)] {
        let size = bytes.len() as u32;
        let options = ReadOptions::new(0).with_accept(Habits::ALL).with_largest(size);
        assert_eq!((options.largest, options.accept, options.most_memory), (size, Habits::ALL, None));
        let refused = read(bytes, &options.with_largest(size - 1)).unwrap_err();
        assert_eq!((refused.kind, refused.at), (RefusedKind::TooLarge, size - 1));

        let reading = read(bytes, &options).unwrap();
        assert_eq!((reading.as_standard().is_some(), reading.as_clip().is_some()), (!is_clip, is_clip));
        let copy = || reading.try_clone().unwrap();
        assert_eq!(reading.as_standard(), copy().into_standard().as_ref());
        assert_eq!(reading.as_clip(), copy().into_clip().as_ref());
    }
}

/// What an irregular or damaged file must give.
struct Wanted {
    /// All findings above `Exact`.
    faults: Vec<(FindingKind, Level)>,
    tracks: Vec<Vec<Told>>,
    /// Whether all events and times are certain, or none.
    certain: bool,
}

#[test]
fn irregular_files() {
    use FindingKind as Kind;
    use Level::{Repaired, Uncertain};

    let files = files::irregular();
    assert_eq!(files.len(), 13);
    for (name, bytes) in files {
        let one = |fault, event| Wanted { faults: vec![fault], tracks: vec![vec![event, end(0)]], certain: true };
        let two = |fault, track| Wanted { faults: vec![fault], tracks: vec![vec![end(0)], track], certain: true };
        // The event that carries the breach is the one thing that may be uncertain: 2.4, "harmless".
        let mut damaged = None;
        let wanted = match name {
            // 2.5 F11, C6: known part used, surplus kept apart; Exact.
            "tempo of 4 bytes (longer than defined)" => {
                Wanted { faults: vec![], tracks: vec![vec![meta(0, 0x51, &[7, 0xA1, 0x20, 9]), end(0)]], certain: true }
            }
            // 2.5 F12: Exact up to 4 bytes.
            "delta time with a leading 80" => Wanted {
                faults: vec![],
                tracks: vec![vec![channel(5, &[0x90, 60, 100]), channel(14, &[0x80, 60, 0]), end(14)]],
                certain: true,
            },
            // 2.5 F21: F0 without an end is given as open, Repaired. No later part comes, so nothing was
            // interrupted in the sense of F20.
            "SysEx in parts broken by a note" => Wanted {
                faults: vec![(Kind::SysExOpen, Repaired)],
                tracks: vec![vec![sysex(0, 0xF0, &[0x43, 1]), channel(0, &[0x90, 60, 100]), channel(9, &[0x80, 60, 0]), end(9)]],
                certain: true,
            },
            // 2.5 F21.
            "SysEx in parts never ended" => one((Kind::SysExOpen, Repaired), sysex(0, 0xF0, &[0x43, 1])),
            // 2.5 F15.
            "tempo in the second track of format 1" => two(
                (Kind::TempoOutsideFirstTrack, Repaired),
                [vec![meta(0, 0x51, &[7, 0xA1, 0x20])], note_and_end()].concat(),
            ),
            // 2.5, row "FF 00, 02, 03, 54, 09 not at their place": value kept where it stands, Repaired.
            "track name after the first note" => Wanted {
                faults: vec![(Kind::MetaMisplaced, Repaired)],
                tracks: vec![[note(0), vec![meta(96, 3, b"a"), end(96)]].concat()],
                certain: true,
            },
            // The same row; section 6 puts FF 02 into the first track.
            "copyright in the second track" => {
                two((Kind::MetaMisplaced, Repaired), [vec![meta(0, 2, b"a")], note_and_end()].concat())
            }
            // C7: Repaired for the key; 2.3: Damaged with its bytes and the reason.
            "key signature of 9 sharps" => {
                damaged = Some((DamageReason::KeySignature, vec![0xFF, 0x59, 2, 9, 0]));
                one((Kind::KeySignatureImpossible, Repaired), meta(0, 0x59, &[9, 0]))
            }
            "key signature, mode 2" => {
                damaged = Some((DamageReason::KeySignature, vec![0xFF, 0x59, 2, 0, 2]));
                one((Kind::KeySignatureImpossible, Repaired), meta(0, 0x59, &[0, 2]))
            }
            // 2.5 F19.
            "tempo 0" => {
                damaged = Some((DamageReason::TempoZero, vec![0xFF, 0x51, 3, 0, 0, 0]));
                one((Kind::TempoZero, Uncertain), meta(0, 0x51, &[0, 0, 0]))
            }
            // 2.5 U7; C7: Uncertain for the time signature.
            "time signature 0/4" => {
                damaged = Some((DamageReason::TimeSignature, vec![0xFF, 0x58, 4, 0, 2, 24, 8]));
                one((Kind::TimeSignatureImpossible, Uncertain), meta(0, 0x58, &[0, 2, 24, 8]))
            }
            // 2.5 F10: above 15 Damaged, Repaired.
            "channel prefix 200" => {
                damaged = Some((DamageReason::ChannelPrefix, vec![0xFF, 0x20, 1, 200]));
                one((Kind::ChannelPrefixImpossible, Repaired), meta(0, 0x20, &[200]))
            }
            // 2.4, "harmless": a meta type above 7F, kept raw. The level is stated nowhere.
            "meta type 80" => {
                damaged = Some((DamageReason::MetaType, vec![0xFF, 0x80, 1, 1]));
                one((Kind::MetaTypeImpossible, Repaired), meta(0, 0x80, &[1]))
            }
            _ => panic!("nothing is stated for {name}"),
        };
        for accept in [Habits::NONE, common::every_habit()] {
            let reading = open(&bytes, accept);
            expect_faults(name, &reading, &wanted.faults);
            assert!(!common::noticed(&reading), "{name}: harmless, but {:?}", reading.report.findings());
            assert_eq!(content(&reading), wanted.tracks, "{name}");
            let mut found = None;
            for event in common::all_events(&reading) {
                assert!(event.tick().certain, "{name}: {event:?}");
                if let What::Damaged(reason, bytes) = &event.what {
                    let level = wanted.faults[0].1;
                    assert_eq!(event.level(), level, "{name}: 2.1, the level of an event is that of the finding that touches it");
                    found = Some((*reason, bytes.clone()));
                } else {
                    assert!(event.level() <= Level::Repaired, "{name}: {event:?}");
                }
            }
            assert_eq!(found, damaged, "{name}");
        }
    }
}

#[test]
fn damaged_files() {
    use FindingKind::{self as Kind, Habit as Breach};
    use Level::{Lost, Repaired, Uncertain};

    let files = files::bad();
    assert_eq!(files.len(), 34);
    for (name, bytes) in files {
        let first = || vec![channel(0, &[0x90, 60, 100])];
        let whole = |fault| Wanted { faults: vec![fault], tracks: vec![note_and_end()], certain: true };
        let both = |fault| Wanted { faults: vec![fault], tracks: vec![note_and_end(), note_and_end()], certain: true };
        let doubted = |fault, track| Wanted { faults: vec![fault], tracks: vec![track], certain: false };
        let wanted = match name {
            // Section 2, refused: no header (or another format, if RIFX is known by name).
            "no MThd" => {
                let refused = common::refusal(&bytes);
                assert!(matches!(refused.kind, RefusedKind::NoHeader | RefusedKind::OtherFormat(_)), "{name}");
                continue;
            }
            // Section 2, refused: empty.
            "empty file" => {
                assert!(matches!(common::refusal(&bytes).kind, RefusedKind::Empty), "{name}");
                continue;
            }
            // 2.4: MTrk directly behind the six known bytes ends the header, whatever its length says.
            "header shorter than 6" => whole((Kind::HeaderLengthWrong, Repaired)),
            // B3: a format over 2 is read as format 1, Uncertain. The bytes of the track are not touched.
            "format above 2" => whole((Kind::FormatUnknown, Uncertain)),
            // 2.5 F5, D3, D4: ticks only, no seconds; the ticks themselves are certain.
            "division 0" | "impossible SMPTE rate" | "0 ticks per frame" => whole((Kind::DivisionImpossible, Uncertain)),
            // 2.4, end of a track, case 2, "anything else": damage; building.md: a habit.
            "chunk longer than the file" => doubted((Breach(Habit::TrackLengthWrong), Uncertain), note_and_end()),
            // 2.4, end of a track: FFFFFFFF was stated, Repaired.
            "chunk of 4 GB" => whole((Kind::TrackLengthMiscounted, Repaired)),
            // 2.4, a file that was cut off: more than three bytes missing, every whole event stays certain;
            // building.md: the cut event is no other damage.
            "file cut inside a note" => Wanted { faults: vec![(Kind::FileCut, Lost)], tracks: vec![first()], certain: true },
            // The same: Repaired if no more than the End of Track is missing.
            "file cut before End of Track" => {
                Wanted { faults: vec![(Kind::FileCut, Repaired)], tracks: vec![note(0)], certain: true }
            }
            // B6, 2.5 F3; building.md: a habit, so damage when not accepted.
            "no End of Track" => doubted((Breach(Habit::EndOfTrackMissing), Uncertain), note(0)),
            // 2.4, not readable: an event that runs over the end of the track. No byte is missing by the
            // stated length, so the file does not count as cut.
            "event cut by the end of its chunk" => doubted((Kind::EventOverEnd, Lost), first()),
            // B7 (c), 2.5 F4: reads cleanly to the stated end; building.md: a habit.
            // B7 (c): there is no second End of Track behind them, so they do not read cleanly.
            "data after End of Track" => doubted((Kind::BytesAfterEndOfTrack, Lost), note_and_end()),
            // C9 (c): a wrong length that swallows events looks like this.
            "byte above 127 inside a SysEx" => {
                doubted((Breach(Habit::StatusInSysEx), Uncertain), vec![sysex(0, 0xF0, &[0x43, 0x90, 0xF7]), end(0)])
            }
            // C3: the event with its normal length.
            "data byte above 127" => doubted(
                (Breach(Habit::DataByteAbove127), Uncertain),
                vec![channel(0, &[0x90, 60, 200]), channel(9, &[0x80, 60, 0]), end(9)],
            ),
            // C2, 2.5 F2: not readable, reading stops, the rest is Lost.
            "status left out with none before" => doubted((Kind::NoStatus, Lost), vec![]),
            // C1, 2.5 F1: goes on with the last channel status; building.md: a habit.
            "status left out after a meta event" => doubted(
                (Breach(Habit::StatusLeftOutAfterMeta), Uncertain),
                [first(), vec![meta(0, 1, b"a"), channel(9, &[0x90, 60, 0]), end(9)]].concat(),
            ),
            "status left out after a SysEx" => doubted(
                (Breach(Habit::StatusLeftOutAfterSysEx), Uncertain),
                [first(), vec![sysex(0, 0xF0, &[1, 0xF7]), channel(9, &[0x90, 60, 0]), end(9)]].concat(),
            ),
            // 2.4, not readable: F4, F5.
            "status F4" => doubted((Kind::Unreadable, Lost), vec![]),
            // C4, 2.5 F6: as an event with the length it has on a cable; building.md: a habit.
            "status F8" => doubted(
                (Breach(Habit::SystemMessageAsEvent), Uncertain),
                [vec![common::system(0, &[0xF8])], first(), vec![end(0)]].concat(),
            ),
            // D1: too large a value, the tick goes on by nothing; building.md: a habit.
            "number longer than 4 bytes" => {
                doubted((Breach(Habit::DeltaTimeTooLarge), Uncertain), [first(), vec![end(0)]].concat())
            }
            // 2.4, not readable: an event that runs over the end of the track. (The table also has C9 (d) as
            // readable, "the stated length being trusted", which cannot hold here.)
            "SysEx length beyond its chunk" | "meta length of 256 MB" | "SysEx length of 256 MB" => {
                doubted((Kind::EventOverEnd, Lost), vec![])
            }
            // 2.5 F11: shorter is Damaged; tempo and time signature Uncertain. Harmless by 2.4 (C6).
            "tempo of 2 bytes" => Wanted {
                faults: vec![(Kind::MetaTooShort, Uncertain)],
                tracks: vec![vec![meta(0, 0x51, &[7, 0xA1]), end(0)]],
                certain: true,
            },
            "time signature of 1 byte" => Wanted {
                faults: vec![(Kind::MetaTooShort, Uncertain)],
                tracks: vec![vec![meta(0, 0x58, &[4]), end(0)]],
                certain: true,
            },
            // 2.4, damage, readable: it ends the track, and it ends where the length says.
            "End of Track with data" => {
                doubted((Kind::EndOfTrackLonger, Uncertain), [note(0), vec![meta(96, 0x2F, &[0])]].concat())
            }
            // B3: read as format 1, Repaired.
            "format 0 with 2 tracks" => both((Kind::FormatZeroManyTracks, Repaired)),
            // B2, 2.4: damage to the file, not to the tracks that are there.
            "fewer tracks than declared" => both((Kind::FewerTracks, Uncertain)),
            "65535 tracks declared" => whole((Kind::FewerTracks, Uncertain)),
            // B2: more than declared, Repaired.
            "more tracks than declared" => both((Kind::MoreTracks, Repaired)),
            // A8: the first file ends at the second header, Repaired.
            "second header" => whole((Kind::SecondHeader, Repaired)),
            // 2.4: Lost, unless all are 0; building.md: a habit.
            "3 stray bytes at the end" => both((Breach(Habit::LooseBytes), Lost)),
            _ => panic!("nothing is stated for {name}"),
        };

        let reading = open(&bytes, Habits::NONE);
        expect_faults(name, &reading, &wanted.faults);
        assert_eq!(content(&reading), wanted.tracks, "{name}");
        if wanted.faults.contains(&(Kind::MetaTooShort, Uncertain)) {
            // 2.4: the level is for the event alone.
            let levels = common::all_events(&reading).map(|event| (event.level(), event.tick().certain)).collect::<Vec<_>>();
            assert_eq!(levels, [(Uncertain, true), (Level::Exact, true)], "{name}");
        } else if wanted.certain {
            expect_all_certain(name, &reading);
        } else {
            expect_none_certain(name, &reading);
        }

        // Accepted, a habit is told and expected, and nothing else changes.
        for (kind, _) in &wanted.faults {
            if let Breach(habit) = kind {
                common::expect_habit(name, &bytes, *habit, &wanted.tracks);
            }
        }
    }
}

#[test]
fn impossible_headers_keep_their_bytes() {
    let find = |wanted: &str| files::bad().into_iter().find(|(name, _)| *name == wanted).unwrap().1;
    // 2.5 F5, D3, D4: no division is made up.
    for (name, division) in [("division 0", [0, 0]), ("impossible SMPTE rate", [0xEC, 40]), ("0 ticks per frame", [0xE7, 0])] {
        assert_eq!(smf(&open(&find(name), Habits::NONE)).division, Division::Unknown(division), "{name}");
    }
    assert_eq!(smf(&open(&find("format above 2"), Habits::NONE)).format, Format::Other(3));
    // B3: read as format 1; section 6 makes the change when it is written, so the model keeps what stood there.
    assert_eq!(smf(&open(&find("format 0 with 2 tracks"), Habits::NONE)).format, Format::Single);
}

/// RP-001 pp. 12 to 14, smf.md section 8: the example of the standard in both formats, compared with it byte by byte.
#[test]
fn files_of_the_standard() {
    let single = files::file(0, 96, &[&[
        0x00, 0xFF, 0x58, 0x04, 0x04, 0x02, 0x18, 0x08, 0x00, 0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20, //
        0x00, 0xC0, 0x05, 0x00, 0xC1, 0x2E, 0x00, 0xC2, 0x46, //
        0x00, 0x92, 0x30, 0x60, 0x00, 0x3C, 0x60, 0x60, 0x91, 0x43, 0x40, 0x60, 0x90, 0x4C, 0x20, //
        0x81, 0x40, 0x82, 0x30, 0x40, 0x00, 0x3C, 0x40, 0x00, 0x81, 0x43, 0x40, 0x00, 0x80, 0x4C, 0x40, //
        0x00, 0xFF, 0x2F, 0x00,
    ]]);
    assert_eq!(single[14..22], *b"MTrk\0\0\0\x3B");
    let map = [
        0x00, 0xFF, 0x58, 0x04, 0x04, 0x02, 0x18, 0x08, 0x00, 0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20, 0x83, 0x00, 0xFF, 0x2F, 0x00,
    ];
    let first = [0x00, 0xC0, 0x05, 0x81, 0x40, 0x90, 0x4C, 0x20, 0x81, 0x40, 0x4C, 0x00, 0x00, 0xFF, 0x2F, 0x00];
    let second = [0x00, 0xC1, 0x2E, 0x60, 0x91, 0x43, 0x40, 0x82, 0x20, 0x43, 0x00, 0x00, 0xFF, 0x2F, 0x00];
    let third = [
        0x00, 0xC2, 0x46, 0x00, 0x92, 0x30, 0x60, 0x00, 0x3C, 0x60, 0x83, 0x00, 0x30, 0x00, 0x00, 0x3C, 0x00, 0x00, 0xFF, 0x2F, 0x00,
    ];
    assert_eq!([map.len(), first.len(), second.len(), third.len()], [0x14, 0x10, 0x0F, 0x15]);
    let together = files::file(1, 96, &[&map, &first, &second, &third]);

    // The table of the piece: three programs, four notes, all ended at tick 384.
    let tempo_map = [meta(0, 0x58, &[4, 2, 24, 8]), meta(0, 0x51, &[7, 0xA1, 0x20])];
    let single_track = [
        &tempo_map[..],
        &[channel(0, &[0xC0, 5]), channel(0, &[0xC1, 0x2E]), channel(0, &[0xC2, 0x46])],
        &[channel(0, &[0x92, 0x30, 0x60]), channel(0, &[0x92, 0x3C, 0x60])],
        &[channel(96, &[0x91, 0x43, 0x40]), channel(192, &[0x90, 0x4C, 0x20])],
        &[channel(384, &[0x82, 0x30, 0x40]), channel(384, &[0x82, 0x3C, 0x40])],
        &[channel(384, &[0x81, 0x43, 0x40]), channel(384, &[0x80, 0x4C, 0x40]), end(384)],
    ]
    .concat();
    let four_tracks = vec![
        [&tempo_map[..], &[end(384)]].concat(),
        vec![channel(0, &[0xC0, 5]), channel(192, &[0x90, 0x4C, 0x20]), channel(384, &[0x90, 0x4C, 0]), end(384)],
        vec![channel(0, &[0xC1, 0x2E]), channel(96, &[0x91, 0x43, 0x40]), channel(384, &[0x91, 0x43, 0]), end(384)],
        vec![
            channel(0, &[0xC2, 0x46]),
            channel(0, &[0x92, 0x30, 0x60]),
            channel(0, &[0x92, 0x3C, 0x60]),
            channel(384, &[0x92, 0x30, 0]),
            channel(384, &[0x92, 0x3C, 0]),
            end(384),
        ],
    ];

    for (name, bytes, format, tracks) in [
        ("format 0", single, Format::Single, vec![single_track]),
        ("format 1", together, Format::Together, four_tracks),
    ] {
        let reading = open(&bytes, Habits::NONE);
        assert_eq!(reading.report.worst(), Level::Exact, "{name}: {:?}", reading.report.findings());
        assert_eq!(smf(&reading).format, format);
        assert_eq!(common::division_bytes(smf(&reading).division), [0, 0x60]);
        assert_eq!(content(&reading), tracks, "{name}");
        expect_all_certain(name, &reading);
    }
}

/// The time between ticks of a file with 96 ticks in a quarter note and these events.
#[track_caller]
fn times_between(events: &[u8], wanted: &[(u64, u64, Option<Duration>)]) {
    let reading = open(&files::file(0, 96, &[&files::cat(&[events, &[0, 0xFF, 0x2F, 0]])]), Habits::NONE);
    let music = smf(&reading).single_music().unwrap();
    for (from, to, time) in wanted {
        assert_eq!(music.tempo_map().time_between(*from, *to), *time, "from {from} to {to}");
    }
}

#[test]
fn time_between_two_ticks() {
    let nanos = |nanos| Some(Duration::from_nanos(nanos));
    // 120 quarter notes a minute, as no tempo is stated: a tick is 500,000,000 / 96 = 5,208,333 and 1/3 ns.
    times_between(
        &[],
        &[
            (0, 96, nanos(500_000_000)),
            (96, 288, nanos(1_000_000_000)),
            (7, 8, nanos(5_208_333)),
            (7, 9, nanos(10_416_666)),
            (7, 10, nanos(15_625_000)),
            (0, 0, Some(Duration::ZERO)),
            (77, 77, Some(Duration::ZERO)),
            (1, 0, None),
            (288, 96, None),
        ],
    );
}

#[test]
fn time_between_is_rounded_once() {
    let nanos = |nanos| Some(Duration::from_nanos(nanos));
    // 500,000 µs for a quarter note, and from tick 1 on 700,000: a tick is 5,208,333 and 1/3 ns, then 7,291,666 and 2/3.
    let tempos = files::cat(&[&files::meta(0x51, &[0x07, 0xA1, 0x20]), &[1], &files::meta(0x51, &[0x0A, 0xAE, 0x60])[1..]]);
    times_between(
        &tempos,
        &[
            (0, 1, nanos(5_208_333)),
            // The difference of the times at ticks 2 and 1, each rounded down, would be 7,291,667.
            (1, 2, nanos(7_291_666)),
            // The two thirds and the one are a whole one: each tempo rounded by itself would give 12,499,999.
            (0, 2, nanos(12_500_000)),
            (0, 97, nanos(705_208_333)),
            (1, 1, Some(Duration::ZERO)),
            (2, 0, None),
            (2, 1, None),
        ],
    );
}

#[test]
fn habits_together() {
    let set = |habits: &[Habit]| habits.iter().fold(Habits::NONE, |set, habit| set.with(*habit));
    for one in Habit::ALL {
        for other in Habit::ALL {
            let both = set(&[*one]).union(set(&[*other]));
            assert_eq!(both, set(&[*other]).union(set(&[*one])));
            for habit in Habit::ALL {
                assert_eq!(both.contains(*habit), habit == one || habit == other, "{habit:?} in {one:?} and {other:?}");
            }
        }
        let one = set(&[*one]);
        assert_eq!((one.union(one), one.union(Habits::NONE), one.union(Habits::ALL)), (one, one, Habits::ALL));
    }
    // One of them is in both.
    let one = set(&[Habit::EndOfTrackMissing, Habit::LooseBytes]);
    let other = set(&[Habit::LooseBytes, Habit::StatusInSysEx]);
    assert_eq!(one.union(other), set(&[Habit::EndOfTrackMissing, Habit::LooseBytes, Habit::StatusInSysEx]));
}

#[test]
fn habits_of_programs() {
    let wanted = [
        (Program::EzDrummer, Habit::StatusLeftOutAfterMeta),
        (Program::Midifile, Habit::DeltaTimeTooLarge),
        (Program::Mido, Habit::SystemMessageAsEvent),
        (Program::OcamlMm, Habit::EndOfTrackMissing),
        (Program::Opends, Habit::EventsAfterEndOfTrack),
        (Program::PrettyMidi, Habit::DeltaTimeTooLarge),
        (Program::Xmi2Mid, Habit::TrackLengthWrong),
    ];
    assert!(Program::ALL.iter().eq(wanted.iter().map(|(program, _)| program)));
    for (program, habit) in wanted {
        assert_eq!(program.habits(), Habits::NONE.with(habit), "{program:?}");
        assert!(program.source().starts_with("https://"), "{program:?}: {}", program.source());
    }
}

#[test]
fn short_truncated_utf8_and_marked_macbinary_refusals() {
    use midi_format::read::{FileKind, OtherFormat, RefusedKind, kind};
    for bytes in [&[0xC3_u8][..], &[0xF0, 0x90, 0x80]] {
        assert_eq!(read(bytes, &ReadOptions::new(1000)).unwrap_err().kind, RefusedKind::NoHeader);
        assert_eq!(kind(bytes), None);
    }
    // ZIP magic at byte 0 with a fake MThd at offset 128: `kind` and `read` must agree on `OtherFormat::Zip`.
    let mut zip_with_mthd = vec![0_u8; 160];
    zip_with_mthd[..4].copy_from_slice(b"PK\x03\x04");
    zip_with_mthd[128..142].copy_from_slice(b"MThd\0\0\0\x06\0\0\0\x01\0\x60");
    assert_eq!(read(&zip_with_mthd, &ReadOptions::new(1000)).unwrap_err().kind, RefusedKind::OtherFormat(OtherFormat::Zip));
    assert_eq!(kind(&zip_with_mthd), Some(FileKind::Other(OtherFormat::Zip)));
}

#[test]
fn tempos_a_b_b_at_same_tick_marks_winner_uncertain_and_orders_places() {
    let t0 = b"\0\xFF\x51\x03\x07\xA1\x20\0\xFF\x2F\0";
    let t1 = b"\0\xFF\x51\x03\x06\x1A\x80\0\xFF\x2F\0";
    let t2 = b"\0\xFF\x51\x03\x06\x1A\x80\0\xFF\x2F\0";
    let mut bytes = b"MThd\0\0\0\x06\0\x01\0\x03\0\x60".to_vec();
    for track in [t0, t1, t2] {
        bytes.extend_from_slice(b"MTrk");
        bytes.extend_from_slice(&(track.len() as u32).to_be_bytes());
        bytes.extend_from_slice(track);
    }
    let reading = read(&bytes, &ReadOptions::new(1000)).unwrap();
    let smf = reading.as_standard().unwrap();
    // Winning B in track 2 must be Uncertain because it differed from A in track 0 at the same tick.
    assert_eq!(smf.tracks[2].events[0].level(), Level::Uncertain);
    let twice = reading.report.findings().iter().find(|f| f.kind == FindingKind::TempoTwice).unwrap();
    let starts: Vec<u32> = twice.places().iter().map(|p| p.bytes.start).collect();
    assert!(starts.windows(2).all(|w| w[0] < w[1]), "{starts:?}");
}
