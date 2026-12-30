//! From a Standard MIDI File to a clip and back: a test for each row of the table in section 7 of the specification, then
//! both ways one behind the other, by hand, by chance and on real files.
//!
//! The expected packets are worked out by hand from M2-104 (sections 7.4 and 7.5, Appendix D) and M2-115.
#![cfg(feature = "alloc")]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]
#![allow(clippy::disallowed_types, clippy::precedence, clippy::type_complexity)]

mod common;
mod survey;

use std::{
    collections::{BTreeMap, BTreeSet},
    hint::black_box,
    num::{NonZeroU16, NonZeroU32},
    path::Path,
    sync::LazyLock,
    time::{Duration, Instant},
};

use midi_format::{
    clip::{Clip, ClipMessage, ClipPlace},
    convert::{Groups, ToClip, ToSmf},
    habit::Habits,
    message::packet::Packet,
    music::{Half, NoteEnd},
    read::{Content, ReadOptions, read},
    report::Level,
    smf::{
        Division, Event, Format, Meta, Smf, TextKind, What,
        edit::{EditError, OpenEnd},
        write::{
            At, Change, ChangeKind, EventPlace, LeftOut, NoLetter, Refusal, Rounding, Why,
            WriteError, WriteOptions,
        },
    },
    text::Encoding,
    translate::Loss,
    value::Group,
};
use survey::files::{self, EOT, NOTE, Rng, cat, file, meta, mutate, one};

// ------------------------------------------------------------------------------------------ helpers

const DEFAULT: ToClip<'_> = ToClip::new();
const COARSE: ToSmf = ToSmf::new();
const FINE: ToSmf = COARSE.with_fine_velocity(true);
const LENIENT: ToClip<'_> = DEFAULT.with_prefer(Encoding::Windows1252);
const WRITING: WriteOptions = WriteOptions::new().with_bridge_gaps(true);

/// The start that a file has which states nothing: 120 a minute, 4/4, a click on each quarter, in group 0.
const TEMPO: (u64, &[u32]) = (0, &[0xD010_0000, 50_000_000, 0, 0]);
const METER: (u64, &[u32]) = (0, &[0xD010_0001, 0x0402_0800, 0, 0]);
const CLICK: (u64, &[u32]) = (0, &[0xD010_0002, 0x1804_0000, 0, 0]);

fn smf(bytes: &[u8]) -> Smf {
    match common::open(bytes, Habits::NONE).content {
        Content::Standard(smf) => smf,
        _ => panic!("no Standard MIDI File"),
    }
}

/// A file with a tempo and a meter at its start, so that nothing is written for them.
fn stated(body: &[u8]) -> Vec<u8> {
    one(&cat(&[
        &meta(0x51, &[7, 0xA1, 0x20]),
        &meta(0x58, &[4, 2, 24, 8]),
        body,
    ]))
}

/// The number of the first event of the body of [`stated`].
const BODY: usize = 2;

fn at(track: usize, event: usize) -> At {
    At::Event(EventPlace { track, event })
}

fn change(at: At, kind: ChangeKind) -> Change {
    Change { at, kind }
}

fn refusals<T: std::fmt::Debug>(result: Result<T, WriteError>) -> Vec<(At, Why)> {
    match result {
        Err(WriteError::Refused(refusals)) => refusals
            .iter()
            .map(|Refusal { at, why }| (*at, *why))
            .collect(),
        other => panic!("not refused: {other:?}"),
    }
}

/// All events of a clip behind its start, as ticks and words.
fn words(clip: &Clip) -> Vec<(u64, Vec<u32>)> {
    assert!(clip.profiles.is_empty() && clip.before.is_empty() && clip.after_end.is_empty());
    let words = |message: &ClipMessage| {
        message
            .packets()
            .iter()
            .flat_map(|packet| packet.words().to_vec())
            .collect()
    };
    clip.after
        .iter()
        .map(|event| (event.tick().at, words(&event.message)))
        .collect()
}

fn owned(events: &[(u64, &[u32])]) -> Vec<(u64, Vec<u32>)> {
    events
        .iter()
        .map(|(tick, words)| (*tick, words.to_vec()))
        .collect()
}

/// What the body of a file with tempo and meter becomes, without those.
fn body_as_clip(body: &[u8]) -> (Vec<(u64, Vec<u32>)>, Vec<Change>) {
    let (clip, changes) = smf(&stated(body)).to_clip(&DEFAULT).unwrap();
    let words = words(&clip);
    assert_eq!(words[..3], owned(&[TEMPO, METER, CLICK]));
    (words[3..].to_vec(), changes)
}

/// A clip with 480 ticks in a quarter note and these packets, each a message.
fn clip(events: &[(u64, &[u32])]) -> Clip {
    clip_with(480, events)
}

fn clip_with(quarter: u16, events: &[(u64, &[u32])]) -> Clip {
    let mut clip = Clip::new(NonZeroU16::new(quarter).unwrap());
    let mut adding = clip.add_after();
    for (tick, words) in events {
        adding.message(*tick, message(words)).unwrap();
    }
    adding.done().unwrap();
    clip
}

fn message(words: &[u32]) -> ClipMessage {
    let mut packets = Vec::new();
    let mut rest = words;
    while !rest.is_empty() {
        let size = match rest[0] >> 28 {
            0..=2 => 1,
            3 | 4 => 2,
            _ => 4,
        };
        packets.push(Packet::from_words(&rest[..size]).unwrap().0);
        rest = &rest[size..];
    }
    ClipMessage::new(&packets).unwrap()
}

/// All tracks of a file as ticks and bytes; new lyrics as if they were written in UTF-8.
fn tracks(smf: &Smf) -> Vec<Vec<common::Told>> {
    let told = |event: &Event| match &event.what {
        What::NewLyric(text) => common::meta(event.tick().at, 5, text.as_bytes()),
        what => (event.tick().at, common::raw(what)),
    };
    smf.tracks
        .iter()
        .map(|track| track.events.iter().map(told).collect())
        .collect()
}

/// The first track that a clip with 120 a minute, 4/4 and a click on each quarter gives.
fn first_track(end: u64) -> Vec<common::Told> {
    vec![
        common::meta(0, 0x51, &[7, 0xA1, 0x20]),
        common::meta(0, 0x58, &[4, 2, 24, 8]),
        common::end(end),
    ]
}

/// What a clip with tempo, meter and these events becomes in the track of group 0.
fn body_as_smf(events: &[(u64, &[u32])], options: ToSmf) -> (Vec<common::Told>, Vec<Change>) {
    let (smf, changes) = clip(&[&[TEMPO, METER, CLICK], events].concat())
        .to_smf(&options)
        .unwrap();
    let mut tracks = tracks(&smf);
    let end = events.last().map_or(0, |last| last.0);
    assert_eq!(tracks[0], first_track(end));
    assert!(tracks.len() <= 2);
    let mut track = if tracks.len() == 2 {
        tracks.remove(1)
    } else {
        vec![common::end(end)]
    };
    assert_eq!(track.pop(), Some(common::end(end)));
    (track, changes)
}

/// The place of an event of [`body_as_smf`].
fn after(event: usize) -> At {
    At::Clip(ClipPlace::After(3 + event))
}

// ------------------------------------------------------------------------------------------ the table, to a clip

#[test]
fn a_file_that_states_nothing_gets_what_the_standard_sets() {
    // RP-001: 120 quarter notes a minute and 4/4 where the file says nothing; a clip has no such default (C6).
    let (clip, changes) = smf(&one(NOTE)).to_clip(&DEFAULT).unwrap();
    // 100 of 127 is C924 in 16 bits: 100 << 9 is C800, and the low six bits 100100 again behind it, 924 >> 0 of 9 bits.
    let (on, off): (&[u32], &[u32]) = (&[0x4090_3C00, 0xC924_0000], &[0x4080_3C00, 0x8000_0000]);
    assert_eq!(
        words(&clip),
        owned(&[TEMPO, METER, CLICK, (0, on), (96, off)])
    );
    assert_eq!(changes, [change(At::File, ChangeKind::StateWritten); 2]);
    assert_eq!(
        (
            clip.ticks_per_quarter,
            clip.start.unwrap().at,
            clip.end.unwrap().at
        ),
        (NonZeroU16::new(480), 0, 96)
    );
    check_written(clip);
}

#[test]
fn tempo_meter_and_key_go_to_every_group_that_plays() {
    let conductor = cat(&[
        &meta(0x51, &[9, 0x27, 0xC0]),
        &meta(0x58, &[6, 3, 36, 8]),
        &meta(0x59, &[0xFD, 1]),
        EOT,
    ]);
    let first = cat(&[NOTE, EOT]);
    let third = cat(&[&meta(0x21, &[2]), NOTE, EOT]);
    let (clip, changes) = smf(&file(1, 480, &[&conductor, &first, &third]))
        .to_clip(&DEFAULT)
        .unwrap();
    // 600,000 µs are 60,000,000 units of 10 ns. Three flats in minor: C, which is 3 in table 12 of M2-104, and -3 is D.
    let wanted: [(u64, &[u32]); 12] = [
        (0, &[0xD010_0000, 60_000_000, 0, 0]),
        (0, &[0xD210_0000, 60_000_000, 0, 0]),
        (0, &[0xD010_0001, 0x0603_0800, 0, 0]),
        (0, &[0xD210_0001, 0x0603_0800, 0, 0]),
        (0, &[0xD010_0002, 0x2406_0000, 0, 0]),
        (0, &[0xD210_0002, 0x2406_0000, 0, 0]),
        (0, &[0xD010_0005, 0xD300_0000, 0, 0]),
        (0, &[0xD210_0005, 0xD300_0000, 0, 0]),
        (0, &[0x4090_3C00, 0xC924_0000]),
        (0, &[0x4290_3C00, 0xC924_0000]),
        (96, &[0x4080_3C00, 0x8000_0000]),
        (96, &[0x4280_3C00, 0x8000_0000]),
    ];
    assert_eq!((words(&clip), changes), (owned(&wanted), vec![]));
    check_written(clip);
}

#[test]
fn names_and_marks_without_a_counterpart_are_listed() {
    let texts = [4, 6, 7, 8, 9, 10, 15]
        .iter()
        .flat_map(|kind| meta(*kind, b"abc"))
        .collect::<Vec<_>>();
    let others = [
        meta(0x54, &[0x21, 2, 3, 4, 5]),
        meta(0x7F, &[0x41, 1]),
        meta(0x60, &[1]),
        meta(0x3C, &[1]),
    ]
    .concat();
    let body = cat(&[&meta(0, &[0, 7]), &texts, &others]);
    let smf = smf(&stated(&body));
    // XMF patch types (60) stand in XMF files only; the rest is of this file.
    let (clip, changes) = smf.to_clip(&DEFAULT).unwrap();
    assert_eq!(words(&clip), owned(&[TEMPO, METER, CLICK]));
    assert_eq!(
        changes,
        (0..12)
            .map(|event| change(at(0, BODY + event), ChangeKind::NotCarried))
            .collect::<Vec<_>>()
    );
}

#[test]
fn the_name_of_the_sequence_is_that_of_the_clip() {
    let first = cat(&[
        &meta(3, b"Song"),
        &meta(3, b"again"),
        &meta(2, b"(C) 2026 me"),
        &meta(1, b"hello"),
        EOT,
    ]);
    let second = cat(&[&meta(3, b"left"), NOTE, EOT]);
    let (clip, changes) = smf(&file(1, 480, &[&first, &second]))
        .to_clip(&DEFAULT)
        .unwrap();
    assert_eq!(clip.clip_name().unwrap().unwrap(), b"Song");
    let texts = &words(&clip)[3..6];
    // Banks and statuses of section 7.5.9: 01 03 the clip, 01 04 the copyright, 01 00 any other text.
    let wanted: [(u64, &[u32]); 3] = [
        (0, &[0xD010_0103, 0x536F_6E67, 0, 0]),
        (0, &[0xD010_0104, 0x2843_2920, 0x3230_3236, 0x206D_6500]),
        (0, &[0xD010_0100, 0x6865_6C6C, 0x6F00_0000, 0]),
    ];
    assert_eq!(texts, owned(&wanted));
    let listed = [at(0, 1), at(1, 0)].map(|at| change(at, ChangeKind::NotCarried));
    assert_eq!(changes[2..], listed);
}

#[test]
fn a_velocity_takes_controller_88_with_it() {
    // 100 and 33 are 14 bits, 12833; 16 bits of them by M2-115: 12833 << 2 = C884, and behind it the high bits of the low 13
    // (1001000100001) again: 10.
    let (packets, changes) = body_as_clip(&[0, 0xB0, 88, 33, 0, 0x90, 60, 100, 9, 0x80, 60, 64]);
    assert_eq!(
        packets,
        owned(&[
            (0, &[0x4090_3C00, 0xC886_0000]),
            (9, &[0x4080_3C00, 0x8000_0000])
        ])
    );
    assert_eq!(changes, []);
}

#[test]
fn values_grow_and_fine_controllers_stay_two() {
    let body = [
        0, 0xB0, 7, 64, 0, 0xB0, 39, 1, 0, 0xE0, 0, 96, 0, 0xA0, 60, 1, 0, 0xD0, 127, 0, 0xB0, 0,
        1, 0, 0xB0, 32, 2, 0, 0xC0, 5,
    ];
    let (packets, changes) = body_as_clip(&body);
    // The bend of 12288 is C0020010, as in the second table of translation.md section 3.
    let wanted: [(u64, &[u32]); 6] = [
        (0, &[0x40B0_0700, 0x8000_0000]),
        (0, &[0x40B0_2700, 0x0200_0000]),
        (0, &[0x40E0_0000, 0xC002_0010]),
        (0, &[0x40A0_3C00, 0x0200_0000]),
        (0, &[0x40D0_0000, 0xFFFF_FFFF]),
        (0, &[0x40C0_0001, 0x0500_0102]),
    ];
    assert_eq!((packets, changes), (owned(&wanted), vec![]));
}

#[test]
fn a_parameter_without_its_low_half_stays_at_its_tick() {
    // Bend range 12: controllers 101, 100, 6, and at a later tick a volume.
    let (packets, changes) = body_as_clip(&[
        5, 0xB0, 101, 0, 0, 0xB0, 100, 0, 0, 0xB0, 6, 12, 9, 0xB0, 7, 0,
    ]);
    assert_eq!(
        packets,
        owned(&[(5, &[0x4020_0000, 0x1800_0000]), (14, &[0x40B0_0700, 0])])
    );
    assert_eq!(changes, []);
    // The same at the end of the piece.
    let (packets, _) = body_as_clip(&[5, 0xB0, 101, 0, 0, 0xB0, 100, 0, 0, 0xB0, 6, 12]);
    assert_eq!(packets, owned(&[(5, &[0x4020_0000, 0x1800_0000])]));
}

#[test]
fn a_step_is_sent_with_the_value_behind_it() {
    // Bend range 2 semitones 0 cents, then 96: RP-018 steps by one cent, 2 << 7 | 1 in 14 bits, 0x101 << 18 in 32.
    let body = [
        0, 0xB0, 101, 0, 0, 0xB0, 100, 0, 0, 0xB0, 6, 2, 0, 0xB0, 38, 0, 3, 0xB0, 96, 0, 0, 0xB0,
        100, 1, 0, 0xB0, 97, 0,
    ];
    let (packets, changes) = body_as_clip(&body);
    let wanted: [(u64, &[u32]); 4] = [
        (0, &[0x4020_0000, 0x0400_0000]),
        (3, &[0x40B0_6000, 0]),
        (3, &[0x4020_0000, 0x0404_0000]),
        (3, &[0x40B0_6100, 0]),
    ];
    assert_eq!(packets, owned(&wanted));
    // Nothing says what the parameter 0 1 was set to, so its number is of no use.
    let listed = [
        change(at(0, BODY + 4), ChangeKind::Stepped),
        change(at(0, BODY + 5), ChangeKind::NotCarried),
        change(
            at(0, BODY + 6),
            ChangeKind::Translated(Loss::StepFromUnknown),
        ),
    ];
    assert_eq!(changes, listed);
}

#[test]
fn parts_of_messages_that_never_come_are_listed() {
    let listed = |body: &[u8], events: &[usize]| {
        let (packets, changes) = body_as_clip(body);
        assert_eq!(
            changes,
            events
                .iter()
                .map(|event| change(at(0, BODY + event), ChangeKind::NotCarried))
                .collect::<Vec<_>>()
        );
        packets.len()
    };
    // A bank that another replaces, and one behind the last program.
    let banks = [
        0, 0xB0, 0, 1, 0, 0xB0, 32, 1, 0, 0xB0, 0, 2, 0, 0xC0, 5, 0, 0xB0, 0, 3,
    ];
    assert_eq!(listed(&banks, &[0, 4]), 1);
    // Numbers of both kinds without a value, and the null, which only ends a choice.
    let numbers = [
        0, 0xB0, 99, 1, 0, 0xB0, 98, 2, 0, 0xB0, 101, 0, 0, 0xB0, 100, 0, 0, 0xB0, 6, 2, 0, 0xB0,
        101, 127, 0, 0xB0, 100, 127,
    ];
    assert_eq!(listed(&numbers, &[0, 1]), 1);
    // Velocity 0 ends the note, whatever 88 says (CA-031); and one behind the last note.
    let fine = [
        0, 0x90, 60, 100, 0, 0xB0, 88, 1, 0, 0x90, 60, 0, 0, 0xB0, 88, 2,
    ];
    assert_eq!(listed(&fine, &[1, 3]), 2);
    // A System Reset sets the bank back, so the program has none.
    assert_eq!(
        listed(
            &[0, 0xB0, 0, 1, 0, 0xB0, 32, 1, 0, 0xF7, 1, 0xFF, 0, 0xC0, 5],
            &[0, 1]
        ),
        2
    );
}

#[test]
fn a_bank_with_one_half_is_listed() {
    let (packets, changes) = body_as_clip(&[0, 0xB0, 0, 1, 0, 0xC0, 5]);
    assert_eq!(packets, owned(&[(0, &[0x40C0_0001, 0x0500_0100])]));
    assert_eq!(
        changes,
        [change(
            at(0, BODY + 1),
            ChangeKind::Translated(Loss::BankHalf { missing: Half::Low })
        )]
    );
}

/// Table 12 of M2-104: A = 1 to G = 7. The keys by sharps from -7 to 7.
const MAJOR: &str = "CGDAEBFCGDAEBFC";
const MINOR: &str = "AEBFCGDAEBFCGDA";

#[test]
fn a_key_signature_becomes_its_tonic_and_back() {
    for (minor, row) in [(0, MAJOR), (1, MINOR)] {
        for (sharps, letter) in (-7_i8..).zip(row.bytes()) {
            let (packets, changes) = body_as_clip(&meta(0x59, &[sharps.cast_unsigned(), minor]));
            let bits =
                u32::from(sharps.cast_unsigned() & 0x0F) << 28 | u32::from(letter - b'@') << 24;
            assert_eq!(
                (packets, changes),
                (owned(&[(0, &[0xD010_0005, bits, 0, 0])]), vec![]),
                "{sharps} {minor}"
            );
            let (track, changes) = body_as_smf(&[(0, &[0xD010_0005, bits, 0, 0])], COARSE);
            assert_eq!(
                (track, changes),
                (
                    vec![common::meta(0, 0x59, &[sharps.cast_unsigned(), minor])],
                    vec![]
                ),
                "{sharps} {minor}"
            );
        }
    }
    // D in C major is dorian; and nothing known of it; and no usual signature.
    for bits in [0x0400_0000, 0x0000_0000, 0x8300_0000] {
        let (track, changes) = body_as_smf(&[(0, &[0xD010_0005, bits, 0, 0])], COARSE);
        assert_eq!(
            (track, changes),
            (vec![], vec![change(after(0), ChangeKind::NotCarried)])
        );
    }
}

#[test]
fn a_meter_over_1_is_listed() {
    let body = cat(&[
        &meta(0x51, &[7, 0xA1, 0x20]),
        &meta(0x58, &[3, 0, 24, 8]),
        NOTE,
    ]);
    let (clip, changes) = smf(&one(&body)).to_clip(&DEFAULT).unwrap();
    assert_eq!(words(&clip)[..1], owned(&[TEMPO]));
    assert_eq!(words(&clip).len(), 3);
    assert_eq!(changes, [change(at(0, 1), ChangeKind::NotCarried)]);
}

#[test]
fn a_division_in_frames_keeps_all_times() {
    // The rate byte, frames in a nominal second, and the length of that second in units of 10 ns.
    for (rate, frames, second) in [
        (0xE8, 24, 100_000_000),
        (0xE7, 25, 100_000_000),
        (0xE3, 30, 100_100_000),
        (0xE2, 30, 100_000_000),
    ] {
        for ticks in [1_u8, 4, 80, 255] {
            let note = &[0x83, 0x61, 0x90, 60, 100, 0xBE, 0x37, 0x80, 60, 64];
            let body = cat(&[
                &meta(0x51, &[1, 2, 3]),
                &meta(0x58, &[3, 2, 24, 8]),
                &meta(0x59, &[0, 0]),
                note,
            ]);
            let smf = smf(&file(
                0,
                u16::from_be_bytes([rate, ticks]),
                &[&cat(&[&body, EOT])],
            ));
            let (clip, changes) = smf.to_clip(&DEFAULT).unwrap();
            let quarter = u16::from(ticks) * frames;
            assert_eq!(clip.ticks_per_quarter, NonZeroU16::new(quarter));
            let events = words(&clip);
            assert_eq!(events[0], (0, vec![0xD010_0000, second, 0, 0]));
            assert_eq!(
                events[1..].iter().map(|event| event.0).collect::<Vec<_>>(),
                [0, 0x1E1, 0x1E1 + 0x1F37]
            );
            assert_eq!(
                changes,
                [0, 1].map(|event| change(at(0, event), ChangeKind::NotCarried))
            );
            // Ticks times the length of a quarter, over its ticks, is the time by the division in frames.
            let music = &smf.music().unwrap()[0];
            for tick in [0x1E1_u64, 0x1E1 + 0x1F37] {
                let seconds = music.tempo_map().seconds_at(tick).unwrap();
                let (above, below) = (
                    u128::from(tick) * u128::from(second),
                    u128::from(quarter) * 100_000_000,
                );
                assert_eq!(
                    seconds.numerator() * below,
                    above * u128::from(seconds.denominator().get())
                );
            }
            check_written(clip);
        }
    }
}

#[test]
fn a_tempo_off_the_clock_and_a_meter_off_the_bar_are_listed() {
    // 480 ticks: a clock is 20 ticks, a bar of 4/4 1920.
    let body = [
        &[20],
        &meta(0x51, &[6, 0, 0])[1..],
        &[1],
        &meta(0x51, &[7, 0, 0])[1..],
        &[4],
        &meta(0x58, &[3, 2, 24, 8])[1..],
        &[0x8E, 0x67],
        &meta(0x58, &[2, 2, 24, 8])[1..],
    ]
    .concat();
    let smf = smf(&stated(&body));
    let ticks = smf.tracks[0]
        .events
        .iter()
        .map(|event| event.tick().at)
        .collect::<Vec<_>>();
    // From the meter 3/4 at 25 on a bar has 1440 ticks, so there is a line at 1465, and none at 1920.
    assert_eq!(ticks[2..6], [20, 21, 25, 25 + 0x767]);
    let (mut clip, changes) = smf.to_clip(&DEFAULT).unwrap();
    let listed = [
        change(at(0, 3), ChangeKind::OffClock),
        change(at(0, 4), ChangeKind::OffBar),
        change(at(0, 5), ChangeKind::OffBar),
    ];
    assert_eq!(changes, listed);
    let refused = refusals(clip.write())
        .iter()
        .map(|(_, why)| *why)
        .collect::<Vec<_>>();
    assert_eq!(
        refused,
        [Why::TempoOffClock, Why::MeterOffBar, Why::MeterOffBar]
    );
    assert!(!clip.settle_places().unwrap().is_empty());
    check_written(clip);
}

#[test]
fn an_exclusive_message_in_parts_becomes_one() {
    let body = [
        5, 0xF0, 3, 0x43, 0x12, 0, 0x81, 0x48, 0xF7, 2, 0x43, 0x12, 0, 0xF7, 2, 0, 0xF7, 1, 0xF0,
        5, 0x7E, 0x7F, 9, 1, 0xF7, 0, 0xF0, 1, 0xF7, 0, 0xF0, 2, 0x43, 1,
    ];
    let mut file = smf(&stated(&body));
    // The last one has no end; a reader is not certain of it.
    let _ = file.settle();
    let (clip, changes) = file.to_clip(&DEFAULT).unwrap();
    let wanted: [(u64, &[u32]); 3] = [
        (5, &[0x3006_4312, 0x0043_1200]),
        (206, &[0x3004_7E7F, 0x0901_0000]),
        (206, &[0x3002_4301, 0]),
    ];
    assert_eq!(words(&clip)[3..], owned(&wanted));
    let listed = [
        change(at(0, 3), ChangeKind::Moved { track: 0, tick: 5 }),
        change(at(0, 4), ChangeKind::Moved { track: 0, tick: 5 }),
        change(at(0, 6), ChangeKind::Translated(Loss::SysExEmpty)),
        change(at(0, 7), ChangeKind::SysExClosed),
    ];
    assert_eq!(changes, listed);
    check_written(clip);
}

#[test]
fn escapes_are_carried_if_they_are_a_system_message() {
    // Song select 1, a clock, a song position; then what is no whole message, two of them, an undefined status, and a note.
    let body = [
        0, 0xF7, 2, 0xF3, 1, 0, 0xF7, 1, 0xF8, 0, 0xF7, 3, 0xF2, 1, 2, 0, 0xF7, 1, 0x41, 0, 0xF7,
        2, 0xF8, 0xF8, 0, 0xF7, 1, 0xF4, 0, 0xF7, 3, 0x90, 60, 100, 0, 0xF7, 2, 0xF8, 0,
    ];
    let (packets, changes) = body_as_clip(&body);
    assert_eq!(
        packets,
        owned(&[
            (0, &[0x10F3_0100]),
            (0, &[0x10F8_0000]),
            (0, &[0x10F2_0102])
        ])
    );
    let kinds = [
        ChangeKind::NotCarried,
        ChangeKind::NotCarried,
        ChangeKind::Translated(Loss::UndefinedStatus),
        ChangeKind::NotCarried,
        ChangeKind::NotCarried,
    ];
    assert_eq!(
        changes,
        (5..)
            .zip(kinds)
            .map(|(event, kind)| change(at(0, event), kind))
            .collect::<Vec<_>>()
    );
    // And back.
    let (track, changes) = body_as_smf(
        &[
            (0, &[0x10F3_0100]),
            (0, &[0x10F8_0000]),
            (0, &[0x10F2_0102]),
        ],
        COARSE,
    );
    assert_eq!(
        track,
        [&[0xF3, 1][..], &[0xF8], &[0xF2, 1, 2]].map(|bytes| common::sysex(0, 0xF7, bytes))
    );
    assert_eq!(changes, []);
}

#[test]
fn an_escape_that_is_lost_is_listed_once() {
    // It would go to each group that plays its port: three tracks of one port, each with a group of its own.
    let track = |escape: &[u8]| cat(&[escape, NOTE, EOT]);
    let smf = smf(&file(
        1,
        480,
        &[&track(&[0, 0xF7, 1, 0xF4]), &track(&[]), &track(&[])],
    ));
    let groups = [0, 1, 2].map(|group| Group::new(group).unwrap());
    let (_, changes) = smf.to_clip(&of_tracks(&groups)).unwrap();
    let lost: Vec<_> = changes
        .into_iter()
        .filter(|change| matches!(change.kind, ChangeKind::Translated(_)))
        .collect();
    assert_eq!(
        lost,
        [change(
            at(0, 0),
            ChangeKind::Translated(Loss::UndefinedStatus)
        )]
    );
}

#[test]
fn exclusive_messages_that_no_clip_may_hold_are_listed() {
    // A Property Exchange inquiry (MIDI-CI 34), and a message without a whole manufacturer number.
    let exchange = [
        &[0, 0xF0, 21, 0x7E, 0x7F, 0x0D, 0x34, 2][..],
        &[1; 8],
        &[0; 7],
        &[0xF7],
    ]
    .concat();
    let (packets, changes) = body_as_clip(&cat(&[&exchange, &[0, 0xF0, 3, 0, 1, 0xF7]]));
    assert_eq!(packets, []);
    assert_eq!(
        changes,
        [0, 1].map(|event| change(at(0, BODY + event), ChangeKind::NotCarried))
    );
}

#[test]
fn what_stands_beside_and_behind_the_music_is_listed() {
    let mut bytes = files::head(1, 1, 480);
    bytes.extend(files::chunk(b"XFIH", &[1, 2, 3]));
    let track = cat(&[
        &meta(0x51, &[7, 0xA1, 0x20]),
        &meta(0x58, &[4, 2, 24, 8]),
        &[0, 0xFF, 0x51, 4, 7, 0xA1, 0x20, 9],
        EOT,
        NOTE,
        EOT,
    ]);
    bytes.extend(files::chunk(b"MTrk", &track));
    // A reader is not certain of a file that goes on behind its end.
    let mut smf = smf(&bytes);
    let _ = smf.settle();
    let (clip, changes) = smf.to_clip(&DEFAULT).unwrap();
    assert_eq!(words(&clip).len(), 4);
    let behind = |event, why| {
        change(
            At::AfterEnd(EventPlace { track: 0, event }),
            ChangeKind::LeftOut(why),
        )
    };
    let listed = [
        change(at(0, 2), ChangeKind::SurplusLeftOut),
        behind(0, LeftOut::BehindEndOfTrack),
        behind(1, LeftOut::BehindEndOfTrack),
        behind(2, LeftOut::SecondEndOfTrack),
        change(At::Chunk(0), ChangeKind::NotCarried),
    ];
    assert_eq!(changes, listed);
}

// ------------------------------------------------------------------------------------------ groups and patterns

#[test]
fn options_one_by_one() {
    assert_eq!(
        (DEFAULT, DEFAULT.groups, DEFAULT.pattern, DEFAULT.prefer),
        (ToClip::default(), Groups::ByPort, None, None)
    );
    let all = DEFAULT
        .with_groups(Groups::Ports(&TWO))
        .with_pattern(3)
        .with_prefer(Encoding::ShiftJis);
    assert_eq!(
        (all.groups, all.pattern, all.prefer),
        (Groups::Ports(&TWO), Some(3), Some(Encoding::ShiftJis))
    );
    assert_eq!(
        (COARSE, COARSE.fine_velocity, FINE.fine_velocity),
        (ToSmf::default(), false, true)
    );
    assert_eq!(FINE.with_fine_velocity(false), COARSE);
}

#[test]
fn the_caller_chooses_the_groups() {
    let two = file(
        1,
        480,
        &[&cat(&[NOTE, EOT]), &cat(&[&meta(0x21, &[20]), NOTE, EOT])],
    );
    let smf = smf(&two);
    let groups = |groups| smf.to_clip(&DEFAULT.with_groups(groups));
    let used = |made: Result<(Clip, Vec<Change>), WriteError>| {
        let clip = made.unwrap().0;
        let notes = words(&clip)
            .iter()
            .filter(|event| event.1[0] >> 20 & 0xF == 9)
            .map(|event| event.1[0] >> 24 & 0xF)
            .collect::<Vec<_>>();
        check_written(clip);
        notes
    };
    let group = |number| Group::new(number).unwrap();
    let tracks = [group(5), group(3)];
    let mut ports = [group(1); 21];
    ports[20] = group(15);
    // Port 20 has no group of its own number.
    assert_eq!(refusals(groups(Groups::ByPort)), [(at(1, 1), Why::NoGroup)]);
    assert_eq!(used(groups(Groups::Tracks(&tracks))), [5, 3]);
    assert_eq!(
        refusals(groups(Groups::Tracks(&tracks[..1]))),
        [(at(1, 1), Why::NoGroup)]
    );
    assert_eq!(used(groups(Groups::Ports(&ports))), [1, 15]);
    assert_eq!(
        refusals(groups(Groups::Ports(&ports[..20]))),
        [(at(1, 1), Why::NoGroup)]
    );
}

#[test]
fn an_exclusive_message_that_no_clip_may_hold_is_listed_once() {
    // It goes to three groups, because tracks with the groups 1 and 2 play on its port, but it is one event of the file. The first
    // message has no whole manufacturer number, the second one is right.
    let system = cat(&[&[0, 0xF0, 3, 0, 1, 0xF7], &[0, 0xF0, 3, 0x7D, 1, 0xF7], EOT]);
    let note: &[u8] = &[0, 0x90, 60, 100, 9, 0x80, 60, 0];
    let smf = smf(&file(
        1,
        480,
        &[
            &system,
            &cat(&[note, EOT]),
            &cat(&[&[0, 0x91, 62, 100, 9, 0x81, 62, 0], EOT]),
        ],
    ));
    let groups = [0, 1, 2].map(|number| Group::new(number).unwrap());
    let (clip, changes) = smf.to_clip(&of_tracks(&groups)).unwrap();
    let written = change(At::File, ChangeKind::StateWritten);
    assert_eq!(
        changes,
        [written, written, change(at(0, 0), ChangeKind::NotCarried)]
    );
    let exclusive = words(&clip)
        .into_iter()
        .filter(|event| event.1[0] >> 28 == 3)
        .collect::<Vec<_>>();
    assert_eq!(
        exclusive,
        owned(&[
            (0, &[0x3002_7D01, 0]),
            (0, &[0x3102_7D01, 0]),
            (0, &[0x3202_7D01, 0])
        ])
    );
}

#[test]
fn a_clock_between_the_parts_of_an_exclusive_message_is_refused() {
    // An F7 event behind an open message is its next part (RP-001), so F8 is a status byte inside the message. If the caller has
    // accepted that, it still has to be removed before anything is converted.
    let mut file = smf(&stated(&[
        0, 0xF0, 2, 0x43, 0x12, 5, 0xF7, 1, 0xF8, 5, 0xF7, 2, 0x01, 0xF7,
    ]));
    let _ = file.settle();
    assert_eq!(
        refusals(file.to_clip(&DEFAULT)),
        [(at(0, BODY + 1), Why::StatusInSysEx)]
    );
}

#[test]
fn a_system_message_reaches_all_groups_of_its_port() {
    // GM System On and Start in a track that plays nothing; two tracks play on its port, the last on another one.
    let system = cat(&[
        &[0, 0xF0, 5, 0x7E, 0x7F, 9, 1, 0xF7],
        &[0, 0xF7, 1, 0xFA],
        EOT,
    ]);
    let note: &[u8] = &[0, 0x90, 60, 100, 9, 0x80, 60, 0];
    let there = cat(&[&meta(0x21, &[7]), note, EOT]);
    let smf = smf(&file(
        1,
        480,
        &[
            &system,
            &cat(&[note, EOT]),
            &cat(&[&[0, 0x91, 62, 100, 9, 0x81, 62, 0], EOT]),
            &there,
        ],
    ));
    let group = |number| Group::new(number).unwrap();
    let reached = |groups: &[Group], kind: u32| {
        let (clip, _) = smf.to_clip(&of_tracks(groups)).unwrap();
        let of_kind = words(&clip)
            .iter()
            .map(|event| event.1[0])
            .filter(|word| word >> 28 == kind)
            .collect::<Vec<_>>();
        check_written(clip);
        of_kind
            .into_iter()
            .map(|word| word >> 24 & 0xF)
            .collect::<Vec<_>>()
    };
    for kind in [1, 3] {
        assert_eq!(
            reached(&[group(4), group(2), group(9), group(6)], kind),
            [2, 4, 9]
        );
        assert_eq!(
            reached(&[group(2), group(2), group(2), group(2)], kind),
            [2]
        );
    }
}

#[test]
fn notes_of_several_tracks_can_end_otherwise() {
    // One key: from 0 to 20 in the first track, from 5 to 10 in the second. In one group the first start gets the first end.
    let long = [0, 0x90, 60, 100, 20, 0x80, 60, 0];
    let short = [5, 0x90, 60, 100, 5, 0x80, 60, 0];
    let bytes = file(
        1,
        480,
        &[
            &cat(&[
                &meta(0x51, &[7, 0xA1, 0x20]),
                &meta(0x58, &[4, 2, 24, 8]),
                &long,
                EOT,
            ]),
            &cat(&[&short, EOT]),
        ],
    );
    let (_, changes) = smf(&bytes).to_clip(&DEFAULT).unwrap();
    assert_eq!(
        changes,
        [
            change(at(0, 2), ChangeKind::NoteEnded { tick: 10 }),
            change(at(1, 0), ChangeKind::NoteEnded { tick: 20 })
        ]
    );
    // A mode message in the third track ends a note of the first; behind it the key begins again in the second.
    let open = [0, 0x90, 60, 100];
    let mode = [5, 0xB0, 123, 0];
    let bytes = file(
        1,
        480,
        &[
            &cat(&[&open, EOT]),
            &cat(&[&[9, 0x90, 60, 100, 5, 0x80, 60, 0], EOT]),
            &cat(&[&mode, EOT]),
        ],
    );
    let (clip, changes) = smf(&bytes).to_clip(&DEFAULT).unwrap();
    assert_eq!(changes, [change(At::File, ChangeKind::StateWritten); 2]);
    check_written(clip);
}

/// The groups 1 and 2.
const TWO: [Group; 2] = [
    Group::MIN,
    match Group::new(1) {
        Some(group) => group,
        None => panic!(),
    },
];

fn of_ports(groups: &[Group]) -> ToClip<'_> {
    DEFAULT.with_groups(Groups::Ports(groups))
}

fn of_tracks(groups: &[Group]) -> ToClip<'_> {
    DEFAULT.with_groups(Groups::Tracks(groups))
}

/// One key on two ports: from 0 to 20 on the first, from 5 to 10 on the second.
fn on_two_ports() -> Vec<u8> {
    let port = |delta: u8, port: u8| [delta, 0xFF, 0x21, 1, port];
    let first = [
        &port(0, 0)[..],
        &[0, 0x90, 60, 100],
        &port(5, 1),
        &[0, 0x90, 60, 90, 5, 0x80, 60, 0],
        &port(0, 0),
    ]
    .concat();
    [&first[..], &[10, 0x80, 60, 0]].concat()
}

#[test]
fn notes_of_several_ports_can_end_otherwise() {
    // In one group the first start gets the first end.
    let file = smf(&stated(&on_two_ports()));
    let listed = |track, first| {
        [
            change(at(track, first + 1), ChangeKind::NoteEnded { tick: 10 }),
            change(at(track, first + 3), ChangeKind::ChannelJoined(Group::MIN)),
            change(at(track, first + 3), ChangeKind::NoteEnded { tick: 20 }),
        ]
    };
    for options in [of_ports(&[Group::MIN; 2]), of_tracks(&[Group::MIN])] {
        assert_eq!(file.to_clip(&options).unwrap().1, listed(0, BODY));
    }
    assert_eq!(file.to_clip(&DEFAULT).unwrap().1, []);
    // Of format 2 only the notes of the one that was chosen are looked at.
    let start = cat(&[&meta(0x51, &[7, 0xA1, 0x20]), &meta(0x58, &[4, 2, 24, 8])]);
    let pattern = cat(&[&start, &on_two_ports(), EOT]);
    let two = smf(&midi_file(
        2,
        &[&cat(&[&start, NOTE, &on_two_ports(), EOT]), &pattern],
    ));
    let (_, changes) = two
        .to_clip(&of_ports(&[Group::MIN; 2]).with_pattern(1))
        .unwrap();
    assert_eq!(changes, listed(1, BODY));
}

fn midi_file(format: u16, tracks: &[&[u8]]) -> Vec<u8> {
    file(format, 480, tracks)
}

#[test]
fn another_release_velocity_is_another_end() {
    // Both notes end at 10, the first with 1 and the second with 2, but the end of the second stands first.
    let body = |last: &[u8]| {
        let second = [
            &meta(0x21, &[1])[..],
            &[5, 0x90, 60, 90, 5, 0x80, 60, 2],
            &meta(0x21, &[0]),
        ]
        .concat();
        smf(&stated(&cat(&[&[0, 0x90, 60, 100], &second, last])))
    };
    let options = of_ports(&[Group::MIN; 2]);
    let joined = change(at(0, BODY + 2), ChangeKind::ChannelJoined(Group::MIN));
    let ended = |event| change(at(0, BODY + event), ChangeKind::NoteEnded { tick: 10 });
    assert_eq!(
        body(&[0, 0x80, 60, 1]).to_clip(&options).unwrap().1,
        [ended(0), joined, ended(2)]
    );
    assert_eq!(
        body(&[0, 0x80, 60, 2]).to_clip(&options).unwrap().1,
        [joined]
    );
    // The low bits of controller 88 are a part of it.
    assert_eq!(
        body(&[0, 0xB0, 88, 1, 0, 0x80, 60, 2])
            .to_clip(&options)
            .unwrap()
            .1,
        [ended(0), joined, ended(2)]
    );
}

#[test]
fn a_note_whose_end_goes_to_another_group_is_refused() {
    for end in [[9, 0x80, 60, 0], [9, 0xB0, 123, 0]] {
        let two = smf(&file(
            1,
            480,
            &[
                &cat(&[&[0, 0xB0, 7, 1, 0, 0x90, 60, 100], EOT]),
                &cat(&[&end, EOT]),
            ],
        ));
        assert_eq!(
            refusals(two.to_clip(&of_tracks(&TWO))),
            [(at(0, 1), Why::NoteWithoutEnd)]
        );
        assert!(two.to_clip(&of_tracks(&[Group::MIN; 2])).is_ok());
    }
}

#[test]
fn a_channel_in_several_groups_is_listed() {
    let start = cat(&[&meta(0x51, &[7, 0xA1, 0x20]), &meta(0x58, &[4, 2, 24, 8])]);
    let setup = [0, 0xC0, 5, 0, 0xB0, 7, 90, 0, 0xC1, 6];
    let three = smf(&midi_file(
        1,
        &[
            &cat(&[&start, &setup, EOT]),
            &cat(&[NOTE, NOTE, EOT]),
            &cat(&[&[0, 0xC2, 1], &[0, 0xC0, 7], EOT]),
        ],
    ));
    let groups = [0, 1, 2].map(|group| Group::new(group).unwrap());
    let (clip, changes) = three.to_clip(&of_tracks(&groups)).unwrap();
    assert_eq!(
        changes,
        [
            change(at(1, 0), ChangeKind::ChannelParted(groups[1])),
            change(at(2, 1), ChangeKind::ChannelParted(groups[2]))
        ]
    );
    check_written(clip);
    // Channels of their own, or all of them in one group, are not parted.
    assert_eq!(three.to_clip(&of_tracks(&[groups[1]; 3])).unwrap().1, []);
    assert_eq!(three.to_clip(&DEFAULT).unwrap().1, []);
}

#[test]
fn a_key_signature_that_takes_the_place_of_another_is_listed() {
    // C major, G major and A minor; each track with its key at tick 0 and at 960.
    let key = |delta: &[u8], sharps, minor| [delta, &[0xFF, 0x59, 2, sharps, minor]].concat();
    let track = |keys: [&[u8]; 2]| {
        cat(&[
            &key(&[0], keys[0][0], keys[0][1]),
            &key(&[0x87, 0x40], keys[1][0], keys[1][1]),
            EOT,
        ])
    };
    let start = cat(&[
        &meta(0x51, &[7, 0xA1, 0x20]),
        &meta(0x58, &[4, 2, 24, 8]),
        EOT,
    ]);
    let made = |one: [&[u8]; 2], other: [&[u8]; 2]| {
        let port = cat(&[&meta(0x21, &[1]), &track([&[3, 0], &[3, 0]])]);
        smf(&midi_file(1, &[&start, &track(one), &track(other), &port]))
            .to_clip(&DEFAULT)
            .unwrap()
            .1
    };
    let (c, g, a): (&[u8], &[u8], &[u8]) = (&[0, 0], &[1, 0], &[0, 1]);
    // All tracks change at one time.
    assert_eq!(made([c, g], [c, g]), []);
    let listed = |places: &[(usize, usize)]| {
        places
            .iter()
            .map(|(track, event)| change(at(*track, *event), ChangeKind::KeySignatureForAll))
            .collect::<Vec<_>>()
    };
    assert_eq!(made([c, g], [a, g]), listed(&[(2, 0)]));
    assert_eq!(made([c, g], [c, c]), listed(&[(2, 1)]));
    assert_eq!(made([c, g], [g, a]), listed(&[(2, 0), (2, 1)]));
    // Those of the first track go to all groups.
    let first = cat(&[
        &meta(0x51, &[7, 0xA1, 0x20]),
        &meta(0x58, &[4, 2, 24, 8]),
        &meta(0x59, c),
        EOT,
    ]);
    let two = smf(&midi_file(1, &[&first, &cat(&[&meta(0x59, g), NOTE, EOT])]));
    assert_eq!(two.to_clip(&DEFAULT).unwrap().1, listed(&[(1, 0)]));
}

#[test]
fn a_pattern_becomes_a_clip_of_its_own() {
    let pattern = |tempo: &[u8], name: &[u8]| {
        cat(&[
            &meta(3, name),
            &meta(0x51, tempo),
            &meta(0x58, &[4, 2, 24, 8]),
            NOTE,
            EOT,
        ])
    };
    let two = smf(&file(
        2,
        96,
        &[
            &pattern(&[7, 0xA1, 0x20], b"one"),
            &pattern(&[9, 0x27, 0xC0], b"two"),
        ],
    ));
    let made = |pattern: Option<usize>| {
        two.to_clip(&pattern.map_or(DEFAULT, |track| DEFAULT.with_pattern(track)))
    };
    let (clip, changes) = made(Some(1)).unwrap();
    assert_eq!(clip.clip_name().unwrap().unwrap(), b"two");
    assert_eq!(words(&clip)[0], (0, vec![0xD010_0000, 60_000_000, 0, 0]));
    assert_eq!((words(&clip).len(), changes), (6, vec![]));
    for pattern in [None, Some(2)] {
        assert_eq!(refusals(made(pattern)), [(At::File, Why::NoSuchPattern)]);
    }
    assert_eq!(
        refusals(smf(&one(NOTE)).to_clip(&DEFAULT.with_pattern(0))),
        [(At::File, Why::NoSuchPattern)]
    );
    // Damage in another pattern is no matter of this one.
    let damaged = cat(&[&[0, 0x90, 60, 100], EOT]);
    let smf = smf(&file(2, 96, &[&damaged, &cat(&[NOTE, EOT])]));
    assert!(smf.to_clip(&DEFAULT.with_pattern(1)).is_ok());
    assert_eq!(
        refusals(smf.to_clip(&DEFAULT.with_pattern(0))),
        [(at(0, 0), Why::NoteWithoutEnd)]
    );
}

#[test]
fn what_is_not_decided_is_refused() {
    let file = |body: &[u8]| smf(&one(body));
    assert_eq!(
        refusals(file(&[0, 0x90, 60, 100]).to_clip(&DEFAULT)),
        [(at(0, 0), Why::NoteWithoutEnd)]
    );
    let damaged = refusals(file(&[0, 0x90, 60, 200, 0, 0xFF, 0x51, 3, 0, 0, 0]).to_clip(&DEFAULT));
    assert!(
        damaged
            .iter()
            .filter(|(_, why)| matches!(why, Why::Damaged(_)))
            .count()
            == 2,
        "{damaged:?}"
    );
    let mut unknown = file(NOTE);
    unknown.division = Division::Unknown([0, 0]);
    unknown.timing_certain = false;
    assert_eq!(
        refusals(unknown.to_clip(&DEFAULT)),
        [(At::File, Why::DivisionUnknown), (At::File, Why::Uncertain)]
    );
    unknown = file(NOTE);
    unknown.format = Format::Other(3);
    assert_eq!(
        refusals(unknown.to_clip(&DEFAULT)),
        [(At::File, Why::FormatUnknown)]
    );

    let mut open = clip(&[(0, &[0x4090_3C00, 0x8000_0000])]);
    let place = At::Clip(ClipPlace::After(0));
    assert_eq!(
        refusals(open.to_smf(&COARSE)),
        [(place, Why::NoteWithoutEnd)]
    );
    open.ticks_per_quarter = None;
    open.after[0].worsen(Level::Uncertain);
    let all = [
        (At::File, Why::DivisionUnknown),
        (place, Why::Uncertain),
        (place, Why::NoteWithoutEnd),
    ];
    assert_eq!(refusals(open.to_smf(&COARSE)), all);
}

// ------------------------------------------------------------------------------------------ texts

/// The letters of a text in the words of a complete packet.
fn text_words(head: u32, text: &str) -> Vec<u32> {
    let mut bytes = text.as_bytes().to_vec();
    assert!(bytes.len() <= 12);
    bytes.resize(12, 0);
    std::iter::once(head)
        .chain(
            bytes
                .chunks(4)
                .map(|word| u32::from_be_bytes(word.try_into().unwrap())),
        )
        .collect()
}

fn texts(list: &[(u64, u32, &str)]) -> Vec<(u64, Vec<u32>)> {
    list.iter()
        .map(|(tick, head, text)| (*tick, text_words(*head, text)))
        .collect()
}

const LYRIC: u32 = 0xD010_0201;

#[test]
fn lyrics_keep_their_lines() {
    let body = [
        &meta(5, b"Hel")[..],
        &[1],
        &meta(5, b"lo ")[1..],
        &[1],
        &meta(5, b"")[1..],
        &[1],
        &meta(5, b"\r")[1..],
        &[1],
        &meta(5, b"\n")[1..],
        &[1],
        &meta(5, b"a\\rb\\n")[1..],
        &[1],
        &meta(5, b"{#Composer=Bach}{#Title=Air}{#x=y}")[1..],
        &[1],
        &meta(5, b"{@LATIN}")[1..],
    ]
    .concat();
    let (packets, changes) = body_as_clip(&body);
    // 7.5.10: an empty one holds the syllable; 0D ends a line, and 0A behind it a paragraph.
    let wanted = [
        (0, LYRIC, "Hel"),
        (1, LYRIC, "lo "),
        (2, LYRIC, ""),
        (3, LYRIC, "\r"),
        (4, LYRIC, "\n"),
        (5, LYRIC, "a\r"),
        (5, LYRIC, "b\r\n"),
        (6, 0xD010_0105, "Bach"),
        (6, 0xD010_0102, "Air"),
    ];
    assert_eq!(packets, texts(&wanted));
    let listed = [
        change(at(0, BODY + 6), ChangeKind::NotCarried),
        change(at(0, BODY + 7), ChangeKind::LeftOut(LeftOut::OldCodeSet)),
    ];
    assert_eq!(changes, listed);

    let events: Vec<_> = packets
        .iter()
        .map(|(tick, words)| (*tick, &words[..]))
        .collect();
    let (track, changes) = body_as_smf(&events, COARSE);
    let wanted = [
        (0, "Hel"),
        (1, "lo "),
        (2, ""),
        (3, "\r"),
        (4, "\n"),
        (5, "a"),
        (5, "\r"),
        (5, "b"),
        (5, "\n"),
        (6, "{#Composer=Bach}"),
        (6, "{#Title=Air}"),
    ];
    assert_eq!(
        new_lyrics(&track),
        wanted.map(|(tick, text)| (tick, text.to_owned()))
    );
    assert_eq!(changes, []);
}

/// The lyrics of a track, all new ones or not.
fn new_lyrics(track: &[common::Told]) -> Vec<(u64, String)> {
    let text = |raw: &survey::refsmf::Raw| match raw {
        survey::refsmf::Raw::Meta(5, bytes) => String::from_utf8(bytes.clone()).unwrap(),
        other => panic!("{other:?}"),
    };
    track.iter().map(|(tick, raw)| (*tick, text(raw))).collect()
}

#[test]
fn a_paragraph_alone_gets_its_line_end() {
    let (packets, _) =
        body_as_clip(&[&meta(5, b"la")[..], &meta(5, b"\n"), &meta(5, b"\n")].concat());
    assert_eq!(
        packets,
        texts(&[(0, LYRIC, "la"), (0, LYRIC, "\r\n"), (0, LYRIC, "\r\n")])
    );
}

#[test]
fn ruby_and_japanese() {
    // {@JP} says Shift-JIS; 8A BF is 漢, 82 A9 か, 82 F1 ん.
    let lyric = [
        b"{@JP}",
        &[0x8A, 0xBF][..],
        b"[",
        &[0x82, 0xA9, 0x82, 0xF1],
        b"]",
    ]
    .concat();
    let (packets, changes) = body_as_clip(&cat(&[&meta(0x20, &[3]), &meta(5, &lyric)]));
    // Address 0 with channel 3; the ruby is 02 03.
    assert_eq!(
        packets,
        texts(&[(0, 0xD003_0201, "漢"), (0, 0xD003_0203, "かん")])
    );
    assert_eq!(changes, []);
    let events: Vec<_> = packets
        .iter()
        .map(|(tick, words)| (*tick, &words[..]))
        .collect();
    let (track, changes) = body_as_smf(&events, COARSE);
    assert_eq!(track[0], common::meta(0, 0x20, &[3]));
    assert_eq!(
        new_lyrics(&track[1..]),
        [(0, "漢".to_owned()), (0, "[かん]".to_owned())]
    );
    assert_eq!(changes, []);
}

#[test]
fn a_ruby_over_several_lyrics() {
    const RUBY: u32 = 0xD010_0203;
    let lyrics = |texts: &[(u8, &[u8])]| {
        body_as_clip(
            &texts
                .iter()
                .flat_map(|(delta, text)| [&[*delta], &meta(5, text)[1..]].concat())
                .collect::<Vec<_>>(),
        )
    };
    // At one tick it stays one.
    let (packets, changes) = lyrics(&[(0, b"ka[a"), (0, b"b"), (0, b"c]x")]);
    assert_eq!(
        (packets, changes),
        (
            texts(&[(0, LYRIC, "ka"), (0, RUBY, "abc"), (0, LYRIC, "x")]),
            vec![]
        )
    );
    // A clip has no message that lasts: each part keeps its tick.
    let (packets, changes) = lyrics(&[(0, b"ka[a"), (5, b"b"), (0, b"c]x[d"), (1, b"e]")]);
    let wanted = [
        (0, LYRIC, "ka"),
        (0, RUBY, "a"),
        (5, RUBY, "bc"),
        (5, LYRIC, "x"),
        (5, RUBY, "d"),
        (6, RUBY, "e"),
    ];
    assert_eq!(packets, texts(&wanted));
    assert_eq!(
        changes,
        [1, 3].map(|event| change(at(0, BODY + event), ChangeKind::RubyParted))
    );
    // The brackets alone say nothing.
    let (packets, changes) = lyrics(&[(0, b"ka["), (5, b"ab"), (5, b"]x")]);
    assert_eq!(
        (packets, changes),
        (
            texts(&[(0, LYRIC, "ka"), (5, RUBY, "ab"), (10, LYRIC, "x")]),
            vec![]
        )
    );
}

#[test]
fn a_ruby_takes_nothing_from_behind_the_end() {
    let mut smf = smf(&files::one(&cat(&[
        &meta(5, b"ka[a"),
        EOT,
        &meta(5, b"b]"),
        EOT,
    ])));
    let _ = smf.settle();
    let (clip, changes) = smf.to_clip(&DEFAULT).unwrap();
    let ruby: Vec<_> = words(&clip)
        .into_iter()
        .filter(|(_, words)| words[0] & 0xFF0F_FFFF == 0xD000_0203)
        .collect();
    assert_eq!(ruby, texts(&[(0, 0xD010_0203, "a")]));
    assert!(changes.contains(&change(
        At::AfterEnd(EventPlace { track: 0, event: 0 }),
        ChangeKind::LeftOut(LeftOut::BehindEndOfTrack)
    )));
}

#[test]
fn a_text_behind_a_prefix_that_is_not_meant_for_it() {
    let lyric = text_words(0xD003_0201, "la");
    let (text, note, end) = (
        text_words(0xD010_0100, "x"),
        [0x4090_3C00, 0x8000_0000],
        [0x4080_3C00, 0x8000_0000],
    );
    let (track, changes) = body_as_smf(
        &[
            (0, &lyric),
            (0, &lyric),
            (0, &text),
            (1, &note),
            (2, &end),
            (2, &text),
        ],
        COARSE,
    );
    assert_eq!(track.len(), 7);
    assert_eq!(changes, [change(after(2), ChangeKind::BehindPrefix)]);
}

#[test]
fn texts_are_composed_and_too_long_ones_listed() {
    // e and U+0301 are é in NFC (M2-104 section 1.8).
    let long = [&[0, 0xFF, 1, 0x83, 0x01][..], &[b'x'; 385]].concat();
    let fits = [&[0, 0xFF, 1, 0x83, 0x00][..], &[b'x'; 384]].concat();
    let (packets, changes) = body_as_clip(&cat(&[
        &meta(1, "cafe\u{301}".as_bytes()),
        &long,
        &fits,
        &meta(1, b"a\0b"),
    ]));
    assert_eq!(packets[0], (0, text_words(0xD010_0100, "café")));
    assert_eq!((packets.len(), packets[1].1.len()), (2, 32 * 4));
    let listed = [
        change(at(0, BODY), ChangeKind::TextComposed),
        change(at(0, BODY + 1), ChangeKind::NotCarried),
        change(at(0, BODY + 3), ChangeKind::NotCarried),
    ];
    assert_eq!(changes, listed);
}

#[test]
fn a_guessed_text_is_refused_unless_the_caller_takes_it() {
    // E9 is é in Windows-1252; nothing states that of a text event. The marker is not carried, so it is no matter.
    let file = smf(&stated(&cat(&[&meta(1, b"caf\xE9"), &meta(6, b"caf\xE9")])));
    assert_eq!(
        refusals(file.to_clip(&DEFAULT)),
        [(at(0, BODY), Why::TextGuessed)]
    );
    let taking = LENIENT;
    let (clip, changes) = file.to_clip(&taking).unwrap();
    assert_eq!(words(&clip)[3..], [(0, text_words(0xD010_0100, "café"))]);
    let listed = [
        change(
            at(0, BODY),
            ChangeKind::EncodingGuessed(Encoding::Windows1252),
        ),
        change(at(0, BODY + 1), ChangeKind::NotCarried),
    ];
    assert_eq!(changes, listed);
    // FE FF says UTF-16, but half a letter stands there. And a code set that no document defines.
    let file = smf(&stated(&cat(&[
        &meta(1, b"\xFE\xFF\0a\xD8\0"),
        &meta(5, b"{@KR}\xB0\xA1"),
    ])));
    let letter = NoLetter {
        at: 1,
        letter: '\u{FFFD}',
    };
    assert_eq!(
        refusals(file.to_clip(&DEFAULT)),
        [
            (at(0, BODY), Why::NoLetter(letter)),
            (at(0, BODY + 1), Why::LyricCodeSetUndefined)
        ]
    );
    let (clip, changes) = file.to_clip(&taking).unwrap();
    assert_eq!(
        words(&clip)[3..],
        [(0, text_words(0xD010_0100, "a\u{FFFD}"))]
    );
    assert_eq!(
        changes,
        [
            change(at(0, BODY), ChangeKind::LettersLost),
            change(at(0, BODY + 1), ChangeKind::NotCarried)
        ]
    );
}

#[test]
fn the_sign_for_no_character_is_no_lost_letter() {
    // U+FFFD that the text itself holds, in UTF-8 and in UTF-16 with their marks: EF BF BD, and FF FD.
    for bytes in [
        &b"\xEF\xBB\xBFa\xEF\xBF\xBDb"[..],
        b"\xFE\xFF\0a\xFF\xFD\0b",
    ] {
        let file = smf(&stated(&meta(1, bytes)));
        for options in [DEFAULT, LENIENT] {
            let (clip, changes) = file.to_clip(&options).unwrap();
            assert_eq!(
                words(&clip)[3..],
                [(0, text_words(0xD010_0100, "a\u{FFFD}b"))]
            );
            assert_eq!(changes, []);
        }
    }
    // Behind it a byte that is none: the place named is that of the byte. In UTF-8 the sign takes three bytes.
    let file = smf(&stated(&meta(1, b"\xEF\xBB\xBFa\xEF\xBF\xBD\xFFb")));
    assert_eq!(
        refusals(file.to_clip(&DEFAULT)),
        [(
            at(0, BODY),
            Why::NoLetter(NoLetter {
                at: 4,
                letter: '\u{FFFD}'
            })
        )]
    );
    assert_eq!(
        file.to_clip(&LENIENT).unwrap().1,
        [change(at(0, BODY), ChangeKind::LettersLost)]
    );
}

// ------------------------------------------------------------------------------------------ the table, to a file

#[test]
fn values_are_cut_and_listed_once_for_each_kind() {
    let events: [(u64, &[u32]); 7] = [
        (0, &[0x4090_3C00, 0x8001_0000]),
        (1, &[0x4080_3C00, 0x8000_0000]),
        (2, &[0x4090_3C00, 0xC886_0000]),
        (3, &[0x4080_3C00, 0x0001_0000]),
        (4, &[0x40B0_0700, 0x8000_0001]),
        (4, &[0x40B0_0A00, 0x8000_0001]),
        (4, &[0x40E0_0000, 0x8000_0000]),
    ];
    let (track, changes) = body_as_smf(&events, COARSE);
    let wanted = [
        common::channel(0, &[0x90, 60, 64]),
        common::channel(1, &[0x80, 60, 64]),
        common::channel(2, &[0x90, 60, 100]),
        common::channel(3, &[0x80, 60, 0]),
        common::channel(4, &[0xB0, 7, 64]),
        common::channel(4, &[0xB0, 10, 64]),
        common::channel(4, &[0xE0, 0, 64]),
    ];
    assert_eq!(track, wanted);
    assert_eq!(
        changes,
        [0, 3, 4].map(|event| change(after(event), ChangeKind::Translated(Loss::Precision)))
    );
    // With controller 88 the third is exact: 100 and 33, as above.
    let (track, _) = body_as_smf(&events[2..4], FINE);
    assert_eq!(
        track[..2],
        [
            common::channel(2, &[0xB0, 88, 33]),
            common::channel(2, &[0x90, 60, 100])
        ]
    );
}

#[test]
fn messages_without_a_counterpart_are_listed() {
    let events: [(u64, &[u32]); 13] = [
        (0, &[0x4000_3C01, 0]),           // registered controller of one note
        (0, &[0x4010_3C01, 0]),           // assignable controller of one note
        (0, &[0x4060_3C00, 0x8000_0000]), // bend of one note
        (0, &[0x40F0_3C01, 0]),           // management of one note
        (0, &[0x4040_0001, 1]),           // relative registered controller
        (0, &[0x4050_0001, 1]),           // relative assignable controller
        (0, &[0x0010_1234]),              // JR clock
        (0, &[0x5003_017D, 0, 0, 0]),     // System Exclusive 8: stream 1, 00 7D
        (0, &[0xD010_0006, 0x0301_0000, 0, 0x8000_0000]), // a chord, C major
        (0, &[0xF000_0101, 0x0000_001F, 0, 0]), // endpoint discovery
        (0, &[0xD010_010D, 0x6100_0000, 0, 0]), // the description of a piano
        (0, &[0xD010_0202, 0x6465_0000, 0, 0]), // the language of lyrics
        (0, &[0xD010_0101, 0x6100_0000, 0, 0]), // the name of the project
    ];
    let (track, changes) = body_as_smf(&events, COARSE);
    assert_eq!(track, []);
    let lost = [
        Loss::NoteController,
        Loss::NoteController,
        Loss::NotePitchBend,
        Loss::NoteManagement,
        Loss::RelativeController,
        Loss::RelativeController,
        Loss::Utility,
        Loss::SysEx8,
    ];
    let mut kinds = [
        lost.map(ChangeKind::Translated).to_vec(),
        vec![ChangeKind::NotCarried; 5],
    ]
    .concat();
    kinds[9] = ChangeKind::Translated(Loss::Stream);
    assert_eq!(
        changes,
        (0..)
            .zip(kinds)
            .map(|(event, kind)| change(after(event), kind))
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_copyright_beyond_ascii_is_only_not_carried() {
    let owner = |text| text_words(0xD010_0104, text);
    let (plain, sign) = (owner("(C) me"), owner("© me"));
    let given = |words| {
        clip(&[TEMPO, METER, CLICK, (480, words)])
            .to_smf(&COARSE)
            .unwrap()
    };
    let (smf, changes) = given(&plain);
    assert!(tracks(&smf)[0].contains(&common::meta(0, 2, b"(C) me")));
    assert_eq!(
        changes,
        [change(after(0), ChangeKind::Moved { track: 0, tick: 0 })]
    );
    let (smf, changes) = given(&sign);
    assert_eq!(
        (tracks(&smf), changes),
        (
            vec![first_track(480)],
            vec![change(after(0), ChangeKind::NotCarried)]
        )
    );
}

#[test]
fn a_clip_without_a_start_is_the_same_as_when_it_is_written() {
    let mut made = Clip::new(NonZeroU16::new(480).unwrap());
    made.set_start(100).unwrap();
    let mut adding = made.add_before();
    adding.message(0, message(TEMPO.1)).unwrap();
    adding
        .message(100, message(&[0x40B0_0700, 0xC800_0000]))
        .unwrap();
    adding.done().unwrap();
    let mut adding = made.add_after();
    adding.message(100, message(METER.1)).unwrap();
    adding.message(100, message(CLICK.1)).unwrap();
    adding
        .message(2020, message(&[0xD010_0001, 0x0302_0800, 0, 0]))
        .unwrap();
    adding.done().unwrap();
    let stated = made.to_smf(&COARSE).unwrap();
    // The last of the settings is where the writer lets the music begin.
    made.start = None;
    let bytes = made.write().unwrap().bytes;
    let Content::Clip(back) = read(&bytes, &ReadOptions::new(u32::MAX)).unwrap().content else {
        panic!("no clip")
    };
    assert_eq!(back.start.unwrap().at, 100);
    assert_eq!(made.to_smf(&COARSE).unwrap(), stated);
    assert_eq!(back.to_smf(&COARSE).unwrap(), stated);
}

#[test]
fn a_tempo_is_rounded_to_microseconds_or_refused() {
    let tempo = |units| clip(&[(0, &[0xD010_0000, units, 0, 0]), METER, CLICK]).to_smf(&COARSE);
    // The value, the microseconds, and how far above in hundredths. 16.777215 s is FFFFFF.
    let rounded = [
        (50_000_000, 500_000, 0),
        (50_000_049, 500_000, -49),
        (50_000_050, 500_001, 50),
        (1_677_721_549, 0xFF_FFFF, -49),
    ];
    for (units, micros, above) in rounded {
        let (smf, changes) = tempo(units).unwrap();
        let micros = u32::to_be_bytes(micros);
        assert_eq!(tracks(&smf)[0][0], common::meta(0, 0x51, &micros[1..]));
        let listed = change(
            At::Clip(ClipPlace::After(0)),
            ChangeKind::Rounded(Rounding { above, parts: 100 }),
        );
        assert_eq!(changes, if above == 0 { vec![] } else { vec![listed] });
    }
    for units in [1_677_721_550, u32::MAX, 49] {
        assert_eq!(
            refusals(tempo(units)),
            [(At::Clip(ClipPlace::After(0)), Why::Impossible)]
        );
    }
}

/// A clip of 480 ticks a quarter that was read from these words behind its start, and taken as it is.
fn clip_read(words: &[u32]) -> Clip {
    let frame = [0x0040_0000, 0x0030_01E0, 0x0040_0000, 0xF020_0000, 0, 0, 0];
    let words = frame
        .iter()
        .chain(words)
        .chain(&[0x0040_0010, 0xF021_0000, 0, 0, 0]);
    let bytes = b"SMF2CLIP"
        .iter()
        .copied()
        .chain(words.flat_map(|word| word.to_be_bytes()))
        .collect::<Vec<_>>();
    let Content::Clip(mut clip) = read(&bytes, &ReadOptions::new(u32::MAX)).unwrap().content else {
        panic!("no clip")
    };
    let _ = clip.settle();
    clip
}

#[test]
fn texts_that_look_like_another_encoding_come_back() {
    const NAME: u32 = 0xD010_0103;
    const TEXT: u32 = 0xD010_0100;
    // The bytes of the last two are words in Windows-1250 too, `KOĐŻN` and `RÓŻA`, so only a mark tells that they are UTF-8.
    for (text, is_marked) in [
        ("Azərbaycan", false),
        ("KoЯn", false),
        ("KOЯN", true),
        ("RӯA", true),
    ] {
        let given = [(0, text_words(NAME, text)), (0, text_words(TEXT, text))];
        let given: Vec<_> = given
            .iter()
            .map(|(tick, words)| (*tick, &words[..]))
            .collect();
        let (smf, changes) = clip(&[&[TEMPO, METER, CLICK], &given[..]].concat())
            .to_smf(&COARSE)
            .unwrap();
        assert_eq!(changes, [], "{text}");
        let stored = [
            if is_marked { &b"\xEF\xBB\xBF"[..] } else { b"" },
            text.as_bytes(),
        ]
        .concat();
        let all = tracks(&smf).concat();
        for kind in [3, 1] {
            assert!(
                all.contains(&common::meta(0, kind, &stored)),
                "{text}: {all:?}"
            );
        }
        let smf = match read(
            &smf.write(&WRITING).unwrap().bytes,
            &ReadOptions::new(u32::MAX),
        )
        .unwrap()
        .content
        {
            Content::Standard(smf) => smf,
            _ => panic!("no Standard MIDI File"),
        };
        // Without a preference: nothing is guessed.
        let (back, changes) = smf.to_clip(&DEFAULT).unwrap();
        assert_eq!(changes, [], "{text}");
        assert_eq!(back.clip_name().unwrap().unwrap(), text.as_bytes());
        assert!(
            words(&back).contains(&(0, text_words(TEXT, text))),
            "{text}"
        );
    }
}

#[test]
fn texts_that_only_a_clip_may_not_have_are_carried() {
    let made = |words: &[u32]| {
        let (smf, changes) = clip_read(words).to_smf(&COARSE).unwrap();
        (tracks(&smf)[1][0].clone(), changes[2..].to_vec())
    };
    let place = At::Clip(ClipPlace::After(0));
    // 33 packets, one more than a clip may have: begin, go on, end.
    let long = |letters: u32| {
        let form =
            |number| [2, 1, 3][usize::from(number == 0) + 2 * usize::from(number == 32)] << 22;
        let packet = |number| {
            [
                0x0040_0000,
                0xD010_0100 | form(number),
                letters,
                letters,
                letters,
            ]
        };
        (0..33).flat_map(packet).collect::<Vec<_>>()
    };
    assert_eq!(
        made(&long(0x4141_4141)),
        (common::meta(0, 1, &[b'A'; 396]), vec![])
    );
    assert_eq!(
        made(&[0x0040_0000, 0xD010_0100, 0x4100_4200, 0, 0]),
        (common::meta(0, 1, b"A\0B"), vec![])
    );
    let marked = (
        common::meta(0, 1, b"A"),
        vec![change(place, ChangeKind::SurplusLeftOut)],
    );
    assert_eq!(made(&[0x0040_0000, 0xD010_0100, 0xEFBB_BF41, 0, 0]), marked);
    for words in [
        long(0xE9E9_E9E9),
        vec![0x0040_0000, 0xD010_0100, 0xE900_0000, 0, 0],
    ] {
        assert_eq!(
            refusals(clip_read(&words).to_smf(&COARSE)),
            [(place, Why::TextWrong)]
        );
    }
}

#[test]
fn a_gap_that_only_empty_events_bridge() {
    let end = 0x1000_0000;
    let note = [
        (0, &[0x4090_3C00, 0x8000_0000][..]),
        (end, &[0x4080_3C00, 0x8000_0000]),
    ];
    let (smf, changes) = clip(&[TEMPO, METER, CLICK, note[0], note[1]])
        .to_smf(&COARSE)
        .unwrap();
    assert_eq!(changes, []);
    let refused = refusals(smf.write(&WriteOptions::default()));
    assert!(
        !refused.is_empty() && refused.iter().all(|(_, why)| *why == Why::GapTooLong),
        "{refused:?}"
    );
    assert!(smf.write(&WRITING).is_ok());
}

#[test]
fn a_click_inside_a_bar_begins_none() {
    let click: &[u32] = &[0xD010_0002, 0x0C04_0000, 0, 0];
    let three: &[u32] = &[0xD010_0001, 0x0302_0800, 0, 0];
    let meters = |events: &[(u64, &[u32])]| {
        let (smf, changes) = clip(&[&[TEMPO, METER], events].concat())
            .to_smf(&COARSE)
            .unwrap();
        assert_eq!(
            changes[0],
            change(At::Clip(ClipPlace::After(1)), ChangeKind::ClickAdded)
        );
        (tracks(&smf)[0][1..].to_vec(), changes[1..].to_vec())
    };
    let meter = |tick, beats, clocks| common::meta(tick, 0x58, &[beats, 2, clocks, 8]);
    let not_carried = change(At::Clip(ClipPlace::After(2)), ChangeKind::NotCarried);
    // In the bar it is not written, but the next meter has it. FF 58 at 480 would begin a bar there (F17).
    let wanted = vec![meter(0, 4, 24), meter(1920, 3, 12), common::end(1920)];
    assert_eq!(meters(&[(480, click), (1920, three)]).0, wanted);
    assert_eq!(meters(&[(480, click), (1920, three)]).1[0], not_carried);
    assert_eq!(
        meters(&[(480, click)]),
        (vec![meter(0, 4, 24), common::end(480)], vec![not_carried])
    );
    // At the start of a bar it can stand.
    assert_eq!(
        meters(&[(3840, click)]),
        (
            vec![meter(0, 4, 24), meter(3840, 4, 12), common::end(3840)],
            vec![]
        )
    );
}

#[test]
fn a_click_for_a_channel_sets_none_for_the_group() {
    // M2-104 section 7.5.5: Set Metronome is for a group. This one is for channel 1, so it stops the way as such a tempo does.
    let mut wrong = clip_read(
        &[
            &[0x0040_0000][..],
            TEMPO.1,
            METER.1,
            &[0xD000_0002, 0x0C04_0000, 0, 0],
        ]
        .concat(),
    );
    let at = |event| At::Clip(ClipPlace::After(event));
    assert_eq!(
        refusals(wrong.to_smf(&COARSE)),
        [(at(2), Why::AddressWrong)]
    );
    assert_eq!(
        wrong.leave_out_damaged().unwrap(),
        [change(at(2), ChangeKind::LeftOut(LeftOut::Damaged))]
    );
    let (smf, changes) = wrong.to_smf(&COARSE).unwrap();
    assert_eq!(
        (tracks(&smf), changes),
        (
            vec![first_track(16)],
            vec![change(at(1), ChangeKind::ClickAdded)]
        )
    );
}

#[test]
fn the_first_bar_begins_at_the_start_of_the_clip() {
    let four: &[u32] = METER.1;
    let (three, six): (&[u32], &[u32]) = (
        &[0xD010_0001, 0x0302_0800, 0, 0],
        &[0xD010_0001, 0x0603_0800, 0, 0],
    );
    // The start, the meters before and at it, and all meters of the file; whether one is there for the start alone.
    type Row<'a> = (
        u64,
        Option<&'a [u32]>,
        Option<&'a [u32]>,
        &'a [(u64, u8, u8)],
        bool,
    );
    let rows: [Row<'_>; 9] = [
        (960, Some(four), None, &[(0, 2, 2), (960, 4, 2)], true),
        (1920, Some(four), None, &[(0, 4, 2)], false),
        (
            5760,
            Some(four),
            Some(four),
            &[(0, 4, 2), (5760, 4, 2)],
            false,
        ),
        // Three beats and a bit are not four, which would be the same bar going on.
        (1900, Some(four), None, &[(0, 5, 2), (1900, 4, 2)], true),
        (700, Some(six), Some(six), &[(0, 3, 3), (700, 6, 3)], true),
        (
            960,
            Some(four),
            Some(three),
            &[(0, 4, 2), (960, 3, 2)],
            false,
        ),
        (
            480_001,
            Some(three),
            None,
            &[(0, 255, 2), (480_001, 3, 2)],
            true,
        ),
        (240, None, Some(four), &[(0, 1, 2), (240, 4, 2)], true),
        (240, None, None, &[(0, 1, 2), (240, 4, 2)], true),
    ];
    for (start, before, here, wanted, is_added) in rows {
        let mut clip = clip(&[]);
        clip.set_start(start).unwrap();
        let mut adding = clip.add_before();
        adding.message(0, message(TEMPO.1)).unwrap();
        if let Some(meter) = before {
            adding.message(0, message(meter)).unwrap();
        }
        adding.message(0, message(CLICK.1)).unwrap();
        adding.done().unwrap();
        let mut adding = clip.add_after();
        if let Some(meter) = here {
            adding.message(start, message(meter)).unwrap();
        }
        adding.done().unwrap();
        let (smf, changes) = clip.to_smf(&COARSE).unwrap();
        let all = smf.music().unwrap();
        let bars = all[0].bars();
        let meters = tracks(&smf)[0]
            .iter()
            .filter_map(|(tick, raw)| match raw {
                survey::refsmf::Raw::Meta(0x58, bytes) => Some((*tick, bytes[0], bytes[1])),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(meters, wanted, "{start}");
        let line = bars.bar_lines(start, start + 1, 1).unwrap().next();
        assert!(
            line.is_some_and(|line| line.tick == start && line.exact),
            "{start}"
        );
        let place = At::Clip(ClipPlace::Start);
        let listed = changes
            .iter()
            .filter(|change| change.at == place)
            .map(|change| change.kind)
            .collect::<Vec<_>>();
        assert_eq!(
            listed,
            if is_added {
                vec![ChangeKind::StateWritten]
            } else {
                vec![]
            },
            "{start}"
        );
    }

    // Explicit repeated 4/4 mid-bar (at tick 960) and thirty_seconds == 0 before StartOfClip both start fresh bars.
    let mut explicit = Clip::new(NonZeroU16::new(480).unwrap());
    let mut after = explicit.add_after();
    after
        .message(
            0,
            ClipMessage::new(&[Packet::from_words(&[0xD010_0001, 0x0402_0800, 0, 0])
                .unwrap()
                .0])
            .unwrap(),
        )
        .unwrap();
    after
        .message(
            960,
            ClipMessage::new(&[Packet::from_words(&[0xD010_0001, 0x0402_0800, 0, 0])
                .unwrap()
                .0])
            .unwrap(),
        )
        .unwrap();
    after.done().unwrap();
    explicit.set_end(3840).unwrap();
    let (smf, changes) = explicit.to_smf(&COARSE).unwrap();
    let lines: Vec<u64> = smf.music().unwrap()[0]
        .bars()
        .bar_lines(0, 3840, 10)
        .unwrap()
        .map(|l| l.tick)
        .collect();
    assert_eq!(lines, [0, 960, 2880]);
    assert!(
        changes
            .iter()
            .any(|c| c.at == At::File && c.kind == ChangeKind::StateWritten),
        "{changes:?}"
    );

    let mut zero_ts = Clip::new(NonZeroU16::new(480).unwrap());
    zero_ts.set_start(2400).unwrap();
    let mut before = zero_ts.add_before();
    before
        .message(
            0,
            ClipMessage::new(&[Packet::from_words(&[0xD010_0001, 0x0402_0000, 0, 0])
                .unwrap()
                .0])
            .unwrap(),
        )
        .unwrap();
    before.done().unwrap();
    zero_ts.set_end(4800).unwrap();
    let (smf, changes) = zero_ts.to_smf(&COARSE).unwrap();
    let line = smf.music().unwrap()[0]
        .bars()
        .bar_lines(2400, 2401, 1)
        .unwrap()
        .next();
    assert!(line.is_some_and(|l| l.tick == 2400 && l.exact), "{line:?}");
    assert!(
        changes
            .iter()
            .any(|c| c.at == At::Clip(ClipPlace::Start) && c.kind == ChangeKind::StateWritten),
        "{changes:?}"
    );
}

#[test]
fn many_ticks_in_a_quarter_are_divided_or_refused() {
    let note = |on, off| -> [(u64, &'static [u32]); 5] {
        [
            TEMPO,
            METER,
            CLICK,
            (on, &[0x4090_3C00, 0x8000_0000]),
            (off, &[0x4080_3C00, 0x8000_0000]),
        ]
    };
    let (smf, changes) = clip_with(48_000, &note(96_000, 144_002))
        .to_smf(&COARSE)
        .unwrap();
    assert_eq!(
        (smf.division, changes),
        (Division::Quarter(NonZeroU16::new(24_000).unwrap()), vec![])
    );
    assert_eq!(
        tracks(&smf)[1],
        [
            common::channel(48_000, &[0x90, 60, 64]),
            common::channel(72_001, &[0x80, 60, 64]),
            common::end(72_001)
        ]
    );
    // 48,000 and 144,003 have only 3 in common, 45,045 nothing with 2.
    let (smf, _) = clip_with(48_000, &note(96_000, 144_003))
        .to_smf(&COARSE)
        .unwrap();
    assert_eq!(
        smf.division,
        Division::Quarter(NonZeroU16::new(16_000).unwrap())
    );
    assert_eq!(
        refusals(clip_with(48_000, &note(7, 144_002)).to_smf(&COARSE)),
        [(At::Clip(ClipPlace::After(3)), Why::TimeNotExact)]
    );
    // 32,767 stay as they are.
    let (smf, _) = clip_with(32_767, &note(1, 2)).to_smf(&COARSE).unwrap();
    assert_eq!(
        smf.division,
        Division::Quarter(NonZeroU16::new(32_767).unwrap())
    );
}

#[test]
fn a_clip_becomes_one_track_for_each_group() {
    let name = text_words(0xD010_0103, "Song");
    let copyright = text_words(0xD010_0104, "me");
    let events: [(u64, &[u32]); 9] = [
        TEMPO,
        METER,
        CLICK,
        (0, &[0x4090_3C00, 0x8000_0000]),
        (0, &[0x4392_3C00, 0x8000_0000]),
        (5, &name),
        (5, &copyright),
        (9, &[0x4080_3C00, 0x8000_0000]),
        (9, &[0x4382_3C00, 0x8000_0000]),
    ];
    let mut clip = clip(&events);
    clip.set_end(100).unwrap();
    let (smf, changes) = clip.to_smf(&COARSE).unwrap();
    let first = [
        common::meta(0, 2, b"me"),
        common::meta(0, 3, b"Song"),
        common::meta(0, 0x51, &[7, 0xA1, 0x20]),
        common::meta(0, 0x58, &[4, 2, 24, 8]),
        common::end(100),
    ];
    let third = [
        common::meta(0, 0x21, &[3]),
        common::channel(0, &[0x92, 60, 64]),
        common::channel(9, &[0x82, 60, 64]),
        common::end(100),
    ];
    let second = [
        common::channel(0, &[0x90, 60, 64]),
        common::channel(9, &[0x80, 60, 64]),
        common::end(100),
    ];
    assert_eq!(
        tracks(&smf),
        [first.to_vec(), second.to_vec(), third.to_vec()]
    );
    assert_eq!(
        changes,
        [5, 6].map(|event| change(
            At::Clip(ClipPlace::After(event)),
            ChangeKind::Moved { track: 0, tick: 0 }
        ))
    );
}

#[test]
fn a_file_has_one_tempo_and_one_meter() {
    let (slow, fast) = (
        [0xD210_0000, 60_000_000, 0, 0],
        [0xD410_0000, 50_000_000, 0, 0],
    );
    let of_two = [0xD210_0001, 0x0402_0800, 0, 0];
    let of_four = [0xD410_0001, 0x0302_0800, 0, 0];
    // The parts 2 + 2 of a bar, and a click on each eighth.
    let click = [0xD210_0002, 0x1802_0200, 0x0200_0000, 0];
    let events: [(u64, &[u32]); 8] = [
        (0, &slow),
        (0, &fast),
        (0, &of_two),
        (0, &of_four),
        (0, &click),
        (480, &fast),
        (960, &[0xD210_0000, 50_000_000, 0, 0]),
        (960, &slow),
    ];
    let (smf, changes) = clip(&events).to_smf(&COARSE).unwrap();
    let tempo = |tick| common::meta(tick, 0x51, &[9, 0x27, 0xC0]);
    let wanted = [
        tempo(0),
        common::meta(0, 0x58, &[4, 2, 24, 8]),
        tempo(960),
        common::end(960),
    ];
    assert_eq!(tracks(&smf), [wanted]);
    let four = ChangeKind::OtherInGroup(Group::new(4).unwrap());
    // At the front tempos come before meters: 0 and 1 the tempos, 2 and 3 the meters.
    let place = |event| At::Clip(ClipPlace::After(event));
    let listed = [
        change(place(1), four),
        change(place(3), four),
        change(place(4), ChangeKind::ClickOnly),
        change(place(5), four),
        change(place(6), ChangeKind::LeftOut(LeftOut::Overridden)),
        change(place(7), four),
    ];
    assert_eq!(changes, listed);
}

#[test]
fn what_a_clip_leaves_open_is_stated() {
    let (smf, changes) = clip(&[(480, TEMPO.1), (480, METER.1)])
        .to_smf(&COARSE)
        .unwrap();
    let mut wanted = first_track(480);
    // 1/4 before tick 480 so the clip's own 4/4 at tick 480 begins a new bar.
    wanted[1] = common::meta(0, 0x58, &[1, 2, 24, 8]);
    wanted.splice(
        2..2,
        [
            common::meta(480, 0x51, &[7, 0xA1, 32]),
            common::meta(480, 0x58, &[4, 2, 24, 8]),
        ],
    );
    assert_eq!(tracks(&smf), [wanted]);
    let music = smf.music().unwrap();
    let lines: Vec<u64> = music[0]
        .bars()
        .bar_lines(0, 3000, 10)
        .unwrap()
        .map(|line| line.tick)
        .collect();
    assert_eq!(lines, [0, 480, 2400]);
    let click = change(At::Clip(ClipPlace::After(1)), ChangeKind::ClickAdded);
    assert_eq!(
        changes,
        [
            change(At::File, ChangeKind::StateWritten),
            change(At::File, ChangeKind::StateWritten),
            click
        ]
    );
    // A meter whose lower number is no usual one.
    let (_, changes) = clip(&[TEMPO, (0, &[0xD010_0001, 0x0400_0800, 0, 0])])
        .to_smf(&COARSE)
        .unwrap();
    assert_eq!(
        changes,
        [
            change(At::File, ChangeKind::StateWritten),
            change(At::Clip(ClipPlace::After(1)), ChangeKind::NotCarried)
        ]
    );
    // And the click that stood with it.
    let (smf, changes) = clip(&[TEMPO, (0, &[0xD010_0001, 0x0400_0800, 0, 0]), CLICK])
        .to_smf(&COARSE)
        .unwrap();
    assert_eq!(tracks(&smf), [first_track(0)]);
    let listed =
        [1, 2].map(|event| change(At::Clip(ClipPlace::After(event)), ChangeKind::NotCarried));
    assert_eq!(
        changes,
        [&[change(At::File, ChangeKind::StateWritten)][..], &listed].concat()
    );
}

#[test]
fn the_frame_of_a_clip_is_listed() {
    let mut clip = clip(&[]);
    clip.add_profile(
        Group::MIN,
        midi_format::value::U7::MIN,
        [midi_format::value::U7::MIN; 5],
        midi_format::value::U14::MIN,
    )
    .unwrap();
    clip.set_start(960).unwrap();
    let mut before = clip.add_before();
    for (tick, words) in [TEMPO, METER, CLICK, (240, &[0x40C0_0000, 0x0500_0000])] {
        before.message(tick, message(words)).unwrap();
    }
    before.done().unwrap();
    clip.take_in_after_end().unwrap();
    clip.end = None;
    let (smf, changes) = clip.to_smf(&COARSE).unwrap();
    // Two beats before the first bar.
    let mut first = first_track(960);
    first.splice(
        1..2,
        [
            common::meta(0, 0x58, &[2, 2, 24, 8]),
            common::meta(960, 0x58, &[4, 2, 24, 8]),
        ],
    );
    assert_eq!(
        tracks(&smf),
        [
            first,
            vec![common::channel(240, &[0xC0, 5]), common::end(960)]
        ]
    );
    let listed = [
        change(At::Clip(ClipPlace::Profile(0)), ChangeKind::NotCarried),
        change(At::Clip(ClipPlace::Start), ChangeKind::StateWritten),
        change(At::Clip(ClipPlace::End), ChangeKind::EndOfTrackAdded),
    ];
    assert_eq!(changes, listed);
}

#[test]
fn a_profile_that_only_a_clip_forbids_is_carried() {
    // Set Profile On to one device: M2-116 allows it in a clip only from all to all. In a Standard MIDI File it is one of many.
    const TO_ONE: &[u32] = &[
        0x3016_7E00,
        0x0D22_027F,
        0x3026_7F7F,
        0x7F01_0203,
        0x3026_047E,
        0x2000_0101,
        0x3032_0100,
        0,
    ];
    let mut clip = clip(&[TEMPO, METER, CLICK]);
    let profile = clip_with(480, &[(0, TO_ONE)]).after.pop().unwrap();
    clip.before.push(profile);
    let _ = clip.settle();
    let Err(WriteError::Refused(refused)) = clip.write() else {
        panic!("a clip may not have it")
    };
    assert_eq!(
        refused,
        [Refusal {
            at: At::Clip(ClipPlace::Before(0)),
            why: Why::Impossible
        }]
    );
    let (smf, changes) = clip.to_smf(&COARSE).unwrap();
    let bytes = [
        0x7E, 0, 0x0D, 0x22, 2, 0x7F, 0x7F, 0x7F, 0x7F, 1, 2, 3, 4, 0x7E, 0x20, 0, 1, 1, 1, 0, 0xF7,
    ];
    assert_eq!(
        tracks(&smf),
        [
            first_track(0),
            vec![common::sysex(0, 0xF0, &bytes), common::end(0)]
        ]
    );
    assert_eq!(changes, []);
}

#[test]
fn exclusive_messages_come_back_whole() {
    let (track, changes) = body_as_smf(&[(3, &[0x3016_7E7F, 0x0901_0203, 0x3031_0400, 0])], COARSE);
    assert_eq!(
        (track, changes),
        (
            vec![common::sysex(3, 0xF0, &[0x7E, 0x7F, 9, 1, 2, 3, 4, 0xF7])],
            vec![]
        )
    );
    // A group-wide SysEx7 behind a channel-addressed lyric falls under its channel prefix and is listed as BehindPrefix.
    let lyric_ch3: &[u32] = &[0xD002_0201, 0x6C61_0000, 0, 0];
    let sysex: &[u32] = &[0x3002_7E7F, 0];
    let (_, changes) = clip(&[TEMPO, METER, CLICK, (0, lyric_ch3), (10, sysex)])
        .to_smf(&COARSE)
        .unwrap();
    assert_eq!(
        changes,
        [change(
            At::Clip(ClipPlace::After(4)),
            ChangeKind::BehindPrefix
        )]
    );
    // A first 4/4 more than one bar after tick 0 keeps earlier bar lines, begins a fresh bar at 2400, and lists StateWritten.
    let (smf, changes) = clip(&[(2400, TEMPO.1), (2400, METER.1)])
        .to_smf(&COARSE)
        .unwrap();
    let music = smf.music().unwrap();
    let lines: Vec<u64> = music[0]
        .bars()
        .bar_lines(0, 5000, 10)
        .unwrap()
        .map(|line| line.tick)
        .collect();
    assert_eq!(lines, [0, 1920, 2400, 4320]);
    assert_eq!(
        changes
            .iter()
            .filter(|c| **c == change(At::File, ChangeKind::StateWritten))
            .count(),
        3
    );
    // `begin_bars` avoids colliding with the preceding meter's numerator before Start of Clip.
    let three_four: &[u32] = &[0xD010_0001, 0x0302_0800, 0, 0];
    let mut with_start = clip(&[]);
    with_start.set_start(2400).unwrap();
    let mut before = with_start.add_before();
    before.message(0, message(TEMPO.1)).unwrap();
    before.message(0, message(three_four)).unwrap();
    before.done().unwrap();
    let second_meter = clip_with(480, &[(960, METER.1)]).after.pop().unwrap();
    with_start.before.push(second_meter);
    let _ = with_start.settle();
    let (smf, _) = with_start.to_smf(&COARSE).unwrap();
    let music = smf.music().unwrap();
    let lines: Vec<u64> = music[0]
        .bars()
        .bar_lines(0, 4400, 10)
        .unwrap()
        .map(|line| line.tick)
        .collect();
    assert_eq!(lines, [0, 960, 2400, 4320]);
}

#[test]
fn channel_messages_of_midi_1_pass_as_they_are() {
    let (track, changes) = body_as_smf(
        &[
            (0, &[0x2090_3C64]),
            (1, &[0x2090_3C00]),
            (1, &[0x20B0_5821]),
        ],
        COARSE,
    );
    let wanted = [
        common::channel(0, &[0x90, 60, 100]),
        common::channel(1, &[0x90, 60, 0]),
        common::channel(1, &[0xB0, 88, 33]),
    ];
    assert_eq!((track, changes), (wanted.to_vec(), vec![]));
}

// ------------------------------------------------------------------------------------------ there and back

/// The clip can be written once its places are settled, and nothing in it is found wrong.
fn check_written(mut clip: Clip) {
    clip.settle_places().unwrap();
    let written = clip.write().unwrap();
    let reading = read(&written.bytes, &ReadOptions::new(u32::MAX)).unwrap();
    assert!(
        reading.report.worst() <= Level::Exact,
        "{:?}",
        reading.report.findings()
    );
    let Content::Clip(again) = reading.content else {
        panic!("no clip")
    };
    if written.changes.is_empty() {
        assert_eq!(clip.same_content(&again), Ok(()));
    }
}

/// Port, channel, start, end, key and velocity of a note.
type Sounds = (u8, u8, u64, u64, u8, u8, Option<u8>);

/// All notes by port, channel and key, and for each the end that it has.
fn notes(smf: &Smf, pattern: usize) -> Vec<Sounds> {
    let all = smf.music().unwrap();
    let mut notes = all[pattern]
        .notes()
        .all()
        .iter()
        .map(|note| {
            let NoteEnd { tick, release, .. } = note.end.unwrap();
            let velocity = note.velocity.unwrap();
            // A Note On that ends a note says nothing of the release; in MIDI 2.0 that is 8000, 64 of 127.
            let release = release.map_or(64, |release| release.high.get());
            (
                note.port.unwrap_or(0),
                note.channel.get(),
                note.start.at,
                tick.at,
                note.key.unwrap().get(),
                velocity.high.get(),
                Some(release),
            )
        })
        .collect::<Vec<_>>();
    notes.sort_unstable();
    notes
}

/// When each tempo and each meter holds, in seconds and in bars.
fn beats(smf: &Smf, pattern: usize) -> (Vec<(u64, NonZeroU32)>, Vec<(u64, [u8; 4])>) {
    let all = smf.music().unwrap();
    let mut tempos = all[pattern]
        .tempo_map()
        .changes()
        .map(|change| (change.tick, change.ten_nanos))
        .collect::<Vec<_>>();
    tempos.dedup_by_key(|change| change.1);
    let meters = all[pattern].bars().meters().map(|change| {
        let meter = change.signature;
        (
            change.tick,
            [
                meter.numerator,
                meter.denominator_power,
                meter.clocks_in_click,
                meter.thirty_seconds,
            ],
        )
    });
    (tempos, meters.collect())
}

/// The state of all channels at the end, by port and channel: controllers, program and bank, parameters, bend and pressure.
fn states(smf: &Smf, pattern: usize) -> BTreeMap<(u8, u8), String> {
    let all = smf.music().unwrap();
    let cursor = all[pattern].state_at(u64::MAX).unwrap();
    cursor
        .states()
        .all()
        .iter()
        .map(|placed| {
            let state = &placed.state;
            // Numbers of parameters, the bank and 88 are parts of other messages; those that wait for nothing more are gone.
            let numbers =
                (0..120).filter(|number| !matches!(number, 0 | 6 | 32 | 38 | 88 | 98..=101));
            let controllers = numbers
                .map(|number| state.controller(midi_format::value::U7::new(number).unwrap()))
                .collect::<Vec<_>>();
            let parameters = state
                .parameters()
                .map(|(parameter, value)| (parameter, value.bits14()))
                .filter(|(_, value)| value.is_some());
            let bank = |half: Option<midi_format::value::U7>| half.unwrap_or_default();
            let program = state.program().map(|program| {
                (
                    program.program,
                    bank(program.bank.high),
                    bank(program.bank.low),
                )
            });
            let place = (placed.port, placed.channel.get());
            (
                place,
                format!(
                    "{:?}",
                    (
                        controllers,
                        parameters.collect::<Vec<_>>(),
                        program,
                        state.bend(),
                        state.pressure()
                    )
                ),
            )
        })
        .collect()
}

/// The number of the group that the caller has chosen for an event.
fn chosen(groups: Groups<'_>, track: usize, port: Option<u8>) -> u8 {
    let port = port.unwrap_or(0);
    match groups {
        Groups::ByPort => port,
        Groups::Ports(groups) => groups[usize::from(port)].get(),
        Groups::Tracks(groups) => groups[track].get(),
        _ => unreachable!("the tests make no others"),
    }
}

/// The places with this kind of entry.
fn places_of(changes: &[Change], wanted: impl Fn(&ChangeKind) -> bool) -> Vec<At> {
    changes
        .iter()
        .filter(|change| wanted(&change.kind))
        .map(|change| change.at)
        .collect()
}

/// Every note is there, with its end or with that which the list tells.
fn check_notes(
    smf: &Smf,
    options: ToClip<'_>,
    changes: &[Change],
    back: &Smf,
    name: &dyn std::fmt::Debug,
) {
    let all = smf.music().unwrap();
    let mut found = notes(back, 0);
    let mut others = Vec::new();
    for note in all[options.pattern.unwrap_or(0)].notes().all() {
        let place = at(note.spot.track, note.spot.event);
        let ended = changes.iter().find_map(|change| match change.kind {
            ChangeKind::NoteEnded { tick } if change.at == place => Some(tick),
            _ => None,
        });
        let NoteEnd { tick, release, .. } = note.end.unwrap();
        let release = release.map_or(64, |release| release.high.get());
        let group = chosen(options.groups, note.spot.track, note.port);
        let velocity = note.velocity.unwrap().high.get();
        let told = |end, release| {
            (
                group,
                note.channel.get(),
                note.start.at,
                end,
                note.key.unwrap().get(),
                velocity,
                release,
            )
        };
        match ended {
            Some(tick) => others.push(told(tick, None)),
            None => {
                let told = told(tick.at, Some(release));
                let same = found.iter().position(|found| *found == told);
                found.swap_remove(same.unwrap_or_else(|| {
                    panic!("{name:?}: {told:?} is not among {found:?}, {changes:?}")
                }));
            }
        }
    }
    // What the list says of the others has no release velocity.
    let mut found = found
        .into_iter()
        .map(|note| (note.0, note.1, note.2, note.3, note.4, note.5, None))
        .collect::<Vec<_>>();
    found.sort_unstable();
    others.sort_unstable();
    assert_eq!(others, found, "{name:?}: {changes:?}");
}

/// The channels that are parted or joined are listed. The state of all others is the same at the end, if `has_states`.
fn check_channels(
    smf: &Smf,
    options: ToClip<'_>,
    changes: &[Change],
    back: &Smf,
    has_states: bool,
    name: &dyn std::fmt::Debug,
) {
    let pattern = options.pattern.unwrap_or(0);
    let all = smf.music().unwrap();
    // Port, channel and group, in the order of the first message.
    let mut ways: Vec<(u8, u8, u8)> = Vec::new();
    let (mut parted, mut joined) = (Vec::new(), Vec::new());
    for timed in all[pattern].events().unwrap() {
        let What::Channel(message) = &timed.event.what else {
            continue;
        };
        let way = (
            timed.port.unwrap_or(0),
            message.channel.get(),
            chosen(options.groups, timed.spot.track, timed.port),
        );
        if timed.after_end || ways.contains(&way) {
            continue;
        }
        if ways
            .iter()
            .any(|other| (other.0, other.1) == (way.0, way.1))
        {
            parted.push((at(timed.spot.track, timed.spot.event), way.2));
        }
        if ways
            .iter()
            .any(|other| (other.1, other.2) == (way.1, way.2))
        {
            joined.push((at(timed.spot.track, timed.spot.event), way.2));
        }
        ways.push(way);
    }
    let listed = |wanted: fn(&ChangeKind) -> Option<Group>| {
        changes
            .iter()
            .filter_map(|change| Some((change.at, wanted(&change.kind)?.get())))
            .collect::<Vec<_>>()
    };
    parted.sort_unstable();
    joined.sort_unstable();
    assert_eq!(
        listed(|kind| if let ChangeKind::ChannelParted(group) = kind {
            Some(*group)
        } else {
            None
        }),
        parted,
        "{name:?}"
    );
    assert_eq!(
        listed(|kind| if let ChangeKind::ChannelJoined(group) = kind {
            Some(*group)
        } else {
            None
        }),
        joined,
        "{name:?}"
    );
    if !has_states {
        return;
    }
    let (old, new) = (states(smf, pattern), states(back, 0));
    for (port, channel, group) in &ways {
        let same = |other: &&(u8, u8, u8)| {
            (other.0, other.1) == (*port, *channel) || (other.1, other.2) == (*channel, *group)
        };
        if ways.iter().filter(same).count() == 1 {
            assert_eq!(
                old.get(&(*port, *channel)),
                new.get(&(*group, *channel)),
                "{name:?}"
            );
        }
    }
}

/// Every key signature is there, and each that holds for a track which has another one is listed.
fn check_keys(
    smf: &Smf,
    options: ToClip<'_>,
    changes: &[Change],
    back: &Smf,
    name: &dyn std::fmt::Debug,
) {
    let first = options.pattern.unwrap_or(0);
    let all = smf.music().unwrap();
    let events = all[first]
        .events()
        .unwrap()
        .filter(|timed| !timed.after_end)
        .collect::<Vec<_>>();
    let is_sent = |what: &What| matches!(what, What::Channel(_) | What::SysEx(_) | What::Escape(_));
    let mut used = events.iter().filter(|timed| is_sent(&timed.event.what));
    let mut used = used
        .by_ref()
        .map(|timed| chosen(options.groups, timed.spot.track, timed.port))
        .collect::<BTreeSet<_>>();
    if used.is_empty() {
        used.insert(0);
    }
    // For each group, and each channel or all, the key of each track.
    let mut tracks: BTreeMap<_, BTreeMap<usize, _>> = BTreeMap::new();
    let (mut sent, mut wanted) = (Vec::new(), BTreeSet::new());
    let mut rest = events.as_slice();
    while let Some(tick) = rest.first().map(|timed| timed.tick.at) {
        let (here, behind) = rest.split_at(rest.partition_point(|timed| timed.tick.at == tick));
        rest = behind;
        let mut last = BTreeMap::new();
        for timed in here {
            let Some(Meta::KeySignature(key)) = timed.meta() else {
                continue;
            };
            let channel = timed.prefix.map(|channel| channel.get());
            let own = [chosen(options.groups, timed.spot.track, timed.port)].into();
            for group in if timed.spot.track == first && channel.is_none() {
                &used
            } else {
                &own
            } {
                sent.push((*group, tick, channel, key.sharps, key.minor));
                tracks
                    .entry((*group, channel))
                    .or_default()
                    .insert(timed.spot.track, key);
                last.insert(
                    (*group, channel),
                    (at(timed.spot.track, timed.spot.event), key),
                );
            }
        }
        for (address, (at, key)) in last {
            if tracks[&address].values().any(|other| *other != key) {
                wanted.insert((address, at));
            }
        }
    }
    let mut wanted = wanted.into_iter().map(|(_, at)| at).collect::<Vec<_>>();
    wanted.sort_unstable();
    assert_eq!(
        places_of(changes, |kind| *kind == ChangeKind::KeySignatureForAll),
        wanted,
        "{name:?}"
    );
    let all = back.music().unwrap();
    let mut found = all[0]
        .events()
        .unwrap()
        .filter_map(|timed| {
            let Some(Meta::KeySignature(key)) = timed.meta() else {
                return None;
            };
            Some((
                timed.port.unwrap_or(0),
                timed.tick.at,
                timed.prefix.map(|channel| channel.get()),
                key.sharps,
                key.minor,
            ))
        })
        .collect::<Vec<_>>();
    sent.sort_unstable();
    found.sort_unstable();
    assert_eq!(sent, found, "{name:?}");
}

struct Tally {
    made: usize,
    refused: Vec<(At, Why)>,
    changes: Vec<Change>,
}

/// To a clip, to a file, and to a clip again; everything that is not listed is the same.
fn check_both_ways(smf: &Smf, options: ToClip<'_>, name: &dyn std::fmt::Debug) -> Tally {
    let before = smf.try_clone().unwrap();
    let made = smf.to_clip(&options);
    assert_eq!(&before, smf, "{name:?}: changed");
    let (clip, changes) = match made {
        Ok(made) => made,
        Err(WriteError::Refused(refused)) => {
            assert!(!refused.is_empty());
            let refused = refused
                .iter()
                .map(|refusal| (refusal.at, refusal.why))
                .collect();
            return Tally {
                made: 0,
                refused,
                changes: vec![],
            };
        }
        Err(error) => panic!("{name:?}: {error}"),
    };
    assert!(changes.is_sorted_by_key(|change| change.at));
    let is_off = |change: &Change| matches!(change.kind, ChangeKind::OffClock | ChangeKind::OffBar);
    assert_eq!(
        clip.write().is_err(),
        changes.iter().any(is_off),
        "{name:?}"
    );
    check_written(clip.try_clone().unwrap());

    let (back, back_changes) = clip
        .to_smf(&COARSE)
        .unwrap_or_else(|error| panic!("{name:?}: {error:?}"));
    let written = back
        .write(&WRITING)
        .unwrap_or_else(|error| panic!("{name:?}: {error:?}"));
    let reading = common::open(&written.bytes, Habits::NONE);
    assert!(
        reading.report.worst() <= Level::Exact,
        "{name:?}: {:?}",
        reading.report.findings()
    );

    let pattern = options.pattern.unwrap_or(0);
    let has = |wanted: fn(&ChangeKind) -> bool| {
        changes
            .iter()
            .chain(&back_changes)
            .any(|change| wanted(&change.kind))
    };
    check_notes(smf, options, &changes, &back, name);
    if !has(|kind| matches!(kind, ChangeKind::BehindPrefix)) {
        check_keys(smf, options, &changes, &back, name);
    }
    let is_in_frames = matches!(smf.division, Division::Frames(..));
    let lost_meter = changes.iter().any(|change| {
        let At::Event(place) = change.at else {
            return false;
        };
        let what = &smf.tracks[place.track].events[place.event].what;
        let is_meter = matches!(
            what,
            What::Meta(Meta::TimeSignature(_)) | What::MetaLonger(Meta::TimeSignature(_), _)
        );
        change.kind == ChangeKind::NotCarried && is_meter
    });
    if !is_in_frames && !lost_meter {
        assert_eq!(beats(smf, pattern), beats(&back, 0), "{name:?}");
    }
    if is_in_frames {
        let (old, new) = (&smf.music().unwrap()[0], &back.music().unwrap()[0]);
        for note in old.notes().all() {
            assert_eq!(
                old.tempo_map().seconds_at(note.start.at),
                new.tempo_map().seconds_at(note.start.at),
                "{name:?}"
            );
        }
    }
    let unused = changes.iter().any(|change| {
        let At::Event(place) = change.at else {
            return false;
        };
        change.kind == ChangeKind::NotCarried
            && matches!(
                smf.tracks[place.track].events[place.event].what,
                What::Channel(_)
            )
    });
    let translated = unused || has(|kind| matches!(kind, ChangeKind::Translated(_)));
    check_channels(smf, options, &changes, &back, !translated, name);

    // The second time nothing is lost any more, but the low bits of velocities. And a value that a step has made is a message of
    // its own then, behind which comes that of the step again.
    let has_88 = |event: &Event| match &event.what {
        What::Channel(message) => matches!(message.to_bytes().as_slice(), [0xB0..=0xBF, 88, _]),
        _ => false,
    };
    let is_fine = smf
        .tracks
        .iter()
        .any(|track| track.events.iter().any(has_88));
    let (again, _) = back
        .to_clip(
            &options
                .prefer
                .map_or(DEFAULT, |encoding| DEFAULT.with_prefer(encoding)),
        )
        .unwrap_or_else(|error| panic!("{name:?}: {error:?}"));
    let lasting = |clip| {
        let mut groups = by_group(clip);
        if is_fine {
            coarse_velocities(&mut groups);
        }
        leave_out_stepped(&mut groups);
        groups
    };
    assert_eq!(lasting(&clip), lasting(&again), "{name:?}");
    Tally {
        made: 1,
        refused: vec![],
        changes,
    }
}

/// Of each velocity only the upper seven bits stay.
fn coarse_velocities(groups: &mut [Vec<(u64, Vec<u32>)>]) {
    for (_, words) in groups
        .iter_mut()
        .flatten()
        .filter(|(_, words)| matches!(words[0] >> 20 & 0xF0F, 0x408 | 0x409))
    {
        words[1] &= 0xFE00_0000;
    }
}

/// Leaves out the values of parameters that follow a controller 96 or 97 of their channel, up to its next other message.
fn leave_out_stepped(groups: &mut [Vec<(u64, Vec<u32>)>]) {
    for group in groups {
        let mut is_behind = [false; 16];
        group.retain(|(_, words)| {
            if words[0] >> 28 != 4 {
                return true;
            }
            let is_behind = &mut is_behind[(words[0] >> 16 & 0xF) as usize];
            let is_value = matches!(words[0] >> 20 & 0xF, 2 | 3);
            if !is_value {
                *is_behind = words[0] >> 20 & 0xF == 0xB && matches!(words[0] >> 8 & 0x7F, 96 | 97);
            }
            !(is_value && *is_behind)
        });
    }
}

/// The messages of each group in their order, without those that a file cannot give back.
fn by_group(clip: &Clip) -> Vec<Vec<(u64, Vec<u32>)>> {
    let mut groups = vec![Vec::new(); 16];
    for (tick, words) in words(clip) {
        // The name of the composition is listed on the way back. Names, copyrights, keys and texts of the first track may
        // stand elsewhere among those of their tick.
        if words[0] >> 28 == 0xD {
            continue;
        }
        groups[(words[0] >> 24 & 0xF) as usize].push((tick, words));
    }
    groups
}

/// All texts of a file that both kinds have, as characters; of lyrics what is sung.
fn sung(smf: &Smf) -> Vec<(u64, u8, String)> {
    let all = smf.music().unwrap();
    let mut sung = Vec::new();
    for text in all[0].texts(Some(Encoding::Windows1252)).unwrap() {
        let kind = match text.kind {
            TextKind::Text => 1,
            TextKind::Copyright => 2,
            _ => continue,
        };
        sung.push((text.tick.at, kind, text.content.text));
    }
    for lyric in all[0].lyrics(Some(Encoding::Windows1252)).unwrap() {
        for piece in lyric.pieces {
            sung.push((lyric.tick.at, 5, format!("{:?}", piece.part)));
        }
    }
    sung.sort();
    sung
}

#[test]
fn a_whole_song_there_and_back() {
    let conductor = cat(&[
        &meta(3, b"Song"),
        &meta(2, b"me"),
        &meta(0x51, &[7, 0xA1, 0x20]),
        &meta(0x58, &[3, 2, 24, 8]),
        &meta(0x59, &[2, 0]),
        &[0x8B, 0x20],
        &meta(0x51, &[9, 0x27, 0xC0])[1..],
        &[0],
        &meta(0x58, &[4, 2, 12, 8])[1..],
        EOT,
    ]);
    let voice = cat(&[
        &[
            0, 0xC0, 40, 0, 0xB0, 7, 100, 0, 0xB0, 101, 0, 0, 0xB0, 100, 1, 0, 0xB0, 6, 65, 0,
            0xB0, 38, 3,
        ],
        &meta(5, b"Hel"),
        NOTE,
        &meta(5, b"lo "),
        &[0, 0xE0, 5, 70],
        NOTE,
        &meta(5, b"\r"),
        &meta(1, "Zoë".as_bytes()),
        EOT,
    ]);
    let other = cat(&[
        &meta(0x21, &[4]),
        &[0, 0xB9, 0, 1, 0, 0xB9, 32, 2, 0, 0xC9, 3],
        NOTE,
        &[0, 0xF0, 3, 0x7D, 1, 0xF7],
        EOT,
    ]);
    let smf = smf(&file(1, 480, &[&conductor, &voice, &other]));
    let (clip, changes) = smf.to_clip(&DEFAULT).unwrap();
    assert_eq!(changes, []);
    let (back, changes) = clip.to_smf(&COARSE).unwrap();
    assert_eq!(changes, []);
    assert_eq!(sung(&smf), sung(&back));
    check_both_ways(&smf, DEFAULT, &"song");
    // A file that was made is the same after both ways.
    let (clip, _) = back.to_clip(&DEFAULT).unwrap();
    assert_eq!(tracks(&clip.to_smf(&COARSE).unwrap().0), tracks(&back));
}

/// Takes everything as it is, and ends what has no end.
fn decided(mut smf: Smf) -> Smf {
    let _ = smf.settle();
    smf.take_in_after_end().unwrap();
    smf.leave_out_damaged().unwrap();
    if matches!(smf.format, Format::Other(_)) {
        smf.format = Format::Together;
    }
    if matches!(smf.division, Division::Unknown(_)) {
        smf.division = Division::Quarter(NonZeroU16::new(96).unwrap());
    }
    // Then the notes stay open, and the conversion is refused.
    if let Err(error) = smf.end_open_notes(OpenEnd::AtEndOfTrack) {
        assert!(
            matches!(&error, EditError::SysExParted(notes) if !notes.is_empty()),
            "{error:?}"
        );
    }
    smf
}

/// All ports, or many tracks, into one group; or into three by turns.
static ONE_GROUP: [Group; 512] = [Group::MIN; 512];
static BY_TURNS: LazyLock<Vec<Group>> = LazyLock::new(|| {
    (0..512)
        .map(|number| Group::new((number % 3) as u8).unwrap())
        .collect()
});

fn options_for(smf: &Smf) -> Vec<ToClip<'static>> {
    let groups = [
        Groups::Ports(&ONE_GROUP),
        Groups::Ports(&BY_TURNS),
        Groups::Tracks(&ONE_GROUP),
        Groups::Tracks(&BY_TURNS),
    ];
    let groups = groups.map(|groups| LENIENT.with_groups(groups));
    if smf.format != Format::Patterns {
        return [&[DEFAULT, LENIENT][..], &groups].concat();
    }
    let patterns = (0..smf.tracks.len())
        .flat_map(|track| [LENIENT, groups[0]].map(|options| options.with_pattern(track)));
    patterns.collect()
}

#[test]
fn good_irregular_and_bad_files_both_ways() {
    let (mut made, mut refused) = (0, 0);
    for (name, bytes) in [
        files::good(),
        files::irregular(),
        files::bad(),
        vec![("RMID", files::rmid())],
    ]
    .concat()
    {
        let Ok(reading) = common::try_read(&bytes, Habits::NONE) else {
            continue;
        };
        let Content::Standard(smf) = reading.content else {
            continue;
        };
        for smf in [smf.try_clone().unwrap(), decided(smf)] {
            for options in options_for(&smf) {
                let tally = check_both_ways(&smf, options, &name);
                made += tally.made;
                refused += tally.refused.len();
            }
        }
    }
    println!("{made} made, {refused} refusals");
    assert!(made > 150 && refused > 10, "{made} {refused}");
}

#[test]
fn files_by_chance_both_ways() {
    let sound = [files::good(), files::irregular()]
        .concat()
        .into_iter()
        .map(|(_, bytes)| bytes);
    let base = sound.filter(|bytes| bytes.len() < 2000).collect::<Vec<_>>();
    let rounds = std::env::var("CONVERT_ROUNDS").map_or(5_000, |rounds| rounds.parse().unwrap());
    let mut made = 0;
    for index in 0..rounds {
        let bytes = mutate(&base, 0xC11B, index);
        let Ok(reading) = common::try_read(&bytes, Habits::NONE) else {
            continue;
        };
        let Content::Standard(smf) = reading.content else {
            continue;
        };
        let smf = if index % 4 == 0 { smf } else { decided(smf) };
        for options in options_for(&smf) {
            made += check_both_ways(&smf, options, &common::hex(&bytes)).made;
        }
    }
    assert!(made > rounds as usize / 4, "{made}");
}

/// Files with several tracks on few channels, keys and ports, so that their notes, controllers and key signatures meet; the
/// port can change inside a track. The caller parts and joins them by chance too.
#[test]
fn several_tracks_by_chance() {
    let mut rng = Rng(0x00C0_FFEE);
    let rounds = std::env::var("CONVERT_ROUNDS").map_or(6000, |rounds| rounds.parse().unwrap());
    let (mut made, mut refused, mut kinds) = (0, 0, BTreeMap::new());
    for _ in 0..rounds {
        // Parts of parameters and banks are rarely whole, and then the states are not compared.
        let has_parts = rng.below(3) == 0;
        let tracks = (0..1 + rng.below(4))
            .map(|_| {
                let mut track = if rng.below(3) == 0 {
                    meta(0x21, &[rng.below(3) as u8])
                } else {
                    vec![]
                };
                for _ in 0..rng.below(16) {
                    let (delta, channel, key) = (
                        rng.below(4) as u8,
                        rng.below(2) as u8,
                        60 + rng.below(2) as u8,
                    );
                    let value = [0, 1, 64, 127][rng.below(4)];
                    let control = |controller| vec![delta, 0xB0 | channel, controller, value];
                    track.extend(match rng.below(24) {
                        0..7 => vec![delta, 0x90 | channel, key, 1 + rng.below(127) as u8],
                        7..14 => vec![delta, 0x80 | channel, key, value],
                        14 => control(123),
                        15 => [&[delta][..], &meta(0x21, &[rng.below(3) as u8])[1..]].concat(),
                        16 => [&[delta][..], &meta(0x59, &[rng.below(3) as u8, 0])[1..]].concat(),
                        17 => control(88),
                        18 => control(7),
                        19 => vec![delta, 0xE0 | channel, value, key],
                        20 => vec![delta, 0xC0 | channel, value],
                        21 if has_parts => control([0, 32, 98, 99, 100, 101][rng.below(6)]),
                        22 if has_parts => control([6, 38, 96, 97][rng.below(4)]),
                        // A whole parameter, and a step from it.
                        _ => [
                            &[delta, 0xB0 | channel, 101, 0, 0, 0xB0 | channel, 100, 0][..],
                            &[0, 0xB0 | channel, 6, 2, 0, 0xB0 | channel, 38, value],
                            &[1, 0xB0 | channel, 96, 0][..4 * rng.below(2)],
                        ]
                        .concat(),
                    });
                }
                track.extend(EOT);
                track
            })
            .collect::<Vec<_>>();
        let bytes = file(1, 96, &tracks.iter().map(Vec::as_slice).collect::<Vec<_>>());
        let smf = decided(smf(&bytes));
        let groups = (0..4)
            .map(|_| Group::new(rng.below(3) as u8).unwrap())
            .collect::<Vec<_>>();
        for groups in [
            Groups::ByPort,
            Groups::Ports(&groups),
            Groups::Tracks(&groups),
        ] {
            let tally = check_both_ways(
                &smf,
                DEFAULT.with_groups(groups),
                &(groups, common::hex(&bytes)),
            );
            made += tally.made;
            // The end of a note can go to another group than the note, and nothing else is wrong.
            assert!(
                tally
                    .refused
                    .iter()
                    .all(|(_, why)| *why == Why::NoteWithoutEnd
                        && matches!(groups, Groups::Tracks(_)))
            );
            refused += usize::from(tally.made == 0);
            for change in tally.changes {
                let kind = format!("{:?}", change.kind);
                *kinds
                    .entry(kind.split([' ', '(']).next().unwrap().to_owned())
                    .or_insert(0) += 1;
            }
        }
    }
    println!("{made} made, {refused} refused, {kinds:?}");
    assert!(
        made > rounds * 2 && refused > rounds / 20,
        "{made} {refused}"
    );
    for kind in [
        "NoteEnded",
        "ChannelParted",
        "ChannelJoined",
        "KeySignatureForAll",
        "Stepped",
    ] {
        assert!(
            kinds.get(kind).is_some_and(|times| *times > rounds / 20),
            "{kind}: {kinds:?}"
        );
    }
}

/// Packets by chance, right ones and wrong ones, as a clip.
#[test]
fn clips_by_chance() {
    let heads = [
        0x4090_3C00,
        0x4080_3C00,
        0x4090_3C00,
        0x4080_3C00,
        0x40B0_7B00,
        0x41B0_0700,
        0x40C0_0001,
        0x4020_0000,
        0x4030_0101,
        0x4060_3C00,
        0x2091_4064,
        0x2091_4000,
        0x10F8_0000,
        0x10F2_0102,
        0x3003_7D01,
        0x3010_4300,
        0x3030_0000,
        0xD010_0000,
        0xD210_0000,
        0xD010_0001,
        0xD010_0002,
        0xD010_0005,
        0xD001_0201,
        0xD010_0203,
        0xD010_0100,
        0xD010_0103,
        0xD010_0104,
        0xD010_0105,
        0x5003_017D,
        0xF000_0101,
        0x0010_1234,
        0x80AB_CDEF,
    ];
    let mut rng = Rng(0xC11F);
    let mut made = 0;
    let rounds = std::env::var("CONVERT_ROUNDS").map_or(20_000, |rounds| rounds.parse().unwrap());
    for _ in 0..rounds {
        let quarter = [480, 1, 32_767, 48_000, 65_535][rng.below(5)];
        let mut words = vec![0x0040_0000, 0x0030_0000 | quarter];
        // Some have a part before the start; there tempo and meter stand at tick 0.
        let front = rng.below(3) * rng.below(3);
        for number in 0..front + rng.below(12) {
            if number == front {
                words.extend([
                    0x0040_0000 | [0, 1, 700, 960][rng.below(4)] * u32::from(front > 0),
                    0xF020_0000,
                    0,
                    0,
                    0,
                ]);
            }
            let head: u32 = if number < front {
                [
                    0xD010_0000,
                    0xD010_0001,
                    0xD010_0002,
                    0x40C0_0001,
                    0x4080_3C00,
                ][number + rng.below(2)]
            } else {
                heads[rng.below(heads.len())]
            };
            words.extend([
                0x0040_0000
                    | [0, 1, 2, 480][rng.below(4)] * u32::from(number >= 3 || number >= front),
                head,
            ]);
            let size = match head >> 28 {
                0..=2 => 1,
                3 | 4 | 8 => 2,
                _ => 4,
            };
            let texts = [0x6162_0D0A, 0x6100_6200, 0xEFBB_BF61][rng.below(3)];
            let value = [
                rng.next() as u32,
                0x0402_0800,
                texts,
                0x1804_0000,
                0x0300_0000,
                50_000_000,
            ][rng.below(6)];
            words.extend([value, 0, 0].iter().take(size - 1));
        }
        words.extend([0x0040_0010, 0xF021_0000, 0, 0, 0]);
        let bytes = b"SMF2CLIP"
            .iter()
            .copied()
            .chain(words.iter().flat_map(|word| word.to_be_bytes()))
            .collect::<Vec<_>>();
        let Content::Clip(mut clip) = read(&bytes, &ReadOptions::new(u32::MAX)).unwrap().content
        else {
            panic!()
        };
        if rng.below(4) > 0 {
            let _ = clip.settle();
            clip.leave_out_damaged().unwrap();
        }
        made += usize::from(check_clip(&clip, &common::hex(&bytes)).is_ok());
    }
    assert!(made > rounds / 5, "{made}");
}

/// The words of all events of a clip with their ticks, the start among them.
fn in_order(clip: &Clip) -> Vec<(u64, Vec<u32>)> {
    let words = |message: &ClipMessage| {
        message
            .packets()
            .iter()
            .flat_map(|packet| packet.words().to_vec())
            .collect()
    };
    clip.before
        .iter()
        .chain(&clip.after)
        .map(|event| (event.tick().at, words(&event.message)))
        .collect()
}

/// All notes of a clip as [`notes`] gives those of a file, worked out from its words. A message that ends all notes ends those
/// that find no end of their own, or whose key begins again before it.
fn clip_notes(clip: &Clip, by: u64) -> Vec<Sounds> {
    // Each note, whether it waits for its end, and the tick of the first such message behind it.
    let mut notes: Vec<(Sounds, bool, Option<u64>)> = Vec::new();
    for (tick, words) in in_order(clip) {
        let word = words[0];
        let (is_two, group, status, channel) = (
            word >> 28 == 4,
            (word >> 24 & 0xF) as u8,
            word >> 20 & 0xF,
            (word >> 16 & 0xF) as u8,
        );
        if !is_two && word >> 28 != 2 {
            continue;
        }
        let (tick, number, value) = (
            tick / by,
            (word >> 8 & 0x7F) as u8,
            if is_two { words[1] >> 25 } else { word & 0x7F } as u8,
        );
        let mut waiting = notes
            .iter_mut()
            .filter(|(note, is_open, _)| *is_open && (note.0, note.1) == (group, channel));
        match status {
            9 if is_two || value > 0 => {
                for (note, is_open, mode) in waiting.filter(|(note, ..)| note.4 == number) {
                    if let Some(mode) = mode {
                        (note.3, *is_open) = (*mode, false);
                    }
                }
                // Velocity 0 would end a note in the file, so there it is 1.
                notes.push((
                    (group, channel, tick, 0, number, value.max(1), Some(64)),
                    true,
                    None,
                ));
            }
            8 | 9 => {
                if let Some((note, is_open, _)) = waiting.find(|(note, ..)| note.4 == number) {
                    (note.3, note.6, *is_open) =
                        (tick, Some(if status == 9 { 64 } else { value }), false);
                }
            }
            0xB if matches!(number, 120 | 123..=127) => {
                waiting.for_each(|(_, _, mode)| *mode = mode.or(Some(tick)))
            }
            _ => {}
        }
    }
    let ended = |(mut note, is_open, mode): (Sounds, bool, Option<u64>)| {
        if is_open {
            note.3 = mode.unwrap();
        }
        note
    };
    let mut notes = notes.into_iter().map(ended).collect::<Vec<_>>();
    notes.sort_unstable();
    notes
}

/// The tempo that holds for all groups, by tick, as [`beats`] gives it.
fn clip_tempos(clip: &Clip, by: u64) -> Vec<(u64, NonZeroU32)> {
    let tempos = in_order(clip)
        .into_iter()
        .filter(|(_, words)| words[0] & 0xF0FF_FFFF == 0xD010_0000)
        .collect::<Vec<_>>();
    let first = tempos.iter().map(|(_, words)| words[0]).min();
    let mut all = BTreeMap::from([(0, 50_000_000)]);
    // Whole microseconds.
    all.extend(
        tempos
            .iter()
            .filter(|(_, words)| Some(words[0]) == first)
            .map(|(tick, words)| (tick / by, (words[1] + 50) / 100 * 100)),
    );
    let mut all = all
        .into_iter()
        .map(|(tick, units)| (tick, NonZeroU32::new(units).unwrap()))
        .collect::<Vec<_>>();
    all.dedup_by_key(|tempo| tempo.1);
    all
}

/// The first bars of a clip from its start on, for the group whose meter holds for all: the tick at which each begins, or
/// behind which. `None` if a meter has no bars; then the clip states 4/4 to nobody. Bars end where a meter stands inside one that goes
/// on in the file, since both have the same numbers; a clip may have none there.
fn clip_bars(clip: &Clip, by: u64, most: usize) -> Option<(Vec<u64>, u64)> {
    let start = clip.start.map_or(0, |start| start.at);
    let quarter = u128::from(clip.ticks_per_quarter.unwrap().get()) / u128::from(by);
    let meters = in_order(clip)
        .into_iter()
        .filter(|(_, words)| words[0] & 0xF0FF_FFFF == 0xD010_0001)
        .collect::<Vec<_>>();
    let first = meters.iter().map(|(_, words)| words[0]).min();
    let mut all = BTreeMap::from([(start / by, 0x0402_0800)]);
    all.extend(
        meters
            .iter()
            .filter(|(_, words)| Some(words[0]) == first)
            .map(|(tick, words)| ((*tick).max(start) / by, words[1])),
    );
    let meters = all.into_iter().collect::<Vec<_>>();
    let mut lines = Vec::new();
    for (number, (from, meter)) in meters.iter().enumerate() {
        let [beats, power, notated, _] = meter.to_be_bytes();
        let below = 1_u128
            .checked_shl(power.into())?
            .saturating_mul(notated.into());
        let bar = u128::from(beats) * 32 * quarter;
        if !(1..=16).contains(&power) || below == 0 || bar < below {
            return None;
        }
        let next = meters.get(number + 1);
        for count in 0.. {
            let tick = from + u64::try_from((bar * count).div_ceil(below)).unwrap();
            if lines.len() == most {
                return Some((lines, u64::MAX));
            }
            if next.is_some_and(|next| tick >= next.0) {
                break;
            }
            lines.push(tick);
        }
        if let Some((tick, next)) = next
            && next >> 16 == meter >> 16
            && !(u128::from(tick - from) * below).is_multiple_of(bar)
        {
            return Some((lines, *tick));
        }
    }
    Some((lines, u64::MAX))
}

/// The notes with their ends, the tempo and the bars of a file are those of the clip from which it was made.
fn check_music(clip: &Clip, smf: &Smf, name: &dyn std::fmt::Debug) {
    let Division::Quarter(quarter) = smf.division else {
        panic!("no quarter notes")
    };
    let by = u64::from(clip.ticks_per_quarter.unwrap().get() / quarter);
    assert_eq!(clip_notes(clip, by), notes(smf, 0), "{name:?}");
    assert_eq!(clip_tempos(clip, by), beats(smf, 0).0, "{name:?}");
    if let Some((lines, until)) = clip_bars(clip, by, 20) {
        let start = clip.start.map_or(0, |start| start.at) / by;
        let music = smf.music().unwrap();
        let found = music[0]
            .bars()
            .bar_lines(start, until, 20)
            .unwrap()
            .map(|line| line.tick)
            .collect::<Vec<_>>();
        assert_eq!(lines, found, "{name:?}");
    }
}

/// A clip to a file with the same music that can be written and read, and to a clip again. The error is why it was refused.
fn check_clip(clip: &Clip, name: &dyn std::fmt::Debug) -> Result<Vec<Change>, Vec<(At, Why)>> {
    let mut changes = Vec::new();
    for options in [COARSE, FINE] {
        let (smf, listed) = match clip.to_smf(&options) {
            Ok(made) => made,
            made => return Err(refusals(made)),
        };
        assert!(listed.is_sorted_by_key(|change| change.at));
        check_music(clip, &smf, name);
        let written = smf
            .write(&WRITING)
            .unwrap_or_else(|error| panic!("{name:?}: {error:?}"));
        let reading = common::open(&written.bytes, Habits::NONE);
        assert!(
            reading.report.worst() <= Level::Exact,
            "{name:?}: {:?}",
            reading.report.findings()
        );
        let (again, _) = smf
            .to_clip(&LENIENT)
            .unwrap_or_else(|error| panic!("{name:?}: {error:?}"));
        check_written(again);
        changes = listed;
    }
    Ok(changes)
}

// ------------------------------------------------------------------------------------------ real files

fn files_below(folder: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_below(&path, found);
        } else {
            found.push(path);
        }
    }
}

/// The files of `local-data/test-midi-files`, or of the folder that `TEST_MIDI_FILES` names; without them nothing is tested.
#[test]
fn real_files_both_ways() {
    let usual = concat!(env!("CARGO_MANIFEST_DIR"), "/local-data/test-midi-files");
    let folder = std::env::var("TEST_MIDI_FILES").unwrap_or_else(|_| usual.to_owned());
    if !Path::new(&folder).is_dir() {
        assert!(
            std::env::var_os("TEST_MIDI_FILES").is_none(),
            "TEST_MIDI_FILES names no folder: {folder}"
        );
        eprintln!("skipped: no folder {folder}");
        return;
    }
    let mut paths = Vec::new();
    files_below(Path::new(&folder), &mut paths);
    let (mut smfs, mut clips) = ((0, 0, 0), (0, 0, 0));
    for path in paths {
        let Ok(reading) = common::try_read(&std::fs::read(&path).unwrap(), Habits::NONE) else {
            continue;
        };
        let name = path.file_name().unwrap();
        match reading.content {
            Content::Standard(smf) => {
                smfs.0 += 1;
                let as_read = options_for(&smf)
                    .iter()
                    .map(|options| check_both_ways(&smf, *options, &name).made)
                    .max();
                smfs.1 += as_read.unwrap_or(0);
                let smf = decided(smf);
                let tallies = options_for(&smf)
                    .iter()
                    .map(|options| check_both_ways(&smf, *options, &name))
                    .collect::<Vec<_>>();
                smfs.2 += usize::from(tallies.iter().any(|tally| tally.made > 0));
                if tallies.iter().all(|tally| tally.made == 0) {
                    println!("{name:?}: {:?}", tallies.last().map(|tally| &tally.refused));
                }
            }
            Content::Clip(mut clip) => {
                clips.0 += 1;
                clips.1 += usize::from(check_clip(&clip, &name).is_ok());
                let _ = clip.settle();
                clip.take_in_after_end().unwrap();
                clip.leave_out_damaged().unwrap();
                match check_clip(&clip, &name) {
                    Ok(changes) => {
                        clips.2 += 1;
                        println!("{name:?}: {changes:?}");
                    }
                    Err(refused) => println!("{name:?}: {refused:?}"),
                }
            }
            _ => panic!("{name:?}: neither a Standard MIDI File nor a clip"),
        }
    }
    println!("read, made as read, made once decided: {smfs:?} files, {clips:?} clips");
    assert!(smfs.2 > 0 && clips.2 > 0);
}

// ------------------------------------------------------------------------------------------ time

/// The time that this thread has worked, where Linux tells it: on a busy machine the clock on the wall says little.
fn worked() -> Option<Duration> {
    let told = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    Some(Duration::from_nanos(told.split(' ').next()?.parse().ok()?))
}

fn quickest(times: u32, run: impl Fn()) -> Duration {
    let once = || {
        let (start, before) = (Instant::now(), worked());
        run();
        worked()
            .zip(before)
            .map_or_else(|| start.elapsed(), |(now, before)| now - before)
    };
    (0..times).map(|_| once()).min().unwrap()
}

#[test]
fn the_time_grows_with_the_size() {
    let sysex: &[u8] = &[0, 0xF0, 3, 0x7D, 1, 0xF7];
    let parts: &[u8] = &[0, 0xF0, 2, 0x7D, 1, 0, 0xF7, 1, 1, 0, 0xF7, 2, 1, 0xF7];
    let starts: &[u8] = &[0, 0x90, 60, 100];
    let patterns: [(&str, &[u8], &[u8]); 9] = [
        ("notes", NOTE, &[]),
        ("notes at one tick", starts, &[1, 0xB0, 123, 0]),
        ("exclusive messages", sysex, &[]),
        ("exclusive messages in parts", parts, &[]),
        (
            "one message in many parts",
            &[0, 0xF7, 1, 1],
            &[0, 0xF7, 1, 0xF7],
        ),
        ("tempos", &[20, 0xFF, 0x51, 3, 7, 0xA1, 0x20], &[]),
        (
            "tempos at one tick",
            &[0, 0xFF, 0x51, 3, 7, 0xA1, 0x20],
            &[],
        ),
        (
            "lyrics",
            &[0, 0xFF, 5, 2, b'l', b'a', 1, 0xFF, 5, 1, b'\r'],
            &[],
        ),
        (
            "parameters",
            &[
                0, 0xB0, 101, 0, 0, 0xB0, 100, 0, 1, 0xB0, 6, 1, 0, 0xB0, 96, 0,
            ],
            &[],
        ),
    ];
    for (name, pattern, end) in patterns {
        let made = |size: usize, times: u32| {
            let front: &[u8] = if name == "one message in many parts" {
                &[0, 0xF0, 1, 0x7D]
            } else {
                &[]
            };
            let body = cat(&[front, &pattern.repeat(size), end]);
            let track = cat(&[&body, EOT]);
            let smf = smf(&file(1, 480, &[&track, &track, &track]));
            let clip = smf.to_clip(&DEFAULT).unwrap().0;
            let there = quickest(times, || drop(black_box(smf.to_clip(&DEFAULT).unwrap())));
            let back = quickest(times, || drop(black_box(clip.to_smf(&COARSE).unwrap())));
            [there, back]
        };
        // Three tracks: 140,000 events and more in the larger one.
        let (small, large) = (made(3_000, 4), made(48_000, 2));
        for (small, large) in small.into_iter().zip(large) {
            println!("{name}: {small:?}, then {large:?}");
            // 16 times the size: 256 times as long if the time grew with the square. In between the data leaves the cache of the
            // processor, and with that 65 times was measured on a busy machine.
            assert!(
                large <= small * 160 + Duration::from_millis(20),
                "{name}: {small:?}, then {large:?}"
            );
        }
    }
}

#[test]
fn click_before_start_inside_bar_does_not_shift_bars() {
    let mut clip = Clip::new(NonZeroU16::new(480).unwrap());
    clip.set_start(1920).unwrap();
    let click = ClipMessage::new(&[Packet::from_words(&[0xD010_0002, 0x1804_0000, 0, 0])
        .unwrap()
        .0])
    .unwrap();
    {
        let mut add = clip.add_before();
        add.tempo_bpm(0, Group::MIN, 120).unwrap();
        add.time_signature(0, Group::MIN, std::num::NonZeroU8::new(4).unwrap(), 4)
            .unwrap();
        add.message(480, click).unwrap();
        add.done().unwrap();
    }
    let (smf, changes) = clip.to_smf(&COARSE).unwrap();
    // Only the initial 4/4 is written; the mid-bar click before Start is NotCarried, and Start needs no StateWritten.
    let meters: Vec<_> = smf.tracks[0]
        .events
        .iter()
        .filter_map(|event| match event.what {
            What::Meta(Meta::TimeSignature(meter)) => {
                Some((event.tick().at, meter.numerator, meter.denominator_power))
            }
            _ => None,
        })
        .collect();
    assert_eq!(meters, [(0, 4, 2)]);
    assert!(changes.contains(&change(
        At::Clip(ClipPlace::Before(2)),
        ChangeKind::NotCarried
    )));
    assert!(
        !changes
            .iter()
            .any(|c| c.at == At::Clip(ClipPlace::Start) && c.kind == ChangeKind::StateWritten)
    );
    let lines: Vec<_> = smf.music().unwrap()[0]
        .bars()
        .bar_lines(0, 2000, 10)
        .unwrap()
        .map(|l| (l.tick, l.bar))
        .collect();
    assert_eq!(lines, [(0, 1), (1920, 2)]);
}

#[test]
fn divided_clip_bridge_meter_preserves_bar_count() {
    // 32,770 ticks/quarter is halved to 16,385; 3/8 at 0 and 65,540 (scaled: 0 and 32,770) must not round a bridge onto a
    // fractional bar line or create a phantom bar before 32,770.
    let mut clip = Clip::new(NonZeroU16::new(32_770).unwrap());
    let three_eight = ClipMessage::new(&[Packet::from_words(&[0xD010_0001, 0x0303_0800, 0, 0])
        .unwrap()
        .0])
    .unwrap();
    {
        let mut add = clip.add_before();
        add.tempo_bpm(0, Group::MIN, 120).unwrap();
        add.message(0, three_eight.try_clone().unwrap()).unwrap();
        add.done().unwrap();
    }
    {
        let mut add = clip.add_after();
        add.message(65_540, three_eight).unwrap();
        add.done().unwrap();
    }
    let (smf, _) = clip.to_smf(&COARSE).unwrap();
    assert_eq!(
        smf.division,
        Division::Quarter(NonZeroU16::new(16_385).unwrap())
    );
    let music = smf.music().unwrap();
    let bars = music[0].bars();
    let lines: Vec<_> = bars
        .bar_lines(0, 32_771, 10)
        .unwrap()
        .map(|l| (l.tick, l.bar))
        .collect();
    assert_eq!(lines, [(0, 1), (32_770, 2)]);
    let pos = bars.position(32_770).unwrap();
    assert_eq!((pos.bar, pos.beat), (2, 1));
}

#[test]
fn multi_event_lyric_behind_prefix_is_listed_once() {
    use midi_format::{
        message::packet::{Address, FlexText},
        value::Channel,
    };
    let mut clip = Clip::new(NonZeroU16::new(480).unwrap());
    {
        let mut add = clip.add_before();
        add.tempo_bpm(0, Group::MIN, 120).unwrap();
        add.time_signature(0, Group::MIN, std::num::NonZeroU8::new(4).unwrap(), 4)
            .unwrap();
        add.done().unwrap();
    }
    {
        let mut add = clip.add_after();
        let ch_lyric = ClipMessage::text(
            Group::MIN,
            Address::Channel(Channel::new(2).unwrap()),
            FlexText::Lyrics,
            "la",
        )
        .unwrap();
        add.message(0, ch_lyric).unwrap();
        add.text(0, Group::MIN, FlexText::Lyrics, "a\rb").unwrap();
        add.done().unwrap();
    }
    let (_, changes) = clip.to_smf(&COARSE).unwrap();
    let behind: Vec<_> = changes
        .iter()
        .filter(|c| c.kind == ChangeKind::BehindPrefix)
        .collect();
    assert_eq!(behind.len(), 1);
    assert_eq!(behind[0].at, At::Clip(ClipPlace::After(1)));
}

#[test]
fn sub_tick_start_meter_dropped_sysex_and_cc121_unused() {
    use midi_format::{
        message::{ChannelKind, ChannelMessage},
        report::Level,
        smf::{Division, Event, Format, Meta, Smf, Tempo, Tick, TimeSignature, Track, What},
        translate::Loss,
        value::{Channel, U7},
    };
    let ev = |tick, what| Event::new(Tick { at: tick, certain: true }, 0..0, Level::Exact, what).unwrap();

    // Tick-0 `1/64` at 4 TPQ is sub-tick (ignored by BarMap) but carried to the clip: must not also emit default 4/4 (`StateWritten`).
    let mut smf = Smf::new(Format::Single, Division::Quarter(NonZeroU16::new(4).unwrap())).unwrap();
    let mut track = Track::default();
    let sub = TimeSignature { numerator: 1, denominator_power: 6, clocks_in_click: 24, thirty_seconds: 8 };
    track.events.push(ev(0, What::Meta(Meta::TimeSignature(sub))));
    track.events.push(ev(0, What::Meta(Meta::Tempo(Tempo::new(500_000).unwrap()))));
    track.events.push(ev(0, What::Meta(Meta::EndOfTrack)));
    smf.tracks.push(track);
    let (_, changes) = smf.to_clip(&ToClip::default()).unwrap();
    assert!(!changes.iter().any(|c| c.kind == ChangeKind::StateWritten), "{changes:?}");

    // Dropped empty multi-part SysEx (`SysEx([])` @0 + `Escape([0xF7])` @10) emits `SysExEmpty` and NO bogus `Moved`.
    let mut smf = Smf::new(Format::Single, Division::Quarter(NonZeroU16::new(96).unwrap())).unwrap();
    let mut track = Track::default();
    track.events.push(ev(0, What::SysEx(vec![])));
    track.events.push(ev(10, What::Escape(vec![0xF7])));
    track.events.push(ev(10, What::Meta(Meta::EndOfTrack)));
    smf.tracks.push(track);
    let (_, changes) = smf.to_clip(&ToClip::default()).unwrap();
    assert!(changes.iter().any(|c| c.kind == ChangeKind::Translated(Loss::SysExEmpty)), "{changes:?}");
    assert!(!changes.iter().any(|c| matches!(c.kind, ChangeKind::Moved { .. })), "{changes:?}");

    // Unused RPN MSB followed by CC 121 flushes the RPN MSB as `NotCarried`.
    let mut smf = Smf::new(Format::Single, Division::Quarter(NonZeroU16::new(96).unwrap())).unwrap();
    let mut track = Track::default();
    let cc = |c, v| What::Channel(ChannelMessage { channel: Channel::MIN, kind: ChannelKind::Control { controller: U7::new(c).unwrap(), value: U7::new(v).unwrap() } });
    track.events.push(ev(0, cc(101, 0)));
    track.events.push(ev(10, cc(121, 0)));
    track.events.push(ev(10, What::Meta(Meta::EndOfTrack)));
    smf.tracks.push(track);
    let (_, changes) = smf.to_clip(&ToClip::default()).unwrap();
    assert!(
        changes.iter().any(|c| c.at == At::Event(EventPlace { track: 0, event: 0 }) && c.kind == ChangeKind::NotCarried),
        "{changes:?}"
    );
}
