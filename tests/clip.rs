//! MIDI Clip Files: the inventory `docs/research/standard/clip-file.md`, the rows C1 to C12 of the specification,
//! damage, and the way from the model to bytes and back.
//!
//! All expected bytes are written by hand from the inventory (M2-116 and the tables of M2-104).
#![cfg(feature = "alloc")]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]

mod common;
mod survey;

use std::{
    hint::black_box,
    num::{NonZeroU8, NonZeroU16, NonZeroU32},
    path::Path,
    time::{Duration, Instant},
};

use common::hex;
use midi_format::{
    clip::{
        Clip, ClipEvent, ClipMessage, ClipPlace,
        build::{MovedBeat, NewClipNote},
    },
    habit::Habits,
    message::packet::{
        Address, Attribute, FlexText, Manufacturer16, MixedSet, Packet, U4, Voice2, Voice2Kind,
    },
    read::{self, Content, FileKind, ReadOptions, Reading, RefusedKind},
    report::{ClipFault, FindingKind, Level, StretchKind},
    smf::{
        DamageReason, Tick, What,
        build::BuildError,
        edit::{Difference, EditError, OpenEnd},
        write::{At, Change, ChangeKind, LeftOut, Why, WriteError, Written},
    },
    value::{Channel, Group, U7, U14},
};
use survey::files::Rng;

// ------------------------------------------------------------------------------------------ bytes by hand

/// Section 6 of the inventory: 480 ticks a quarter, 120 a minute, 4/4, one bar.
const SMALLEST: &str = "
    53 4D 46 32 43 4C 49 50
    00 40 00 00
    00 30 01 E0
    00 40 00 00
    F0 20 00 00 00 00 00 00 00 00 00 00 00 00 00 00
    D0 10 00 00 02 FA F0 80 00 00 00 00 00 00 00 00
    D0 10 00 01 04 02 08 00 00 00 00 00 00 00 00 00
    00 40 07 80
    F0 21 00 00 00 00 00 00 00 00 00 00 00 00 00 00";

fn unhex(text: &str) -> Vec<u8> {
    text.split_whitespace()
        .map(|byte| u8::from_str_radix(byte, 16).unwrap())
        .collect()
}

const START: &[u32] = &[0xF020_0000, 0, 0, 0];
const END: &[u32] = &[0xF021_0000, 0, 0, 0];
const NOOP: &[u32] = &[0];
/// 120 a minute for the group 0, and 4/4.
const TEMPO: &[u32] = &[0xD010_0000, 50_000_000, 0, 0];
const METER: &[u32] = &[0xD010_0001, 0x0402_0800, 0, 0];
/// Note On and Note Off of MIDI 2.0, key 60, group 0, channel 0.
const ON: &[u32] = &[0x4090_3C00, 0x8000_0000];
const OFF: &[u32] = &[0x4080_3C00, 0x8000_0000];
/// Controller 7 of MIDI 2.0, and of MIDI 1.0.
const VOLUME: &[u32] = &[0x40B0_0700, 0xC800_0000];
const OLD_VOLUME: &[u32] = &[0x20B0_0764];
/// Set Profile On for the piano, channel 1 of group 1, from all to all: 20 bytes, `7E 00 0D 22 02`, two times
/// `7F 7F 7F 7F`, `7E 20 00 01 01`, `01 00`.
const PROFILE: &[u32] = &[
    0x3016_7E00,
    0x0D22_027F,
    0x3026_7F7F,
    0x7F7F_7F7F,
    0x3026_7F7E,
    0x2000_0101,
    0x3032_0100,
    0,
];

const fn dcs(ticks: u32) -> [u32; 1] {
    [0x0040_0000 | ticks]
}

const fn quarter(ticks: u32) -> [u32; 1] {
    [0x0030_0000 | ticks]
}

/// A file of these packets.
fn file(packets: &[&[u32]]) -> Vec<u8> {
    let words = packets.iter().flat_map(|packet| packet.iter());
    b"SMF2CLIP"
        .iter()
        .copied()
        .chain(words.flat_map(|word| word.to_be_bytes()))
        .collect()
}

/// A file whose parts before the start, 480 ticks a quarter included, and behind the end are right.
fn music(packets: &[&[u32]]) -> Vec<u8> {
    let frame: [&[u32]; 6] = [&dcs(0), &quarter(480), &dcs(0), START, TEMPO, METER];
    file(&[&frame[..], packets, &[&dcs(0), END]].concat())
}

// ------------------------------------------------------------------------------------------ reading with a full check

/// The words of a packet by its first four bits: M2-104 table 4.
const WORDS: [usize; 16] = [1, 1, 1, 2, 2, 4, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4];

/// The whole packets of a file with their places, read by hand.
fn packets(bytes: &[u8]) -> Vec<(u32, Vec<u32>)> {
    packets_behind(bytes, 0)
}

/// The same, if the header stands at `lead`.
fn packets_behind(bytes: &[u8], lead: usize) -> Vec<(u32, Vec<u32>)> {
    let mut at = lead + 8;
    let mut out = Vec::new();
    while at < bytes.len() {
        let size = 4 * WORDS[usize::from(bytes[at] >> 4)];
        let Some(own) = bytes.get(at..at + size) else {
            break;
        };
        let words = own
            .chunks(4)
            .map(|word| u32::from_be_bytes(word.try_into().unwrap()))
            .collect();
        out.push((u32::try_from(at).unwrap(), words));
        at += size;
    }
    out
}

fn clip(reading: &Reading) -> &Clip {
    let Content::Clip(clip) = &reading.content else {
        panic!("not a clip")
    };
    clip
}

/// All events in the order of the file.
fn events(clip: &Clip) -> impl Iterator<Item = &ClipEvent> {
    clip.profiles
        .iter()
        .chain(&clip.before)
        .chain(&clip.after)
        .chain(&clip.after_end)
}

fn words(message: &ClipMessage) -> Vec<Vec<u32>> {
    message
        .packets()
        .iter()
        .map(|packet| packet.words().to_vec())
        .collect()
}

fn has(reading: &Reading, kind: FindingKind) -> bool {
    reading
        .report
        .findings()
        .iter()
        .any(|finding| finding.kind == kind)
}

/// Reads a clip and checks what holds for every file: the account is whole, no packet is missing or invented, the times
/// are the sums of the clockstamps, and one damage makes everything Uncertain.
#[track_caller]
fn open(bytes: &[u8]) -> Reading {
    open_behind(bytes, 0)
}

/// The same for a clip whose header stands at `lead`.
#[track_caller]
fn open_behind(bytes: &[u8], lead: usize) -> Reading {
    let reading = read::read(bytes, &ReadOptions::new(u32::MAX))
        .unwrap_or_else(|refused| panic!("{refused}: {}", hex(bytes)));
    let clip = clip(&reading);
    let report = &reading.report;

    let mut at = 0;
    let mut places = events(clip)
        .map(ClipEvent::bytes)
        .collect::<Vec<_>>()
        .into_iter();
    for stretch in report.account() {
        assert!(
            stretch.bytes.start == at && stretch.bytes.end > at,
            "{stretch:?} at {at}: {}",
            hex(bytes)
        );
        if let StretchKind::Events(count) = stretch.kind {
            for _ in 0..count {
                let place = places
                    .next()
                    .unwrap_or_else(|| panic!("fewer events than the account has: {}", hex(bytes)));
                assert!(
                    place.start == at && place.end > at,
                    "{place:?} at {at}: {}",
                    hex(bytes)
                );
                at = place.end;
            }
        }
        assert!(
            stretch.bytes.end >= at
                && (stretch.bytes.end == at || !matches!(stretch.kind, StretchKind::Events(_)))
        );
        at = stretch.bytes.end;
    }
    assert_eq!(
        at as usize,
        bytes.len(),
        "the account ends early: {}",
        hex(bytes)
    );
    assert_eq!(
        places.next(),
        None,
        "an event that the account does not have: {}",
        hex(bytes)
    );

    // Every packet is in one event, but for the clockstamps, NOOP, and up to End of Clip the marks of the frame.
    let (mut wanted, mut ended, mut tick, mut ticks) = (Vec::new(), false, 0_u64, Vec::new());
    for (at, words) in packets_behind(bytes, lead) {
        // The status of type 0 has four bits; that of type F ten, with two of the form before them.
        let kind = (
            words[0] >> 28,
            words[0] >> 20 & 0xF,
            words[0] >> 16 & 0x0FFF,
        );
        match kind {
            (0, 0, _) => continue,
            (0, 4, _) => {
                tick += u64::from(words[0] & 0xF_FFFF);
                continue;
            }
            (0, 3, _) if !ended => continue,
            (0xF, _, 0x20 | 0x21) if !ended => {
                ended |= kind.2 == 0x21;
                continue;
            }
            _ => {}
        }
        ticks.push((at + 4 * words.len() as u32, tick));
        wanted.push(words);
    }
    let mut found = events(clip)
        .flat_map(|event| words(&event.message))
        .collect::<Vec<_>>();
    found.sort();
    wanted.sort();
    assert_eq!(found, wanted, "{}", hex(bytes));
    if !has(&reading, FindingKind::Clip(ClipFault::ClockstampRepeated)) {
        for event in events(clip).filter(|event| event.message.packets().len() == 1) {
            let place = ticks
                .binary_search_by_key(&event.bytes().end, |(end, _)| *end)
                .unwrap();
            assert_eq!(event.tick().at, ticks[place].1, "{event:?}: {}", hex(bytes));
        }
    }

    let damaged = report.findings().iter().any(|finding| finding.damage);
    assert_eq!(clip.timing_certain, !damaged);
    for finding in report.findings() {
        assert!(!finding.places().is_empty() && !finding.expected && finding.track.is_none());
        for place in finding.places() {
            assert!(
                place.bytes.start <= place.bytes.end && place.bytes.end as usize <= bytes.len(),
                "{finding:?}"
            );
            assert!(
                !damaged || place.tick.is_none_or(|tick| !tick.certain),
                "{finding:?}"
            );
        }
    }
    if damaged {
        assert!(
            events(clip).all(|event| event.level() >= Level::Uncertain && !event.tick().certain),
            "{}",
            hex(bytes)
        );
        assert!(
            [clip.start, clip.end]
                .iter()
                .flatten()
                .all(|tick| !tick.certain)
        );
    }
    let least = |kind| match kind {
        StretchKind::Lost => Level::Lost,
        StretchKind::Skipped => Level::Repaired,
        _ => Level::Exact,
    };
    assert!(
        report
            .account()
            .iter()
            .all(|stretch| report.worst() >= least(stretch.kind)),
        "{}",
        hex(bytes)
    );
    reading
}

/// All findings with their levels, whether they are damage, and the number of places.
fn findings(reading: &Reading) -> Vec<(FindingKind, Level, bool, usize)> {
    let told = reading.report.findings().iter();
    told.map(|finding| {
        (
            finding.kind,
            finding.level,
            finding.damage,
            finding.places().len(),
        )
    })
    .collect()
}

/// Reads a file that must have exactly these findings, none of them damage.
#[track_caller]
fn expect(bytes: &[u8], wanted: &[(FindingKind, Level)]) -> Reading {
    expect_behind(bytes, 0, wanted)
}

/// The same for a clip whose header stands at `lead`.
#[track_caller]
fn expect_behind(bytes: &[u8], lead: usize, wanted: &[(FindingKind, Level)]) -> Reading {
    let reading = open_behind(bytes, lead);
    let found = findings(&reading);
    assert_eq!(
        found
            .iter()
            .map(|(kind, level, ..)| (*kind, *level))
            .collect::<Vec<_>>(),
        wanted
    );
    assert!(found.iter().all(|(_, _, damage, _)| !damage), "{found:?}");
    reading
}

/// Reads a file that must have this damage, which makes all of it Uncertain.
#[track_caller]
fn expect_damage(bytes: &[u8], fault: ClipFault) -> Reading {
    let reading = open(bytes);
    let there = reading
        .report
        .findings()
        .iter()
        .any(|finding| finding.kind == FindingKind::Clip(fault) && finding.damage);
    assert!(
        there,
        "wanted {fault:?}, found {:?}",
        reading.report.findings()
    );
    reading
}

const fn fault(kind: ClipFault, level: Level) -> (FindingKind, Level) {
    (FindingKind::Clip(kind), level)
}

/// Tick and words of the events of a list, one packet each.
fn told(events: &[ClipEvent]) -> Vec<(u64, Vec<u32>)> {
    events
        .iter()
        .map(|event| (event.tick().at, words(&event.message).concat()))
        .collect()
}

const fn sure(at: u64) -> Option<Tick> {
    Some(Tick { at, certain: true })
}

// ------------------------------------------------------------------------------------------ sound files

#[test]
fn the_smallest_clip() {
    let bytes = unhex(SMALLEST);
    assert_eq!(
        bytes,
        file(&[
            &dcs(0),
            &quarter(480),
            &dcs(0),
            START,
            TEMPO,
            METER,
            &dcs(1920),
            END
        ])
    );
    let reading = expect(&bytes, &[]);
    let read = clip(&reading);
    assert_eq!(read.ticks_per_quarter.map(NonZeroU16::get), Some(480));
    assert_eq!((read.start, read.end), (sure(0), sure(1920)));
    assert_eq!(
        told(&read.after),
        [(0, TEMPO.to_vec()), (0, METER.to_vec())]
    );
    assert!(read.profiles.is_empty() && read.before.is_empty() && read.after_end.is_empty());
    let account = reading
        .report
        .account()
        .iter()
        .map(|stretch| (stretch.bytes.clone(), stretch.kind))
        .collect::<Vec<_>>();
    let frame = StretchKind::Frame;
    assert_eq!(
        account,
        [
            (0..8, StretchKind::Header),
            (8..16, frame),
            (16..36, frame),
            (36..68, StretchKind::Events(2)),
            (68..88, frame)
        ]
    );

    // The same made from nothing.
    let mut made = Clip::new(NonZeroU16::new(480).unwrap());
    let mut adding = made.add_after();
    adding
        .tempo(
            0,
            Group::MIN,
            NonZeroU32::new(120).unwrap(),
            NonZeroU32::MIN,
        )
        .unwrap();
    adding
        .time_signature(0, Group::MIN, NonZeroU8::new(4).unwrap(), 4)
        .unwrap();
    adding.done().unwrap();
    made.set_end(1920).unwrap();
    for clip in [&made, read] {
        let written = clip.write().unwrap();
        assert_eq!((&written.bytes, written.changes), (&bytes, vec![]));
    }
    assert_eq!(made.same_content(read), Ok(()));
}

#[test]
fn every_part_in_its_order() {
    // Section 2 of the inventory, numbers 1 to 11.
    let bytes = file(&[
        PROFILE,
        &dcs(0),
        &quarter(96),
        TEMPO,
        METER,
        &dcs(0),
        VOLUME,
        &dcs(10),
        VOLUME,
        &dcs(96),
        START,
        TEMPO,
        METER,
        &dcs(0),
        ON,
        &dcs(96),
        OFF,
        &dcs(288),
        END,
    ]);
    let reading = expect(&bytes, &[]);
    let clip = clip(&reading);
    assert_eq!(clip.profiles.len(), 1);
    let data = clip.profiles[0].message.data().unwrap().unwrap();
    assert_eq!(
        data,
        unhex("7E 00 0D 22 02 7F 7F 7F 7F 7F 7F 7F 7F 7E 20 00 01 01 01 00")
    );
    assert_eq!(
        told(&clip.before),
        [
            (0, TEMPO.to_vec()),
            (0, METER.to_vec()),
            (0, VOLUME.to_vec()),
            (10, VOLUME.to_vec())
        ]
    );
    // The clockstamp before Start of Clip belongs to the part before it.
    assert_eq!(clip.start, sure(106));
    assert_eq!(
        told(&clip.after),
        [
            (106, TEMPO.to_vec()),
            (106, METER.to_vec()),
            (106, ON.to_vec()),
            (202, OFF.to_vec())
        ]
    );
    assert_eq!(clip.end, sure(490));
}

#[test]
fn what_a_file_looks_like() {
    assert_eq!(read::kind(&unhex(SMALLEST)), Some(FileKind::Clip));
    let options = ReadOptions::new(87);
    let refused = read::read(&unhex(SMALLEST), &options).unwrap_err();
    assert_eq!((refused.kind, refused.at), (RefusedKind::TooLarge, 87));
    assert!(read::read(&unhex(SMALLEST), &ReadOptions::new(88)).is_ok());
}

#[test]
fn reserved_packets_are_kept() {
    // Types 6 to C and E, a status of type F, a bank of Flex Data, a status of type 0: sizes by M2-104 table 4.
    let reserved: [&[u32]; 11] = [
        &[0x6123_4567],
        &[0x7123_4567],
        &[0x8123_4567, 1],
        &[0x9123_4567, 2],
        &[0xA123_4567, 3],
        &[0xB123_4567, 4, 5],
        &[0xC123_4567, 6, 7],
        &[0xE123_4567, 8, 9, 10],
        &[0xF0FF_0001, 11, 12, 13],
        &[0xD010_7700, 14, 15, 16],
        &[0x00F1_2345],
    ];
    let timed = reserved
        .iter()
        .flat_map(|packet| [&[0x0040_0001][..], *packet])
        .collect::<Vec<_>>();
    let bytes = music(&timed);
    let reading = expect(&bytes, &[]);
    let after = &clip(&reading).after[2..];
    assert_eq!(
        told(after),
        (1..)
            .zip(reserved)
            .map(|(tick, words)| (tick, words.to_vec()))
            .collect::<Vec<_>>()
    );
    let written = clip(&reading).write().unwrap();
    assert_eq!((written.bytes, written.changes), (bytes, vec![]));
}

// ------------------------------------------------------------------------------------------ the open points

#[test]
fn c1_long_gaps() {
    let with_noop = music(&[&dcs(0xF_FFFF), NOOP, &dcs(1), VOLUME]);
    let without = music(&[&dcs(0xF_FFFF), &dcs(1), VOLUME]);
    for bytes in [&with_noop, &without] {
        let reading = expect(bytes, &[]);
        assert_eq!(told(&clip(&reading).after)[2], (0x10_0000, VOLUME.to_vec()));
        // Clockstamp and NOOP before each further one.
        assert_eq!(clip(&reading).write().unwrap().bytes, with_noop);
    }
    // The longest that one clockstamp tells, and more than two of them.
    for (ticks, stamps) in [
        (0xF_FFFF, vec![0x004F_FFFF]),
        (0x1F_FFFE, vec![0x004F_FFFF, 0, 0x004F_FFFF]),
        (0x1F_FFFF, vec![0x004F_FFFF, 0, 0x004F_FFFF, 0, 0x0040_0001]),
    ] {
        let mut made = Clip::new(NonZeroU16::new(480).unwrap());
        let mut adding = made.add_after();
        adding
            .packet(ticks, Packet::from_words(VOLUME).unwrap().0)
            .unwrap();
        adding.done().unwrap();
        let wanted = file(&[
            &dcs(0),
            &quarter(480),
            &dcs(0),
            START,
            &stamps,
            VOLUME,
            &dcs(0),
            END,
        ]);
        assert_eq!(hex(&made.write().unwrap().bytes), hex(&wanted));
    }
}

#[test]
fn c2_clockstamps_shared_or_missing() {
    // Behind Start of Clip events may share one.
    let reading = expect(&music(&[&dcs(5), ON, VOLUME, OFF]), &[]);
    assert!(
        clip(&reading).after[2..]
            .iter()
            .all(|event| event.tick() == sure(5).unwrap())
    );
    // Before it each has its own, but for tempo and meter behind the ticks per quarter note.
    let missing = fault(ClipFault::ClockstampMissing, Level::Repaired);
    let no_tempo = (FindingKind::NoTempo, Level::Exact);
    let reading = expect(
        &file(&[&dcs(0), &quarter(96), VOLUME, &dcs(0), START, &dcs(0), END]),
        &[missing, no_tempo],
    );
    assert_eq!(clip(&reading).before[0].level(), Level::Repaired);
    expect(
        &file(&[&quarter(96), &dcs(0), START, &dcs(0), END]),
        &[missing, no_tempo],
    );
    expect(
        &file(&[&dcs(0), &quarter(96), START, &dcs(0), END]),
        &[missing, no_tempo],
    );
    expect(
        &file(&[
            &dcs(0),
            &quarter(96),
            TEMPO,
            METER,
            &dcs(0),
            START,
            &dcs(0),
            END,
        ]),
        &[],
    );
    // M2-116 section 7.3: End of Clip "with a preceding Delta Clockstamp".
    let reading = expect(
        &file(&[&dcs(0), &quarter(96), TEMPO, METER, &dcs(9), START, END]),
        &[missing],
    );
    assert_eq!(clip(&reading).end, sure(9));
}

#[test]
fn ticks_per_quarter_note_at_their_place() {
    let order = fault(ClipFault::Order, Level::Repaired);
    let rest: [&[u32]; 6] = [TEMPO, METER, &dcs(0), START, &dcs(3), END];
    let with = |first: &[&[u32]]| file(&[first, &rest[..]].concat());
    // Section 6: "immediately following" the header or the profiles, so no NOOP before them.
    let zero = dcs(0);
    let ticks = quarter(480);
    let cases: [&[&[u32]]; 3] = [
        &[&zero, NOOP, &zero, &ticks],
        &[&zero, NOOP, &ticks],
        &[PROFILE, NOOP, &zero, &ticks],
    ];
    for first in cases {
        let reading = expect(&with(first), &[order]);
        assert_eq!(
            (clip(&reading).start, clip(&reading).end),
            (sure(0), sure(3))
        );
    }
    // Section 3.2.1: their clockstamp is 0. Another one is wrong, and with it perhaps all times behind it (trial).
    let reading = open(&with(&[&dcs(5), &quarter(480), &dcs(0)]));
    assert_eq!(
        findings(&reading),
        [(
            FindingKind::Clip(ClipFault::Order),
            Level::Uncertain,
            true,
            3
        )]
    );
    let unsure = |at| Tick { at, certain: false };
    let mut read = clip(&reading).try_clone().unwrap();
    assert_eq!(
        (read.before[0].tick(), read.start, read.end),
        (unsure(5), Some(unsure(5)), Some(unsure(8)))
    );
    assert_eq!(reading.report.findings()[0].places()[0].bytes, 8..16);
    // Written once it is settled, the tempo and the meter stand at the beginning, and that is told.
    let _ = read.settle();
    let written = read.write().unwrap();
    let moved = |event| Change {
        at: At::Clip(ClipPlace::Before(event)),
        kind: ChangeKind::Moved { track: 0, tick: 0 },
    };
    assert_eq!(written.changes, [moved(0), moved(1)]);
    let wanted = file(&[
        &dcs(0),
        &quarter(480),
        &dcs(0),
        TEMPO,
        &dcs(0),
        METER,
        &dcs(5),
        START,
        &dcs(3),
        END,
    ]);
    assert_eq!(hex(&written.bytes), hex(&wanted));
}

#[test]
fn a_tempo_before_the_start_stands_at_0() {
    // Section 6.1.1: "a preceding Delta Clockstamp with Number of Ticks Since Last Event set to 0x00000".
    let bytes = file(&[
        &dcs(0),
        &quarter(480),
        &dcs(7),
        TEMPO,
        &dcs(0),
        METER,
        &dcs(3),
        START,
        &dcs(0),
        END,
    ]);
    let reading = open(&bytes);
    assert_eq!(
        findings(&reading),
        [(
            FindingKind::Clip(ClipFault::Order),
            Level::Uncertain,
            true,
            2
        )]
    );
    let mut read = clip(&reading).try_clone().unwrap();
    assert!(read.before.iter().all(|event| event.tick()
        == Tick {
            at: 7,
            certain: false
        }
        && event.level() == Level::Uncertain));
    let _ = read.settle();
    let written = read.write().unwrap();
    assert_eq!(written.changes.len(), 2);
    assert_eq!(
        hex(&written.bytes),
        hex(&file(&[
            &dcs(0),
            &quarter(480),
            &dcs(0),
            TEMPO,
            &dcs(0),
            METER,
            &dcs(10),
            START,
            &dcs(0),
            END
        ]))
    );
}

#[test]
fn a_meter_before_the_start_sets_the_bars() {
    // 3/4 at 480 ticks in a quarter: bars of 1440 ticks from Start of Clip on, which itself stands at 100.
    let three: &[u32] = &[0xD010_0001, 0x0302_0800, 0, 0];
    let with = |ticks| {
        file(&[
            &dcs(0),
            &quarter(480),
            TEMPO,
            three,
            &dcs(100),
            START,
            &dcs(ticks),
            METER,
            &dcs(0),
            END,
        ])
    };
    let refused = |ticks| refusals(clip(&expect(&with(ticks), &[])));
    assert_eq!(refused(1920), [(ClipPlace::After(0), Why::MeterOffBar)]);
    assert!(clip(&open(&with(1440))).write().is_ok());
    assert!(clip(&open(&with(2880))).write().is_ok());
}

#[test]
fn a_meter_before_the_start_needs_a_tempo() {
    // M2-116 section 6.1: the meter "shall be the first event following the Set Tempo message".
    let order = fault(ClipFault::Order, Level::Repaired);
    let second: &[u32] = &[0xD110_0000, 60_000_000, 0, 0];
    for tempo in [&[][..], second] {
        let bytes = file(&[
            &dcs(0),
            &quarter(480),
            tempo,
            METER,
            &dcs(0),
            START,
            TEMPO,
            &dcs(0),
            END,
        ]);
        let reading = expect(&bytes, &[order]);
        let mut read = clip(&reading).try_clone().unwrap();
        let at = read.before.len() - 1;
        assert_eq!(read.before[at].level(), Level::Repaired);
        assert_eq!(
            refusals(&read),
            [(ClipPlace::Before(at), Why::MeterWithoutTempo)]
        );
        let mut adding = read.add_before();
        adding.tempo(0, Group::MIN, beats(100), beats(1)).unwrap();
        adding.done().unwrap();
        let _ = again("with a tempo", &read);
    }
}

#[test]
fn tempo_and_meter_are_for_a_group() {
    // M2-104 sections 7.5.3 and 7.5.4: the address shall be 1, the group. Here it is channel 5, and the reserved 2.
    let wrong = fault(ClipFault::AddressWrong, Level::Uncertain);
    let no_tempo = (FindingKind::NoTempo, Level::Exact);
    let to_channel: &[u32] = &[0xD005_0000, 50_000_000, 0, 0];
    let reserved: &[u32] = &[0xD020_0000, 50_000_000, 0, 0];
    let meter: &[u32] = &[0xD000_0001, 0x0302_0800, 0, 0];
    for words in [to_channel, reserved, meter] {
        assert_eq!(
            ClipMessage::new(&[packet(words)]).err(),
            Some(BuildError::Impossible),
            "{words:08X?}"
        );
        let behind = file(&[
            &dcs(0),
            &quarter(480),
            &dcs(0),
            START,
            words,
            &dcs(480),
            VOLUME,
            &dcs(0),
            END,
        ]);
        let before = file(&[
            &dcs(0),
            &quarter(480),
            words,
            &dcs(0),
            START,
            &dcs(480),
            VOLUME,
            &dcs(0),
            END,
        ]);
        for bytes in [&behind, &before] {
            let mut read = clip(&expect(bytes, &[wrong, no_tempo]))
                .try_clone()
                .unwrap();
            let levels = events(&read).map(ClipEvent::level).collect::<Vec<_>>();
            assert_eq!(levels, [Level::Uncertain, Level::Exact]);
            assert!(events(&read).all(|event| event.tick().certain));
            let _ = read.settle();
            let place = if bytes == &behind {
                ClipPlace::After(0)
            } else {
                ClipPlace::Before(0)
            };
            assert_eq!(refusals(&read), [(place, Why::AddressWrong)]);
            assert_eq!(read.leave_out_damaged().unwrap().len(), 1);
            let _ = again("without it", &read);
        }
    }
    // It touches no right one: not the tempo at its tick, and not the bars.
    let bytes = music(&[
        to_channel,
        meter,
        &dcs(1920),
        &[0xD010_0001, 0x0302_0800, 0, 0],
    ]);
    let mut read = clip(&expect(&bytes, &[wrong])).try_clone().unwrap();
    let levels = read.after.iter().map(ClipEvent::level).collect::<Vec<_>>();
    assert_eq!(
        levels,
        [
            Level::Exact,
            Level::Exact,
            Level::Uncertain,
            Level::Uncertain,
            Level::Exact
        ]
    );
    let _ = read.settle();
    assert_eq!(
        refusals(&read),
        [
            (ClipPlace::After(2), Why::AddressWrong),
            (ClipPlace::After(3), Why::AddressWrong)
        ]
    );
    // Section 7.5.5 says it of the metronome too.
    let metronome = |address: u32| [0xD000_0002 | address << 16, 0x1804_0000, 0, 0];
    let _ = expect(&music(&[&metronome(0x10)]), &[]);
    for address in [0x05, 0x20] {
        assert_eq!(
            ClipMessage::new(&[packet(&metronome(address))]).err(),
            Some(BuildError::Impossible)
        );
        let mut read = clip(&expect(&music(&[&metronome(address)]), &[wrong]))
            .try_clone()
            .unwrap();
        assert_eq!(read.after[2].level(), Level::Uncertain);
        let _ = read.settle();
        assert_eq!(refusals(&read), [(ClipPlace::After(2), Why::AddressWrong)]);
    }
    // Before Start of Clip, after another setting or at tick > 0, a wrongly addressed tempo only doubts itself, not the clip.
    for bytes in [
        file(&[
            &dcs(0),
            &quarter(480),
            &dcs(0),
            VOLUME,
            &dcs(0),
            to_channel,
            &dcs(0),
            START,
            &dcs(480),
            VOLUME,
            &dcs(0),
            END,
        ]),
        file(&[
            &dcs(0),
            &quarter(480),
            &dcs(10),
            to_channel,
            &dcs(0),
            START,
            &dcs(480),
            VOLUME,
            &dcs(0),
            END,
        ]),
    ] {
        let reading = expect(&bytes, &[wrong, no_tempo]);
        let read = clip(&reading);
        let levels = events(read).map(ClipEvent::level).collect::<Vec<_>>();
        assert_eq!(levels.last().copied(), Some(Level::Exact));
        assert!(events(read).all(|event| event.tick().certain));
    }
}

#[test]
fn c3_the_clockstamp_of_the_tempo() {
    let frame = |start: u32, own: &[u32]| {
        file(&[
            &dcs(0),
            &quarter(480),
            &dcs(start),
            START,
            own,
            TEMPO,
            own,
            METER,
            &dcs(480),
            VOLUME,
            &dcs(0),
            END,
        ])
    };
    // 0, or none: at the start.
    for own in [&dcs(0)[..], &[]] {
        let reading = expect(&frame(1920, own), &[]);
        assert_eq!(clip(&reading).after[0].tick(), sure(1920).unwrap());
    }
    // The same again: at the start too, but it could be meant as a step.
    let reading = expect(
        &frame(1920, &dcs(1920)),
        &[fault(ClipFault::ClockstampRepeated, Level::Uncertain)],
    );
    let read = clip(&reading);
    assert_eq!(
        read.after
            .iter()
            .map(|event| event.tick().at)
            .collect::<Vec<_>>(),
        [1920, 1920, 2400]
    );
    assert!(read.after.iter().all(|event| !event.tick().certain));
    let levels = read.after.iter().map(ClipEvent::level).collect::<Vec<_>>();
    assert_eq!(levels, [Level::Uncertain, Level::Uncertain, Level::Exact]);
    assert_eq!(
        (read.start, read.end),
        (
            sure(1920),
            Some(Tick {
                at: 2400,
                certain: false
            })
        )
    );
    // Any other is a step.
    let reading = expect(&frame(1920, &dcs(960)), &[]);
    assert_eq!(
        clip(&reading)
            .after
            .iter()
            .map(|event| event.tick().at)
            .collect::<Vec<_>>(),
        [2880, 3840, 4320]
    );
}

#[test]
fn c3_a_tempo_with_a_wrong_address_repeats_nothing() {
    // Both have the clockstamp of the start again, but only what counts as a tempo or a meter can repeat it.
    let to_channel: &[u32] = &[0xD000_0000, 50_000_000, 0, 0];
    let meter: &[u32] = &[0xD000_0001, 0x0302_0800, 0, 0];
    for words in [to_channel, meter] {
        let bytes = file(&[
            &dcs(0),
            &quarter(480),
            &dcs(1920),
            START,
            &dcs(1920),
            words,
            &dcs(480),
            VOLUME,
            &dcs(0),
            END,
        ]);
        let reading = open(&bytes);
        assert!(has(&reading, FindingKind::Clip(ClipFault::AddressWrong)));
        assert!(
            !has(&reading, FindingKind::Clip(ClipFault::ClockstampRepeated)),
            "{words:08X?}"
        );
        let read = clip(&reading);
        assert_eq!(
            read.after
                .iter()
                .map(|event| event.tick())
                .collect::<Vec<_>>(),
            [3840, 4320].map(|tick| sure(tick).unwrap())
        );
        assert_eq!(read.end, sure(4320));
    }
}

#[test]
fn c3_only_the_first_tempo_can_repeat() {
    // M2-116 section 7.1.1 speaks of the "first Set Tempo message". Here it shares the clockstamp of Start of Clip, so the
    // 3/4 one bar later is a step, and nothing is in doubt.
    let three: &[u32] = &[0xD010_0001, 0x0302_0800, 0, 0];
    let slower: &[u32] = &[0xD010_0000, 60_000_000, 0, 0];
    for later in [three, slower] {
        let bytes = file(&[
            &dcs(0),
            &quarter(480),
            &dcs(1920),
            START,
            TEMPO,
            METER,
            &dcs(1920),
            later,
            &dcs(1920),
            VOLUME,
            &dcs(0),
            END,
        ]);
        let reading = expect(&bytes, &[]);
        let read = clip(&reading);
        assert_eq!(
            read.after
                .iter()
                .map(|event| event.tick().at)
                .collect::<Vec<_>>(),
            [1920, 1920, 3840, 5760]
        );
        assert_eq!((read.start, read.end), (sure(1920), sure(5760)));
        assert_eq!(hex(&read.write().unwrap().bytes), hex(&bytes));
    }
    // Where the first repeats it, the second of the same group does not.
    let bytes = file(&[
        &dcs(0),
        &quarter(480),
        &dcs(1920),
        START,
        &dcs(1920),
        TEMPO,
        &dcs(1920),
        slower,
        &dcs(0),
        END,
    ]);
    let reading = open(&bytes);
    assert_eq!(
        findings(&reading),
        [(
            FindingKind::Clip(ClipFault::ClockstampRepeated),
            Level::Uncertain,
            false,
            1
        )]
    );
    assert_eq!(
        clip(&reading)
            .after
            .iter()
            .map(|event| event.tick().at)
            .collect::<Vec<_>>(),
        [1920, 3840]
    );
}

#[test]
fn c3_a_step_that_looks_like_a_repetition() {
    // Start at 1920, the first tempo 1920 behind it: written so that nobody can take it for a repetition.
    let mut made = Clip::new(NonZeroU16::new(480).unwrap());
    made.set_start(1920).unwrap();
    let mut adding = made.add_after();
    adding
        .tempo(
            3840,
            Group::MIN,
            NonZeroU32::new(120).unwrap(),
            NonZeroU32::MIN,
        )
        .unwrap();
    adding.done().unwrap();
    let bytes = made.write().unwrap().bytes;
    let wanted = file(&[
        &dcs(0),
        &quarter(480),
        &dcs(1920),
        START,
        &dcs(0),
        NOOP,
        &dcs(1920),
        TEMPO,
        &dcs(0),
        END,
    ]);
    assert_eq!(hex(&bytes), hex(&wanted));
    assert_eq!(made.same_content(clip(&expect(&bytes, &[]))), Ok(()));
}

#[test]
fn c4_clockstamps_inside_a_long_message() {
    let parts: [&[u32]; 3] = [
        &[0x3016_7D01, 0x0203_0405],
        &[0x3026_0607, 0x0809_0A0B],
        &[0x3031_0C00, 0],
    ];
    let whole = music(&[&dcs(7), parts[0], parts[1], parts[2]]);
    let data = unhex("7D 01 02 03 04 05 06 07 08 09 0A 0B 0C");
    let reading = expect(&whole, &[]);
    assert_eq!(
        clip(&reading).after[2].message.data().unwrap().unwrap(),
        data
    );
    let parted = music(&[
        &dcs(7),
        parts[0],
        &dcs(1),
        parts[1],
        &dcs(2),
        VOLUME,
        VOLUME,
        parts[2],
    ]);
    let reading = open(&parted);
    let inside = FindingKind::Clip(ClipFault::ClockstampInside);
    // The controllers in the same group end the message by M2-104 section 7.7.1; that is told apart, and once.
    let interrupted = (FindingKind::SysExInterrupted, Level::Uncertain, false, 1);
    assert_eq!(
        findings(&reading),
        [(inside, Level::Repaired, false, 2), interrupted]
    );
    let event = &clip(&reading).after[2];
    assert_eq!(
        (event.tick(), event.level()),
        (sure(7).unwrap(), Level::Uncertain)
    );
    assert_eq!(event.message.data().unwrap().unwrap(), data);
    let ticks = reading.report.findings()[0]
        .places()
        .iter()
        .map(|place| place.tick.unwrap().at)
        .collect::<Vec<_>>();
    assert_eq!(ticks, [8, 10], "the times of the other parts");
    // The last part is parted from the others by the controllers.
    let kinds = reading
        .report
        .account()
        .iter()
        .map(|stretch| stretch.kind)
        .collect::<Vec<_>>();
    let frame = StretchKind::Frame;
    assert_eq!(
        kinds,
        [
            StretchKind::Header,
            frame,
            frame,
            StretchKind::Events(5),
            StretchKind::Parts,
            frame
        ]
    );

    // System Real Time, packets without a group and those of other groups may stand between.
    let other = [0x21B0_0764];
    let reading = expect(
        &music(&[
            &dcs(7),
            parts[0],
            &[0x10F8_0000],
            &[0x0010_1234],
            parts[1],
            &other,
            parts[2],
        ]),
        &[fault(ClipFault::GroupWithoutTempo, Level::Exact)],
    );
    assert_eq!(
        clip(&reading).after[2].message.data().unwrap().unwrap(),
        data
    );
}

#[test]
fn c5_set_profile_on() {
    let rest: [&[u32]; 8] = [
        &dcs(0),
        &quarter(480),
        TEMPO,
        METER,
        &dcs(0),
        START,
        &dcs(0),
        END,
    ];
    let with = |first: &[&[u32]]| file(&[first, &rest[..]].concat());
    let reading = expect(&with(&[PROFILE, PROFILE]), &[]);
    assert_eq!(clip(&reading).profiles.len(), 2);
    // A clockstamp before it is against the standard, but harmless.
    let reading = expect(
        &with(&[&dcs(0), PROFILE]),
        &[fault(ClipFault::Order, Level::Repaired)],
    );
    assert_eq!(clip(&reading).profiles.len(), 1);
    // One at another tick than 0 is written without it, and that is told.
    let reading = open(&with(&[&dcs(5), PROFILE]));
    let order = FindingKind::Clip(ClipFault::Order);
    // All times behind the ticks per quarter note are in doubt then.
    assert_eq!(
        findings(&reading),
        [
            (order, Level::Repaired, false, 1),
            (order, Level::Uncertain, true, 3)
        ]
    );
    let mut read = clip(&reading).try_clone().unwrap();
    assert_eq!(read.profiles[0].tick().at, 5);
    let _ = read.settle();
    let written = read.write().unwrap();
    let moved = |place| Change {
        at: At::Clip(place),
        kind: ChangeKind::Moved { track: 0, tick: 0 },
    };
    assert_eq!(
        written.changes,
        [
            moved(ClipPlace::Profile(0)),
            moved(ClipPlace::Before(0)),
            moved(ClipPlace::Before(1))
        ]
    );
    let wanted = file(&[
        PROFILE,
        &dcs(0),
        &quarter(480),
        &dcs(0),
        TEMPO,
        &dcs(0),
        METER,
        &dcs(5),
        START,
        &dcs(0),
        END,
    ]);
    assert_eq!(hex(&written.bytes), hex(&wanted));
    // Not from all to all: the last MUID byte is 0.
    let mut other = PROFILE.to_vec();
    other[4] = 0x3026_007E;
    let reading = expect(
        &with(&[&other]),
        &[fault(ClipFault::ProfileWrong, Level::Repaired)],
    );
    assert_eq!(
        refusals(clip(&reading)),
        [(ClipPlace::Profile(0), Why::Impossible)]
    );
    // A first part that holds two bytes only.
    let short: &[u32] = &[
        0x3012_7E00,
        0,
        0x3022_0D22,
        0,
        0x3026_027F,
        0x7F7F_7F7F,
        0x3036_7F7F,
        0x7F7E_2000,
        0x3034_0101,
        0x0100_0000,
    ];
    let reading = open(&with(&[short]));
    assert_eq!(
        clip(&reading).profiles.len(),
        1,
        "a part behind its end is a fault, but the message is one"
    );
    // Behind the settings it is damage.
    expect_damage(
        &file(&[
            &dcs(0),
            &quarter(480),
            &dcs(0),
            PROFILE,
            &dcs(0),
            START,
            &dcs(0),
            END,
        ]),
        ClipFault::Order,
    );
    // In the music any packet may stand.
    expect(&music(&[&dcs(0), PROFILE]), &[]);
}

#[test]
fn c6_no_tempo() {
    let reading = expect(
        &file(&[&dcs(0), &quarter(480), &dcs(0), START, &dcs(0), END]),
        &[(FindingKind::NoTempo, Level::Exact)],
    );
    assert!(clip(&reading).after.is_empty(), "none is made up");
}

#[test]
fn c7_tempos_of_groups() {
    let second: &[u32] = &[0xD110_0000, 60_000_000, 0, 0];
    let reading = expect(
        &music(&[second, &dcs(0), &[0x4190_3C00, 0], &[0x4180_3C00, 0]]),
        &[],
    );
    assert_eq!(clip(&reading).after.len(), 5);
    let reading = expect(
        &music(&[&dcs(0), &[0x4190_3C00, 0], &[0x4290_3C00, 0]]),
        &[fault(ClipFault::GroupWithoutTempo, Level::Exact)],
    );
    assert_eq!(findings(&reading)[0].3, 2, "one place for each group");
}

#[test]
fn c8_c9_jitter_reduction_and_both_protocols() {
    // Both protocols in different groups, each with its tempo.
    let packets: [&[u32]; 6] = [
        &[0x0010_1234],
        &[0x0020_1234],
        &[0xD110_0000, 60_000_000, 0, 0],
        ON,
        OFF,
        &[0x21B0_0764],
    ];
    let bytes = music(&packets);
    let reading = expect(&bytes, &[]);
    assert_eq!(
        told(&clip(&reading).after[2..]),
        packets.map(|words| (0, words.to_vec()))
    );
    assert_eq!(refusals(clip(&reading)), []);
}

#[test]
fn c9_both_protocols_in_one_group() {
    // M2-104 section 7.4: message types 2 and 4 shall not both be used in one group. Told once for each group.
    let both = fault(ClipFault::BothProtocols, Level::Repaired);
    let tempo: &[u32] = &[0xD110_0000, 60_000_000, 0, 0];
    let (new, old): (&[u32], &[u32]) = (&[0x41B0_0700, 0], &[0x21B0_0764]);
    let bytes = music(&[
        tempo,
        &dcs(1),
        VOLUME,
        OLD_VOLUME,
        VOLUME,
        OLD_VOLUME,
        &dcs(1),
        old,
        new,
        old,
    ]);
    let reading = expect(&bytes, &[both]);
    let read = clip(&reading);
    let places = reading.report.findings()[0]
        .places()
        .iter()
        .map(|place| place.bytes.clone())
        .collect::<Vec<_>>();
    assert_eq!(places, [read.after[4].bytes(), read.after[8].bytes()]);
    assert!(
        read.after
            .iter()
            .all(|event| event.level() <= Level::Repaired && event.tick().certain)
    );
    assert_eq!(
        refusals(read),
        [
            (ClipPlace::After(4), Why::BothProtocols(group(0))),
            (ClipPlace::After(8), Why::BothProtocols(group(1))),
        ]
    );
    // The part before the start belongs to the same group, what stands behind the end does not.
    let bytes = file(&[
        &dcs(0),
        &quarter(480),
        &dcs(0),
        OLD_VOLUME,
        &dcs(0),
        START,
        TEMPO,
        &dcs(0),
        VOLUME,
        &dcs(0),
        END,
    ]);
    assert_eq!(
        refusals(clip(&expect(&bytes, &[both]))),
        [(ClipPlace::After(1), Why::BothProtocols(group(0)))]
    );
    let behind = [&music(&[&dcs(0), VOLUME])[..], &OLD_VOLUME[0].to_be_bytes()].concat();
    expect(
        &behind,
        &[fault(ClipFault::AfterEndOfClip, Level::Repaired)],
    );
}

#[test]
fn c10_data_after_the_end() {
    let mut bytes = music(&[&dcs(5), VOLUME]);
    bytes.extend(&file(&[&dcs(3), VOLUME, END, &dcs(1), NOOP])[8..]);
    let after = FindingKind::Clip(ClipFault::AfterEndOfClip);
    let reading = open(&bytes);
    assert_eq!(findings(&reading), [(after, Level::Repaired, false, 3)]);
    let mut read = clip(&reading).try_clone().unwrap();
    assert_eq!(read.after.len(), 3);
    assert_eq!(
        told(&read.after_end),
        [(8, VOLUME.to_vec()), (8, END.to_vec())]
    );
    let behind = |event| (ClipPlace::AfterEnd(event), Why::BehindEndOfTrack);
    assert_eq!(refusals(&read), [behind(0), behind(1)]);

    let mut other = read.try_clone().unwrap();
    assert_eq!(other.leave_out_after_end().unwrap().len(), 2);
    assert_eq!(other.write().unwrap().bytes, music(&[&dcs(5), VOLUME]));
    let change = |event, kind| Change {
        at: At::Clip(ClipPlace::AfterEnd(event)),
        kind,
    };
    let changes = [
        change(0, ChangeKind::TakenIn),
        change(1, ChangeKind::LeftOut(LeftOut::SecondEndOfTrack)),
    ];
    assert_eq!(read.take_in_after_end().unwrap(), changes);
    assert_eq!(
        read.write().unwrap().bytes,
        music(&[&dcs(5), VOLUME, &dcs(3), VOLUME])
    );
}

#[test]
fn c11_no_version() {
    // The header is eight letters and nothing else; a file with other ones is none.
    let mut bytes = unhex(SMALLEST);
    bytes[3] = b'3';
    assert_eq!(
        read::read(&bytes, &ReadOptions::new(u32::MAX))
            .unwrap_err()
            .kind,
        RefusedKind::NoHeader
    );
}

#[test]
fn c12_names() {
    // "Lied" for the clip, a name of two packets for the composition, none for the project.
    let bytes = music(&[
        &dcs(0),
        &[0xD010_0103, 0x4C69_6564, 0, 0],
        &dcs(0),
        &[0xD050_0102, 0x4142_4344, 0x4546_4748, 0x494A_4B4C],
        &[0xD0D0_0102, 0x4D00_0000, 0, 0],
    ]);
    let reading = expect(&bytes, &[]);
    let read = clip(&reading);
    assert_eq!(read.clip_name().unwrap().as_deref(), Some(&b"Lied"[..]));
    assert_eq!(
        read.composition_name().unwrap().as_deref(),
        Some(&b"ABCDEFGHIJKLM"[..])
    );
    assert_eq!(read.project_name().unwrap(), None);
    assert_eq!(read.after[2].message.text_kind(), Some(FlexText::ClipName));
    assert_eq!(read.write().unwrap().bytes, bytes);
}

// ------------------------------------------------------------------------------------------ damage

#[test]
fn breaches_of_the_order() {
    let ticks = quarter(480);
    let zero = dcs(0);
    let cases: &[(&str, ClipFault, &[&[u32]])] = &[
        (
            "no ticks per quarter note",
            ClipFault::TicksMissing,
            &[&zero, START, TEMPO, &zero, END],
        ),
        (
            "two of them",
            ClipFault::TicksTwice,
            &[
                &zero,
                &ticks,
                &zero,
                &quarter(96),
                &zero,
                START,
                TEMPO,
                &zero,
                END,
            ],
        ),
        (
            "two, one in the music",
            ClipFault::TicksTwice,
            &[
                &zero, &ticks, &zero, START, TEMPO, &zero, &ticks, &zero, END,
            ],
        ),
        (
            "behind other events",
            ClipFault::Order,
            &[
                &zero, VOLUME, &zero, &ticks, TEMPO, &zero, START, &zero, END,
            ],
        ),
        (
            "behind the start",
            ClipFault::Order,
            &[&zero, START, TEMPO, &zero, &ticks, &zero, END],
        ),
        (
            "no start",
            ClipFault::StartOfClip,
            &[&zero, &ticks, TEMPO, &zero, VOLUME, &zero, END],
        ),
        (
            "two starts",
            ClipFault::StartOfClip,
            &[&zero, &ticks, &zero, START, TEMPO, &zero, START, &zero, END],
        ),
        (
            "no end",
            ClipFault::EndOfClipMissing,
            &[&zero, &ticks, &zero, START, TEMPO, &zero, VOLUME],
        ),
        (
            "tempo behind other settings",
            ClipFault::Order,
            &[
                &zero, &ticks, &zero, VOLUME, &zero, TEMPO, &zero, START, &zero, END,
            ],
        ),
        (
            "meter behind other settings",
            ClipFault::Order,
            &[
                &zero, &ticks, TEMPO, &zero, VOLUME, &zero, METER, &zero, START, &zero, END,
            ],
        ),
        (
            "meter before tempo",
            ClipFault::Order,
            &[&zero, &ticks, METER, TEMPO, &zero, START, &zero, END],
        ),
        (
            "two tempos before the start",
            ClipFault::TempoTwice,
            &[&zero, &ticks, TEMPO, TEMPO, &zero, START, &zero, END],
        ),
        (
            "two meters before the start",
            ClipFault::TempoTwice,
            &[&zero, &ticks, TEMPO, METER, METER, &zero, START, &zero, END],
        ),
    ];
    for (name, fault, packets) in cases {
        let bytes = file(packets);
        let reading = expect_damage(&bytes, *fault);
        let damage = findings(&reading)
            .iter()
            .filter(|(_, _, damage, _)| *damage)
            .count();
        assert!(
            damage == 1 || *name == "behind the start",
            "{name}: {:?}",
            reading.report.findings()
        );
        // Settled, it can be written, and is without a fault then.
        let mut read = clip(&reading).try_clone().unwrap();
        assert!(!refusals(&read).is_empty(), "{name}");
        let _ = read.settle();
        read.ticks_per_quarter = read.ticks_per_quarter.or(NonZeroU16::new(480));
        let _ = again(name, &read);
    }
}

#[test]
fn without_a_start_all_is_music() {
    let reading = expect_damage(
        &file(&[&dcs(0), &quarter(480), TEMPO, &dcs(3), VOLUME, &dcs(0), END]),
        ClipFault::StartOfClip,
    );
    let mut read = clip(&reading).try_clone().unwrap();
    assert_eq!(
        (read.start, read.before.len(), read.after.len()),
        (None, 0, 2)
    );
    let _ = read.settle();
    let written = read.write().unwrap();
    assert_eq!(
        written.changes,
        [Change {
            at: At::Clip(ClipPlace::Start),
            kind: ChangeKind::StartOfClipAdded
        }]
    );
    assert_eq!(
        written.bytes,
        file(&[
            &dcs(0),
            &quarter(480),
            &dcs(0),
            START,
            TEMPO,
            &dcs(3),
            VOLUME,
            &dcs(0),
            END
        ])
    );
}

#[test]
fn a_ticks_value_of_zero_is_no_value() {
    let bytes = file(&[&dcs(0), &quarter(0), TEMPO, &dcs(0), START, &dcs(0), END]);
    let reading = expect(&bytes, &[fault(ClipFault::TicksMissing, Level::Uncertain)]);
    assert_eq!(clip(&reading).ticks_per_quarter, None);
    assert_eq!(
        clip(&reading).write(),
        Err(refused(At::File, Why::DivisionUnknown))
    );
}

#[test]
fn cut_at_every_byte() {
    let bytes = file(&[
        PROFILE,
        &dcs(0),
        &quarter(480),
        TEMPO,
        METER,
        &dcs(0),
        VOLUME,
        &dcs(10),
        START,
        &dcs(0),
        &[0x3016_7D01, 0x0203_0405],
        &[0x3031_0600, 0],
        &dcs(0),
        ON,
        &dcs(480),
        OFF,
        &dcs(0),
        END,
    ]);
    let whole = expect(&bytes, &[]);
    for size in 0..bytes.len() {
        let cut = &bytes[..size];
        if size < 8 {
            let refused = read::read(cut, &ReadOptions::new(u32::MAX)).unwrap_err();
            assert_eq!(
                refused.kind,
                if size == 0 {
                    RefusedKind::Empty
                } else {
                    RefusedKind::NoHeader
                }
            );
            continue;
        }
        let reading = expect_damage(cut, ClipFault::EndOfClipMissing);
        assert_eq!(
            has(&reading, FindingKind::Clip(ClipFault::SizeOdd)),
            size % 4 != 0,
            "{size}"
        );
        // Every whole packet is there, and the rest is lost.
        let whole_size = packets(cut)
            .last()
            .map_or(8, |(at, words)| *at as usize + 4 * words.len());
        let lost = reading
            .report
            .account()
            .iter()
            .filter(|stretch| stretch.kind == StretchKind::Lost);
        let lost = lost
            .map(|stretch| stretch.bytes.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            lost,
            (whole_size < size)
                .then_some(whole_size as u32..size as u32)
                .into_iter()
                .collect::<Vec<_>>()
        );
        assert_eq!(
            reading.report.worst() == Level::Lost,
            whole_size < size,
            "{size}"
        );
        assert_eq!(
            has(&reading, FindingKind::FileCut),
            size - whole_size >= 4,
            "{size}"
        );
        // What is there is what the whole file has.
        let same = events(clip(&reading)).zip(events(clip(&whole)));
        for (one, other) in
            same.filter(|(one, other)| words(&one.message).len() == words(&other.message).len())
        {
            assert!(one.same_content(other), "{size}: {one:?}, not {other:?}");
        }
    }
}

#[test]
fn a_size_that_is_no_multiple_of_four() {
    // One byte more before End of Clip, which then is none.
    let mut bytes = unhex(SMALLEST);
    bytes.insert(72, 0);
    let reading = expect_damage(&bytes, ClipFault::SizeOdd);
    let found = findings(&reading);
    assert_eq!(
        found[0],
        (FindingKind::Clip(ClipFault::SizeOdd), Level::Lost, true, 1)
    );
    assert_eq!(found[1].0, FindingKind::Clip(ClipFault::EndOfClipMissing));
}

#[test]
fn bytes_behind_the_end_harm_nothing() {
    // C10: a line end, a cut packet, a packet and a byte. Whole packets are kept, and the rest is told.
    let after = fault(ClipFault::AfterEndOfClip, Level::Repaired);
    let whole = open(&unhex(SMALLEST));
    for (more, kept) in [
        (&b"\n"[..], 0),
        (b"\r\n", 0),
        (&[0x40, 0x90, 0x3C, 0x00], 0),
        (&[0x20, 0xB0, 7, 0, 0x40, 0x90, 1], 1),
    ] {
        let bytes = [&unhex(SMALLEST)[..], more].concat();
        let reading = expect(&bytes, &[after]);
        let mut read = clip(&reading).try_clone().unwrap();
        assert_eq!((read.end, read.after_end.len()), (sure(1920), kept));
        assert!(
            read.after
                .iter()
                .all(|event| event.level() == Level::Exact && event.tick().certain)
        );
        let rest = (
            88 + 4 * kept as u32..bytes.len() as u32,
            StretchKind::Skipped,
        );
        assert_eq!(
            reading
                .report
                .account()
                .last()
                .map(|stretch| (stretch.bytes.clone(), stretch.kind)),
            Some(rest)
        );
        read.leave_out_after_end().unwrap();
        assert_eq!(read.same_content(clip(&whole)), Ok(()));
        assert_eq!(read.write().unwrap().bytes, unhex(SMALLEST));
    }
    // An End of Clip with a reserved bit set, or without its clockstamp, may be another packet that was damaged.
    let odd_end: &[u32] = &[0xF021_0000, 0, 1, 0];
    for end in [&[&dcs(0)[..], odd_end][..], &[END]] {
        let settings = file(&[&dcs(0), &quarter(480), &dcs(0), START, TEMPO]);
        expect_damage(
            &[&settings[..], &file(end)[8..], &[0]].concat(),
            ClipFault::SizeOdd,
        );
    }
}

#[test]
fn bytes_before_the_header() {
    // H1, as A1: searched for, passed over, told. All places count in the whole file.
    let sound = file(&[
        &dcs(0),
        &quarter(480),
        &dcs(0),
        START,
        TEMPO,
        METER,
        &dcs(480),
        VOLUME,
        &dcs(0),
        END,
    ]);
    let lead = (FindingKind::BytesBeforeHeader, Level::Repaired);
    let whole = open(&sound);
    for before in [&[0][..], &[0xEF, 0xBB, 0xBF], b"some text ", &[0; 128]] {
        let bytes = [before, &sound].concat();
        let reading = expect_behind(&bytes, before.len(), &[lead]);
        let from = before.len() as u32;
        assert_eq!(clip(&reading).same_content(clip(&whole)), Ok(()));
        assert!(
            events(clip(&reading))
                .all(|event| event.level() == Level::Exact && event.tick().certain)
        );
        let account = reading
            .report
            .account()
            .iter()
            .map(|stretch| (stretch.bytes.clone(), stretch.kind))
            .collect::<Vec<_>>();
        assert_eq!(
            account[..2],
            [
                (0..from, StretchKind::Skipped),
                (from..from + 8, StretchKind::Header)
            ]
        );
        assert_eq!(clip(&reading).after[0].bytes().start, from + 36);
        // The size counts from the header on.
        let reading = open_behind(&bytes[..bytes.len() - 1], before.len());
        assert!(
            has(&reading, FindingKind::Clip(ClipFault::SizeOdd)),
            "{:?}",
            reading.report.findings()
        );
    }
    // Behind the first letters stands no whole packet, F0 having 16 bytes; behind the next ones a clockstamp.
    let reading = open_behind(b"xSMF2CLIP\xF0SMF2CLIP\0\x40\0\0", 10);
    assert_eq!(reading.report.findings()[0].places()[0].bytes, 0..10);
    // Never a whole packet behind them.
    for bytes in [&b"\0SMF2CLIP"[..], b"\0SMF2CLIP\xF0\x20\0\0"] {
        assert_eq!(
            read::read(bytes, &ReadOptions::new(u32::MAX))
                .unwrap_err()
                .kind,
            RefusedKind::NoHeader
        );
    }
}

#[test]
fn a_clip_and_a_midi_file_in_one() {
    let sound = unhex(SMALLEST);
    let midi = survey::files::one(survey::files::NOTE);
    let read = |bytes: &[u8]| read::read(bytes, &ReadOptions::new(u32::MAX)).unwrap();
    let is_clip = |reading: &Reading| matches!(reading.content, Content::Clip(_));
    // What comes first counts.
    assert!(is_clip(&read(&[&[0][..], &sound, &midi].concat())));
    assert!(!is_clip(&read(&[&[0][..], &midi, &sound].concat())));
    assert!(!is_clip(&read(&[&midi[..], &sound].concat())));
    // A track before it is an earlier file whose header is broken: lost, and damage.
    let bytes = [&midi[1..], &sound].concat();
    let reading = read(&bytes);
    let lost = (FindingKind::BytesBeforeHeader, Level::Lost, true, 1);
    assert_eq!(findings(&reading)[0], lost);
    assert!(
        !clip(&reading).timing_certain
            && events(clip(&reading)).all(|event| event.level() == Level::Uncertain)
    );
    let first = &reading.report.account()[0];
    assert_eq!(
        (first.bytes.clone(), first.kind),
        (0..midi.len() as u32 - 1, StretchKind::Lost)
    );
}

#[test]
fn values_that_cannot_be() {
    let no_tempo: &[u32] = &[0xD010_0000, 0, 0, 0];
    let no_beats: &[u32] = &[0xD010_0001, 0x0002_0800, 0, 0];
    // Seven bytes in a part that holds six.
    let too_many: &[u32] = &[0x3007_7D01, 0];
    let bytes = music(&[&dcs(480), no_tempo, &dcs(480), no_beats, &dcs(0), too_many]);
    let reading = expect(
        &bytes,
        &[
            (FindingKind::TempoZero, Level::Uncertain),
            (FindingKind::TimeSignatureImpossible, Level::Uncertain),
            fault(ClipFault::PacketDamaged, Level::Uncertain),
        ],
    );
    let mut read = clip(&reading).try_clone().unwrap();
    assert!(
        read.after[2..]
            .iter()
            .all(|event| event.level() == Level::Uncertain && event.tick().certain)
    );
    assert_eq!(read.settle(), 3);
    assert_eq!(
        refusals(&read),
        [
            (ClipPlace::After(2), Why::Damaged(DamageReason::TempoZero)),
            (
                ClipPlace::After(3),
                Why::Damaged(DamageReason::TimeSignature)
            ),
            // Two quarters behind the start of a 4/4 bar.
            (ClipPlace::After(3), Why::MeterOffBar),
            (ClipPlace::After(4), Why::Impossible),
        ]
    );
    let left_out = |event| Change {
        at: At::Clip(ClipPlace::After(event)),
        kind: ChangeKind::LeftOut(LeftOut::Damaged),
    };
    assert_eq!(
        read.leave_out_damaged().unwrap(),
        [left_out(2), left_out(3), left_out(4)]
    );
    let left = file(&[
        &dcs(0),
        &quarter(480),
        &dcs(0),
        START,
        TEMPO,
        METER,
        &dcs(960),
        END,
    ]);
    assert_eq!(read.write().unwrap().bytes, left);
}

#[test]
fn a_note_value_below_every_note_is_impossible() {
    let meter = |power: u32| [0xD010_0001, 0x0400_0800 | power << 16, 0, 0];
    let read = |power: u32| {
        file(&[
            &dcs(0),
            &quarter(480),
            &dcs(0),
            START,
            TEMPO,
            &meter(power),
            &dcs(480),
            VOLUME,
            &dcs(0),
            END,
        ])
    };
    // 1/65,536 is the last.
    assert!(ClipMessage::new(&[packet(&meter(16))]).is_ok());
    let _ = expect(&read(16), &[]);
    for power in [17, 255] {
        assert_eq!(
            ClipMessage::new(&[packet(&meter(power))]).err(),
            Some(BuildError::Impossible)
        );
        let mut read = clip(&expect(
            &read(power),
            &[(FindingKind::TimeSignatureImpossible, Level::Uncertain)],
        ))
        .try_clone()
        .unwrap();
        let _ = read.settle();
        assert_eq!(
            refusals(&read),
            [(
                ClipPlace::After(1),
                Why::Damaged(DamageReason::TimeSignature)
            )],
            "{power}"
        );
    }
}

#[test]
fn a_message_is_given_as_its_packets() {
    fn packets(of: &impl AsRef<[Packet]>) -> &[Packet] {
        of.as_ref()
    }
    let parts = [&[0x3016_7D01, 0x0203_0405][..], &[0x3031_0600, 0]].map(packet);
    assert_eq!(packets(&ClipMessage::new(&parts).unwrap()), parts);
    assert_eq!(
        packets(&ClipMessage::new(&[packet(VOLUME)]).unwrap()),
        [packet(VOLUME)]
    );
}

#[test]
fn the_marks_of_the_frame_are_removed_where_they_are_wrong() {
    // Behind End of Clip a second one may stand, and it stays there. The lists are public, so it can be moved into the music, where
    // it is not allowed.
    let bytes = [
        music(&[&dcs(960), VOLUME]),
        file(&[&dcs(0), END])[8..].to_vec(),
    ]
    .concat();
    let mut read = clip(&open(&bytes)).try_clone().unwrap();
    let _ = read.settle();
    assert_eq!((read.after.len(), read.after_end.len()), (3, 1));
    assert_eq!(read.leave_out_damaged().unwrap(), []);
    let mark = read.after_end.pop().unwrap();
    read.after.push(mark);
    assert_eq!(refusals(&read), [(ClipPlace::After(3), Why::Impossible)]);
    let left_out = Change {
        at: At::Clip(ClipPlace::After(3)),
        kind: ChangeKind::LeftOut(LeftOut::Damaged),
    };
    assert_eq!(read.leave_out_damaged().unwrap(), [left_out]);
    assert_eq!(read.write().unwrap().bytes, music(&[&dcs(960), VOLUME]));
}

#[test]
fn broken_parts() {
    let start: &[u32] = &[0x3016_7D01, 0x0203_0405];
    let end: &[u32] = &[0x3031_0600, 0];
    let broken = fault(ClipFault::PartsBroken, Level::Uncertain);
    // An end without a beginning, a beginning without an end, a second beginning.
    for (packets, count, why) in [
        (vec![end], 1, vec![Why::PartsBroken]),
        (vec![start], 1, vec![]),
        (vec![start, start, end], 2, vec![]),
        (
            vec![&[0x3026_0101, 0x0101_0101][..], end],
            1,
            vec![Why::PartsBroken],
        ),
    ] {
        let bytes = music(&[&[&dcs(0)[..]], &packets[..]].concat());
        let reading = expect(&bytes, &[broken]);
        let mut read = clip(&reading).try_clone().unwrap();
        assert_eq!(read.after.len(), 2 + count);
        let _ = read.settle();
        if why.is_empty() {
            let written = again("a message without an end", &read);
            assert_eq!(
                written.changes,
                [Change {
                    at: At::Clip(ClipPlace::After(2)),
                    kind: ChangeKind::SysExClosed
                }]
            );
        } else {
            assert_eq!(
                refusals(&read),
                why.iter()
                    .map(|why| (ClipPlace::After(2), *why))
                    .collect::<Vec<_>>()
            );
        }
    }
    // The missing end is set at the last packet: Start becomes Complete.
    let mut read = clip(&open(&music(&[&dcs(0), start]))).try_clone().unwrap();
    let _ = read.settle();
    assert_eq!(
        read.write().unwrap().bytes,
        music(&[&dcs(0), &[0x3006_7D01, 0x0203_0405]])
    );
}

/// Whether each message behind the start is whole, and whether the reader found that parts are missing.
fn whole(packets: &[&[u32]]) -> (Vec<bool>, bool) {
    let reading = open(&music(&[&[&dcs(0)[..]], packets].concat()));
    let after = &clip(&reading).after[2..];
    (
        after.iter().map(|event| event.message.is_whole()).collect(),
        has(&reading, FindingKind::Clip(ClipFault::PartsBroken)),
    )
}

#[test]
fn chunks_of_a_mixed_data_set() {
    // M2-104 section 7.9.1. Set 0 in group 0; the header and one payload, 32 bytes; how many chunks there are, and which this is.
    let header =
        |chunks: u32, chunk: u32| [0x5080_0020, chunks << 16 | chunk, 0x007D_FFFF, 0x0001_0002];
    let payload: &[u32] = &[0x5090_0102, 0x0304_0506, 0x0708_090A, 0x0B0C_0D0E];
    let set = |list: &[(u32, u32)]| {
        let headers: Vec<_> = list
            .iter()
            .map(|(chunks, chunk)| header(*chunks, *chunk))
            .collect();
        whole(
            &headers
                .iter()
                .flat_map(|header| [&header[..], payload])
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(set(&[(1, 1)]), (vec![true], false));
    assert_eq!(set(&[(3, 1), (3, 2), (3, 3)]), (vec![true], false));
    // One is missing, one is there twice, they come in another order, or the number of chunks changes.
    for broken in [
        &[(3, 1), (3, 3)][..],
        &[(3, 1), (3, 2), (3, 2)],
        &[(3, 1), (3, 2), (3, 2), (3, 3)],
        &[(3, 1), (3, 1), (3, 2), (3, 3)],
    ] {
        let (messages, is_found) = set(broken);
        assert!(
            is_found && messages.contains(&false),
            "{broken:?}: {messages:?}"
        );
    }
    for broken in [
        &[(3, 1), (2, 2)][..],
        &[(3, 1), (4, 2), (4, 3), (4, 4)],
        &[(2, 2)],
        &[(3, 1), (3, 2)],
    ] {
        assert_eq!(set(broken), (vec![false], true), "{broken:?}");
    }
    // 0: how many is not known yet. The last chunk states it.
    assert_eq!(set(&[(0, 1), (0, 2), (3, 3)]), (vec![true], false));
    assert_eq!(set(&[(0, 1), (3, 3)]), (vec![false], true));
    assert_eq!(set(&[(0, 1), (0, 2)]), (vec![false], true));
    assert_eq!(set(&[(0, 1), (0, 2), (1, 3)]), (vec![false], true));
    // Chunk 0: the sender breaks off the set. What comes next is another one.
    let broken_off: &[u32] = &[0x5080_0010, 0x0003_0000, 0x007D_FFFF, 0x0001_0002];
    assert_eq!(
        whole(&[&header(3, 1), payload, broken_off]),
        (vec![false], true)
    );
    // Reaching chunk 65,535 with total 0 (unknown) does not close the set as whole.
    let max_chunks: Vec<[u32; 4]> = (1..=u32::from(u16::MAX))
        .map(|c| [0x5080_0010, c, 0x007D_FFFF, 0x0001_0002])
        .collect();
    let refs: Vec<&[u32]> = max_chunks.iter().map(|chunk| &chunk[..]).collect();
    assert_eq!(whole(&refs), (vec![false], true));
    assert_eq!(
        whole(&[&header(3, 1), payload, broken_off, &header(1, 1), payload]),
        (vec![false, true], true)
    );
    assert_eq!(whole(&[broken_off]), (vec![false], true));
}

#[test]
fn an_exclusive_message_that_the_sender_breaks_off() {
    // System Exclusive 8, stream 1: a beginning, and M2-104 section 7.8.1: status 3 with F instead of a number of bytes.
    let start: &[u32] = &[0x501E_0100, 0x7D01_0203, 0x0405_0607, 0x0809_0A0B];
    let end: &[u32] = &[0x5031_0100, 0, 0, 0];
    let broken_off: &[u32] = &[0x503F_0100, 0, 0, 0];
    assert_eq!(whole(&[start, end]), (vec![true], false));
    assert_eq!(whole(&[start, broken_off]), (vec![false], true));
    assert_eq!(
        whole(&[start, broken_off, start, end]),
        (vec![false, true], true)
    );
    // It has ended, so nothing goes on with it.
    assert_eq!(whole(&[start, broken_off, end]), (vec![false, false], true));
    assert_eq!(whole(&[broken_off]), (vec![false], true));
}

#[test]
fn real_time_between_the_parts_of_a_message() {
    // M1 table T-7: F8 to FF are System Real Time, F9 and FD too, though they mean nothing yet.
    let (start, end): (&[u32], &[u32]) = (&[0x3016_7D01, 0x0203_0405], &[0x3031_0600, 0]);
    for status in 0xF8..=0xFF {
        assert_eq!(
            whole(&[start, &[0x1000_0000 | status << 16], end]),
            (vec![true, true], false),
            "{status:02X}"
        );
    }
    let is_interrupted = |status: u32| {
        let reading = open(&music(&[
            &dcs(0),
            start,
            &[0x1000_0000 | status << 16],
            end,
        ]));
        has(&reading, FindingKind::SysExInterrupted)
    };
    assert_eq!(
        (0xF6..=0xFF)
            .filter(|status| is_interrupted(*status))
            .collect::<Vec<_>>(),
        [0xF6, 0xF7]
    );
}

#[test]
fn long_messages_side_by_side() {
    // Two streams of System Exclusive 8, a set of two chunks and a text, all in group 0, each in several packets.
    let (group, set, manufacturer) = (Group::MIN, U4::low_bits(3), Manufacturer16::One(U7::MAX));
    let set = MixedSet {
        group,
        set,
        manufacturer,
        device: 0xFFFF,
        sub1: 1,
        sub2: 2,
    };
    let data = (0..60_000_u32).map(|byte| byte as u8).collect::<Vec<_>>();
    let mixed = set
        .cut(&data)
        .unwrap()
        .map(|packet| packet.words().to_vec())
        .collect::<Vec<_>>();
    let one = ClipMessage::sysex8(Group::MIN, 1, &data[..40]).unwrap();
    let two = ClipMessage::sysex8(Group::MIN, 2, &data[100..150]).unwrap();
    let text = ClipMessage::text(
        Group::MIN,
        Address::Group,
        FlexText::Composer,
        &"Őszi dal ".repeat(9),
    )
    .unwrap();
    let mut lists = [mixed, words(&one), words(&two), words(&text)].map(|list| list.into_iter());
    let mut row = vec![dcs(0).to_vec()];
    loop {
        let before = row.len();
        row.extend(lists.iter_mut().filter_map(Iterator::next));
        if row.len() == before {
            break;
        }
    }
    let reading = expect(
        &music(&row.iter().map(Vec::as_slice).collect::<Vec<_>>()),
        &[],
    );
    let after = &clip(&reading).after[2..];
    assert_eq!(after.len(), 4);
    assert_eq!(after[0].message.data().unwrap().unwrap(), data);
    assert_eq!(after[1].message, one);
    assert_eq!(after[2].message, two);
    assert_eq!(
        after[3].message.data().unwrap().unwrap(),
        "Őszi dal ".repeat(9).as_bytes()
    );
    let _ = again("side by side", clip(&reading));
}

#[test]
fn reserved_bits_outside_events_are_told() {
    let mut bytes = unhex(SMALLEST);
    bytes[35] = 1;
    let reading = expect(&bytes, &[fault(ClipFault::ReservedBits, Level::Repaired)]);
    assert_eq!(reading.report.findings()[0].places()[0].bytes, 16..36);
}

#[test]
fn property_exchange() {
    let inquiry: &[u32] = &[0x3006_7E7F, 0x0D34_0201];
    let reading = expect(
        &music(&[&dcs(0), inquiry]),
        &[fault(ClipFault::PropertyExchange, Level::Repaired)],
    );
    assert_eq!(
        refusals(clip(&reading)),
        [(ClipPlace::After(2), Why::PropertyExchange)]
    );
    // The same in System Exclusive 8: the manufacturer number has two bytes.
    let inquiry: &[u32] = &[0x5007_0000, 0x7E7F_0D34, 0x0200_0000, 0];
    let reading = expect(
        &music(&[&dcs(0), inquiry]),
        &[fault(ClipFault::PropertyExchange, Level::Repaired)],
    );
    assert_eq!(
        refusals(clip(&reading)),
        [(ClipPlace::After(2), Why::PropertyExchange)]
    );
}

#[test]
fn two_tempos_at_one_tick() {
    let slower: &[u32] = &[0xD010_0000, 60_000_000, 0, 0];
    let reading = expect(
        &music(&[slower]),
        &[(FindingKind::TempoTwice, Level::Uncertain)],
    );
    let mut read = clip(&reading).try_clone().unwrap();
    assert_eq!(refusals(&read), [(ClipPlace::After(2), Why::Uncertain)]);
    let _ = read.settle();
    let written = again("two tempos", &read);
    assert_eq!(
        written.changes,
        [
            Change {
                at: At::Clip(ClipPlace::After(0)),
                kind: ChangeKind::LeftOut(LeftOut::Overridden)
            },
            Change {
                at: At::Clip(ClipPlace::After(2)),
                kind: ChangeKind::OrderChanged
            },
        ]
    );
    assert_eq!(
        written.bytes,
        file(&[
            &dcs(0),
            &quarter(480),
            &dcs(0),
            START,
            slower,
            METER,
            &dcs(0),
            END
        ])
    );
}

// ------------------------------------------------------------------------------------------ writing

fn refused(at: At, why: Why) -> WriteError {
    WriteError::Refused(vec![midi_format::smf::write::Refusal { at, why }])
}

/// What stands against writing, without what is said of the whole file.
fn refusals(clip: &Clip) -> Vec<(ClipPlace, Why)> {
    match clip.write() {
        Ok(_) => Vec::new(),
        Err(WriteError::Refused(list)) => {
            assert!(list.is_sorted_by_key(|refusal| refusal.at) && !list.is_empty());
            let place = |at| {
                if let At::Clip(place) = at {
                    place
                } else {
                    ClipPlace::Start
                }
            };
            list.iter()
                .map(|refusal| (place(refusal.at), refusal.why))
                .collect()
        }
        Err(error) => panic!("{error}"),
    }
}

/// Writes, reads that, and writes again: no fault, the same content after the changes, and the same bytes.
#[track_caller]
fn again(name: &str, clip: &Clip) -> Written {
    let written = clip
        .write()
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    let reading = open(&written.bytes);
    assert_eq!(
        reading.report.worst(),
        Level::Exact,
        "{name}: {:?}: {}",
        reading.report.findings(),
        hex(&written.bytes)
    );
    let read = self::clip(&reading);
    if written.changes.is_empty() {
        assert_eq!(clip.same_content(read), Ok(()), "{name}");
    }
    let second = read
        .write()
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    assert!(second.changes.is_empty(), "{name}: {:?}", second.changes);
    assert_eq!(second.bytes, written.bytes, "{name}");
    written
}

fn group(number: u8) -> Group {
    Group::new(number).unwrap()
}

fn beats(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).unwrap()
}

fn plain(length: u64) -> NewClipNote {
    let key = U7::new(60).unwrap();
    NewClipNote::new(0, length, Group::MIN, Channel::MIN, key, 0x8000)
}

fn packet(words: &[u32]) -> Packet {
    Packet::from_words(words).unwrap().0
}

/// 100 ticks a quarter: clocks fall on every 25th tick only.
fn hundred() -> Clip {
    Clip::new(NonZeroU16::new(100).unwrap())
}

#[test]
fn refused_by_place() {
    let mut made = hundred();
    let mut adding = made.add_after();
    adding
        .time_signature(0, Group::MIN, NonZeroU8::new(3).unwrap(), 4)
        .unwrap();
    adding.tempo(25, Group::MIN, beats(120), beats(1)).unwrap();
    adding.tempo(30, Group::MIN, beats(120), beats(1)).unwrap();
    adding
        .time_signature(300, Group::MIN, NonZeroU8::new(4).unwrap(), 4)
        .unwrap();
    adding
        .time_signature(600, Group::MIN, NonZeroU8::new(4).unwrap(), 4)
        .unwrap();
    // No meter is stated for this group, so nothing tells where its bars begin.
    adding
        .time_signature(601, group(1), NonZeroU8::new(4).unwrap(), 4)
        .unwrap();
    adding.packet(650, packet(ON)).unwrap();
    adding.done().unwrap();
    assert_eq!(
        refusals(&made),
        [
            (ClipPlace::After(2), Why::TempoOffClock),
            (ClipPlace::After(4), Why::MeterOffBar),
            (ClipPlace::After(6), Why::NoteWithoutEnd),
        ]
    );

    let mut made = hundred();
    made.start = Some(Tick {
        at: 10,
        certain: false,
    });
    made.end = Some(Tick {
        at: 5,
        certain: true,
    });
    let event = |at, words| {
        let message = ClipMessage::new(&[packet(words)]).unwrap();
        ClipEvent::new(Tick { at, certain: true }, 0..0, Level::Exact, message).unwrap()
    };
    made.before.push(event(11, VOLUME));
    made.after.extend([event(12, VOLUME), event(11, VOLUME)]);
    assert_eq!(
        refusals(&made),
        [
            (ClipPlace::Before(0), Why::OutOfOrder),
            (ClipPlace::Start, Why::Uncertain),
            (ClipPlace::After(1), Why::OutOfOrder),
            (ClipPlace::End, Why::OutOfOrder),
        ]
    );
}

#[test]
fn notes_and_what_ends_them() {
    let second_on: &[u32] = &[0x4090_3C00, 0x1000_0000];
    for (packets, open) in [
        (vec![ON, OFF], vec![]),
        // Velocity 0 begins a note in MIDI 2.0, and ends one in MIDI 1.0.
        (vec![&[0x4090_3C00, 0][..]], vec![2]),
        (vec![&[0x2090_3C40][..], &[0x2090_3C00]], vec![]),
        // First with first.
        (vec![ON, second_on, OFF], vec![3]),
        // All Notes Off, 123, ends those before it in its channel.
        (
            vec![ON, second_on, &[0x40B0_7B00, 0], ON, &[0x41B0_7B00, 0]],
            vec![5],
        ),
        (vec![OFF, ON], vec![3]),
    ] {
        let reading = open_music(&packets);
        let wanted = open
            .iter()
            .map(|event| (ClipPlace::After(*event), Why::NoteWithoutEnd))
            .collect::<Vec<_>>();
        assert_eq!(refusals(clip(&reading)), wanted, "{packets:08X?}");
    }
}

/// The events of a clip that were built by hand: 480 ticks a quarter, the music from tick 10 to tick 100.
fn with_events(before: &[(u64, &[u32])], after: &[(u64, &[u32])]) -> Clip {
    let mut made = Clip::new(NonZeroU16::new(480).unwrap());
    made.set_start(10).unwrap();
    let mut adding = made.add_before();
    for (tick, words) in before {
        adding.packet(*tick, packet(words)).unwrap();
    }
    adding.done().unwrap();
    let mut adding = made.add_after();
    for (tick, words) in after {
        adding.packet(*tick, packet(words)).unwrap();
    }
    adding.done().unwrap();
    made.set_end(100).unwrap();
    made
}

/// Ends the open notes, and compares the list, both parts and the end. The clip can then be written, and nothing is left to do.
#[track_caller]
fn ends_notes(
    made: &mut Clip,
    rule: OpenEnd,
    list: &[(ClipPlace, u64)],
    before: &[(u64, &[u32])],
    after: &[(u64, &[u32])],
    end: u64,
) {
    let list = list
        .iter()
        .map(|(at, tick)| Change {
            at: At::Clip(*at),
            kind: ChangeKind::NoteEnded { tick: *tick },
        })
        .collect::<Vec<_>>();
    assert_eq!(made.end_open_notes(rule), Ok(list), "{rule:?}");
    let wanted = |events: &[(u64, &[u32])]| {
        events
            .iter()
            .map(|(tick, words)| (*tick, words.to_vec()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        (told(&made.before), told(&made.after)),
        (wanted(before), wanted(after)),
        "{rule:?}"
    );
    assert_eq!(made.end.unwrap().at, end, "{rule:?}");
    assert_eq!(again("ended", made).changes, []);
    assert_eq!(made.end_open_notes(rule), Ok(vec![]), "{rule:?}");
}

#[test]
fn open_notes_get_an_end() {
    use ClipPlace::{After, Before};
    // Two of MIDI 2.0 on one key, and one of MIDI 1.0 in another group. The ends are of the same protocol: 8000 is the release velocity
    // of which nothing is known, and a Note On with velocity 0 says nothing of it.
    let (old, old_off): (&[u32], &[u32]) = (&[0x2190_3C40], &[0x2190_3C00]);
    let make = || with_events(&[], &[(10, ON), (14, ON), (16, old)]);
    ends_notes(
        &mut make(),
        OpenEnd::AtEndOfTrack,
        &[(After(0), 100), (After(1), 100), (After(2), 100)],
        &[],
        &[
            (10, ON),
            (14, ON),
            (16, old),
            (100, OFF),
            (100, OFF),
            (100, old_off),
        ],
        100,
    );
    // The end comes before the start at the same tick.
    ends_notes(
        &mut make(),
        OpenEnd::AtNextStart,
        &[(After(0), 14), (After(1), 100), (After(2), 100)],
        &[],
        &[
            (10, ON),
            (14, OFF),
            (14, ON),
            (16, old),
            (100, OFF),
            (100, old_off),
        ],
        100,
    );
    // The end of the clip moves behind the last one.
    ends_notes(
        &mut make(),
        OpenEnd::After(90),
        &[(After(0), 100), (After(1), 104), (After(2), 106)],
        &[],
        &[
            (10, ON),
            (14, ON),
            (16, old),
            (100, OFF),
            (104, OFF),
            (106, old_off),
        ],
        106,
    );
    // Without a length the end comes after its start.
    ends_notes(
        &mut make(),
        OpenEnd::After(0),
        &[(After(0), 10), (After(1), 14), (After(2), 16)],
        &[],
        &[
            (10, ON),
            (10, OFF),
            (14, ON),
            (14, OFF),
            (16, old),
            (16, old_off),
        ],
        100,
    );

    // Notes that begin before the start end there too, or after it.
    let make = || with_events(&[(2, ON), (7, ON)], &[(10, VOLUME)]);
    ends_notes(
        &mut make(),
        OpenEnd::After(4),
        &[(Before(0), 6), (Before(1), 11)],
        &[(2, ON), (6, OFF), (7, ON)],
        &[(10, VOLUME), (11, OFF)],
        100,
    );
    ends_notes(
        &mut make(),
        OpenEnd::After(3),
        &[(Before(0), 5), (Before(1), 10)],
        &[(2, ON), (5, OFF), (7, ON)],
        &[(10, OFF), (10, VOLUME)],
        100,
    );
    ends_notes(
        &mut make(),
        OpenEnd::AtNextStart,
        &[(Before(0), 7), (Before(1), 100)],
        &[(2, ON), (7, OFF), (7, ON)],
        &[(10, VOLUME), (100, OFF)],
        100,
    );
}

#[test]
fn a_new_end_can_go_to_another_note() {
    use ClipPlace::After;
    // The first start gets the first end: that at 15, made for the second note. The second gets the one at 20 that was there.
    let mut made = with_events(&[], &[(10, ON), (12, ON), (20, OFF)]);
    ends_notes(
        &mut made,
        OpenEnd::After(3),
        &[(After(0), 15), (After(1), 20)],
        &[],
        &[(10, ON), (12, ON), (15, OFF), (20, OFF)],
        100,
    );
    // Behind that end, only the second note changes.
    let mut made = with_events(&[], &[(10, ON), (12, ON), (20, OFF)]);
    ends_notes(
        &mut made,
        OpenEnd::After(9),
        &[(After(1), 21)],
        &[],
        &[(10, ON), (12, ON), (20, OFF), (21, OFF)],
        100,
    );
    // All Notes Off has ended the first one, and an end without a note stays what it is.
    let all_off: &[u32] = &[0x40B0_7B00, 0];
    let mut made = with_events(&[], &[(10, OFF), (11, ON), (12, all_off), (13, ON)]);
    ends_notes(
        &mut made,
        OpenEnd::After(1),
        &[(After(3), 14)],
        &[],
        &[(10, OFF), (11, ON), (12, all_off), (13, ON), (14, OFF)],
        100,
    );
}

/// A new end comes before the others of its tick, so a note can get another release velocity at the tick at which it ended before.
#[test]
fn a_new_end_can_change_only_the_release() {
    use ClipPlace::{After, Before};
    let fast: &[u32] = &[0x4080_3C00, 0x1234_0000];
    // The first note gets the new end and the second the one that was there. The note of another key keeps its own.
    let (other, other_off): (&[u32], &[u32]) =
        (&[0x4090_3D00, 0x8000_0000], &[0x4080_3D00, 0x1234_0000]);
    let mut made = with_events(
        &[],
        &[(10, ON), (11, other), (12, ON), (20, fast), (20, other_off)],
    );
    ends_notes(
        &mut made,
        OpenEnd::After(8),
        &[(After(0), 20), (After(2), 20)],
        &[],
        &[
            (10, ON),
            (11, other),
            (12, ON),
            (20, OFF),
            (20, fast),
            (20, other_off),
        ],
        100,
    );
    // The first of three notes gets the new end, and each of the others that of the note before it.
    let slow: &[u32] = &[0x4080_3C00, 0xF000_0000];
    let mut made = with_events(&[], &[(10, ON), (11, ON), (12, ON), (20, fast), (20, slow)]);
    ends_notes(
        &mut made,
        OpenEnd::After(8),
        &[(After(0), 20), (After(1), 20), (After(2), 20)],
        &[],
        &[
            (10, ON),
            (11, ON),
            (12, ON),
            (20, OFF),
            (20, fast),
            (20, slow),
        ],
        100,
    );
    // With the same release velocity nothing changes for the first one.
    let mut made = with_events(&[], &[(10, ON), (12, ON), (20, OFF)]);
    ends_notes(
        &mut made,
        OpenEnd::After(8),
        &[(After(1), 20)],
        &[],
        &[(10, ON), (12, ON), (20, OFF), (20, OFF)],
        100,
    );
    // The end of a note without a length comes after the one that was there, so the first note keeps its own.
    let mut made = with_events(&[], &[(10, ON), (20, ON), (20, fast)]);
    ends_notes(
        &mut made,
        OpenEnd::After(0),
        &[(After(1), 20)],
        &[],
        &[(10, ON), (20, ON), (20, fast), (20, OFF)],
        100,
    );
    // The new end comes after Start of Clip, the one that was there before it.
    let mut made = with_events(&[(2, ON), (7, ON), (10, fast)], &[(10, VOLUME)]);
    ends_notes(
        &mut made,
        OpenEnd::After(3),
        &[(Before(1), 10)],
        &[(2, ON), (7, ON), (10, fast)],
        &[(10, OFF), (10, VOLUME)],
        100,
    );
    // In MIDI 1.0 a Note On with velocity 0 stands for a Note Off with velocity 64.
    let (on, off): (&[u32], &[u32]) = (&[0x2090_3C40], &[0x2090_3C00]);
    for (there, changed) in [
        (&[0x2080_3C40][..], &[(After(1), 20)][..]),
        (&[0x2080_3C05], &[(After(0), 20), (After(1), 20)]),
    ] {
        let mut made = with_events(&[], &[(10, on), (12, on), (20, there)]);
        ends_notes(
            &mut made,
            OpenEnd::After(8),
            changed,
            &[],
            &[(10, on), (12, on), (20, off), (20, there)],
            100,
        );
    }
}

#[test]
fn open_notes_that_get_no_end() {
    let unchanged = |made: &mut Clip, rule| {
        let before = made.try_clone().unwrap();
        let error = made.end_open_notes(rule).unwrap_err();
        assert_eq!(*made, before);
        error
    };
    let mut made = with_events(&[], &[(10, ON), (14, ON)]);
    assert_eq!(
        unchanged(&mut made, OpenEnd::After(u64::MAX)),
        EditError::TimeTooLarge
    );
    assert_eq!(
        unchanged(&mut made, OpenEnd::After(Tick::MAX - 10)),
        EditError::TimeTooLarge
    );
    made.after[1].doubt_time();
    made.end.as_mut().unwrap().certain = false;
    let places = |places: &[ClipPlace]| {
        EditError::Unsettled(places.iter().map(|place| At::Clip(*place)).collect())
    };
    assert_eq!(
        unchanged(&mut made, OpenEnd::After(1)),
        places(&[ClipPlace::After(1), ClipPlace::End])
    );
    assert_eq!(made.settle(), 2);
    made.after.swap(0, 1);
    assert_eq!(
        unchanged(&mut made, OpenEnd::After(1)),
        places(&[ClipPlace::After(1)])
    );
    made.after.swap(0, 1);
    let late = made.after.pop().unwrap();
    made.after_end.push(late);
    assert_eq!(
        unchanged(&mut made, OpenEnd::After(1)),
        places(&[ClipPlace::AfterEnd(0)])
    );
    let _ = made.take_in_after_end().unwrap();
    assert_eq!(made.end_open_notes(OpenEnd::After(1)).unwrap().len(), 2);
}

#[test]
fn only_what_was_changed_is_written_anew() {
    // One file with each of the three changes, between messages that stay: the changes of one event reach no other.
    let packets: [&[u32]; 10] = [
        &dcs(0),
        &[0xD010_0104, 0x65CC_8100, 0, 0],
        &dcs(0),
        &[0xD010_0104, 0x6162_6300, 0, 0],
        &dcs(0),
        &[0x4080_BC00, 0x8000_0000],
        &dcs(0),
        &[0xD010_0104, 0xC3A9_0000, 0, 0],
        &dcs(0),
        &[0x3012_7D01, 0],
    ];
    let mut read = open(&music(&packets)).into_clip().unwrap();
    let _ = read.settle();
    let written = again("three changes", &read);
    let change = |event, kind| Change {
        at: At::Clip(ClipPlace::After(event)),
        kind,
    };
    let wanted = [
        change(2, ChangeKind::TextComposed),
        change(4, ChangeKind::SurplusLeftOut),
        change(6, ChangeKind::SysExClosed),
    ];
    assert_eq!(written.changes, wanted);
    let mut packets = packets;
    (packets[1], packets[5], packets[9]) = (
        &[0xD010_0104, 0xC3A9_0000, 0, 0],
        &[0x4080_3C00, 0x8000_0000],
        &[0x3002_7D01, 0],
    );
    assert_eq!(hex(&written.bytes), hex(&music(&packets)));
}

#[test]
fn the_types_of_writing_are_at_each_place_that_uses_them() {
    let of_a_clip: Result<midi_format::clip::write::Written, midi_format::clip::write::WriteError> =
        hundred().write();
    let change: midi_format::convert::Change = Change {
        at: At::File,
        kind: midi_format::clip::write::ChangeKind::SurplusLeftOut,
    };
    assert!(of_a_clip.is_ok() && matches!(change.at, midi_format::convert::At::File));
}

fn open_music(packets: &[&[u32]]) -> Reading {
    let timed = packets
        .iter()
        .flat_map(|packet| [&[0x0040_0001][..], *packet])
        .collect::<Vec<_>>();
    open(&music(&timed))
}

#[test]
fn texts_that_are_none() {
    // A cut letter, a byte order mark, a zero in the middle.
    for text in [
        [0xD010_0104, 0x41C5_0000, 0, 0],
        [0xD010_0104, 0xEFBB_BF41, 0, 0],
        [0xD010_0104, 0x4100_4100, 0, 0],
    ] {
        let reading = expect(&music(&[&dcs(0), &text]), &[]);
        assert_eq!(
            refusals(clip(&reading)),
            [(ClipPlace::After(2), Why::TextWrong)]
        );
    }
}

#[test]
fn letters_are_composed() {
    // M2-104 section 1.8: form NFC. `e` and U+0301 become U+00E9, `C3 A9`; for a text and for the name of an endpoint.
    let bytes = music(&[
        &dcs(0),
        &[0xD010_0104, 0x65CC_8100, 0, 0],
        &dcs(0),
        &[0xF003_65CC, 0x8162_0000, 0, 0],
    ]);
    let reading = expect(&bytes, &[]);
    assert_eq!(
        clip(&reading).after[2].message.data().unwrap().unwrap(),
        "e\u{301}".as_bytes(),
        "kept as it was"
    );
    let written = again("composed", clip(&reading));
    let change = |event| Change {
        at: At::Clip(ClipPlace::After(event)),
        kind: ChangeKind::TextComposed,
    };
    assert_eq!(written.changes, [change(2), change(3)]);
    let wanted = music(&[
        &dcs(0),
        &[0xD010_0104, 0xC3A9_0000, 0, 0],
        &dcs(0),
        &[0xF003_C3A9, 0x6200_0000, 0, 0],
    ]);
    assert_eq!(hex(&written.bytes), hex(&wanted));

    // In NFC U+0958 would be U+0915 and U+093C. The crate does not know the marks of India: the text stays as it is.
    let hindi = "\u{958}".repeat(128);
    let mut made = Clip::new(NonZeroU16::new(480).unwrap());
    let mut adding = made.add_after();
    adding
        .text(0, Group::MIN, FlexText::Lyrics, &hindi)
        .unwrap();
    adding.done().unwrap();
    let written = again("Hindi", &made);
    assert_eq!(written.changes, []);
    let read = open(&written.bytes);
    assert_eq!(
        clip(&read).after[0].message.data().unwrap().unwrap(),
        hindi.as_bytes()
    );
}

#[test]
fn reserved_bits_are_not_written() {
    let reading = expect(
        &music(&[
            &dcs(0),
            &[0x4090_3CFF, 0x8000_0001],
            &[0x4080_BC00, 0x8000_0000],
        ]),
        &[fault(ClipFault::ReservedBits, Level::Repaired)],
    );
    let written = again("reserved bits", clip(&reading));
    // The attribute type FF is a value; the top bit of the key is reserved.
    assert_eq!(
        written.changes,
        [Change {
            at: At::Clip(ClipPlace::After(3)),
            kind: ChangeKind::SurplusLeftOut
        }]
    );
    assert_eq!(
        written.bytes,
        music(&[
            &dcs(0),
            &[0x4090_3CFF, 0x8000_0001],
            &dcs(0),
            &[0x4080_3C00, 0x8000_0000]
        ])
    );
}

#[test]
fn settings_go_to_their_place() {
    let mut made = Clip::new(NonZeroU16::new(480).unwrap());
    made.set_start(100).unwrap();
    let mut adding = made.add_before();
    adding.packet(0, packet(VOLUME)).unwrap();
    adding
        .time_signature(0, Group::MIN, NonZeroU8::new(4).unwrap(), 4)
        .unwrap();
    adding.packet(0, packet(TEMPO)).unwrap();
    adding.done().unwrap();
    made.add_profile(
        Group::MIN,
        U7::MIN,
        [0x7E, 0x20, 0, 1, 1].map(|byte| U7::new(byte).unwrap()),
        U14::new(1).unwrap(),
    )
    .unwrap();
    let bytes = again("built", &made).bytes;
    let wanted = [
        PROFILE,
        &dcs(0),
        &quarter(480),
        &dcs(0),
        TEMPO,
        &dcs(0),
        METER,
        &dcs(0),
        VOLUME,
        &dcs(100),
        START,
        &dcs(0),
        END,
    ];
    assert_eq!(hex(&bytes), hex(&file(&wanted)));

    // The same in the wrong order is put right, and told.
    made.before.reverse();
    let profile = made.profiles.pop().unwrap();
    made.before.push(profile);
    let written = made.write().unwrap();
    assert_eq!(written.bytes, bytes);
    let change = |event, kind| Change {
        at: At::Clip(ClipPlace::Before(event)),
        kind,
    };
    let first = ChangeKind::Moved { track: 0, tick: 0 };
    assert_eq!(
        written.changes,
        [change(2, ChangeKind::OrderChanged), change(3, first)]
    );
}

#[test]
fn settling_places() {
    let mut made = hundred();
    let mut adding = made.add_after();
    adding
        .time_signature(0, Group::MIN, NonZeroU8::new(3).unwrap(), 4)
        .unwrap();
    adding.tempo(0, Group::MIN, beats(120), beats(1)).unwrap();
    adding.tempo(30, Group::MIN, beats(60), beats(1)).unwrap();
    adding.packet(27, packet(VOLUME)).unwrap();
    adding
        .time_signature(620, Group::MIN, NonZeroU8::new(4).unwrap(), 4)
        .unwrap();
    adding.tempo(700, group(1), beats(60), beats(1)).unwrap();
    adding.tempo(701, group(2), beats(60), beats(1)).unwrap();
    adding.done().unwrap();
    // 5 ticks at a second a quarter instead of half a second: 5 times 50,000,000 units, in parts of 100 ticks.
    let told = |moved: Vec<MovedBeat>| {
        moved
            .iter()
            .map(|one| (one.at, one.from, one.to, one.later))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        told(made.settle_places().unwrap()),
        [
            (ClipPlace::After(3), 30, 25, Some(250_000_000)),
            (ClipPlace::After(4), 620, 600, Some(0)),
            (ClipPlace::After(6), 701, 700, None),
        ]
    );
    assert_eq!(
        made.after
            .iter()
            .map(|event| event.tick().at)
            .collect::<Vec<_>>(),
        [0, 0, 25, 27, 600, 700, 700]
    );
    assert_eq!(made.settle_places().unwrap(), []);
    let _ = again("settled", &made);
    // The other way round, from a second a quarter to half a second, what comes after it is earlier by as much.
    let mut made = hundred();
    let mut adding = made.add_after();
    adding.tempo(0, Group::MIN, beats(60), beats(1)).unwrap();
    adding.tempo(30, Group::MIN, beats(120), beats(1)).unwrap();
    adding.done().unwrap();
    let moved = made.settle_places().unwrap();
    assert_eq!(
        format!("{moved:?}"),
        "[MovedBeat { at: After(1), from: 30, to: 25, later: -250000000 }]"
    );

    // 7/8 at 5 ticks a quarter: a bar is 17.5 ticks, so only every second bar begins on a tick.
    let mut made = Clip::new(NonZeroU16::new(5).unwrap());
    let mut adding = made.add_after();
    adding
        .time_signature(0, Group::MIN, NonZeroU8::new(7).unwrap(), 8)
        .unwrap();
    adding
        .time_signature(69, Group::MIN, NonZeroU8::new(4).unwrap(), 4)
        .unwrap();
    adding.done().unwrap();
    assert_eq!(
        told(made.settle_places().unwrap()),
        [(ClipPlace::After(1), 69, 35, Some(0))]
    );
}

#[test]
fn a_tempo_with_a_wrong_address_shifts_nothing() {
    // For channel 1 and not for the whole group, so it does not count: before the first tempo that does, none is known.
    let wrong = [0xD000_0000, 100_000_000, 0, 0];
    let shift = |before: &[&[u32]]| {
        let before: Vec<u32> = before
            .iter()
            .flat_map(|words| [&dcs(0)[..], words].concat())
            .collect();
        let slower: &[u32] = &[0xD010_0000, 100_000_000, 0, 0];
        let bytes = file(&[
            &dcs(0),
            &quarter(100),
            &before,
            &dcs(0),
            START,
            &dcs(30),
            slower,
            &dcs(0),
            END,
        ]);
        let Content::Clip(mut made) = open(&bytes).content else {
            panic!()
        };
        let _ = made.settle();
        let moved = made.settle_places().unwrap();
        assert_eq!((moved.len(), moved[0].from, moved[0].to), (1, 30, 25));
        moved[0].later
    };
    // From half a second a quarter to a second, 5 ticks of 100.
    assert_eq!(shift(&[TEMPO]), Some(250_000_000));
    assert_eq!(shift(&[TEMPO, &wrong]), Some(250_000_000));
    assert_eq!((shift(&[]), shift(&[&wrong])), (None, None));
}

// ------------------------------------------------------------------------------------------ building

#[test]
fn a_new_note_and_what_waits_to_be_added() {
    let (group, channel, key) = (Group::MAX, Channel::MAX, U7::new(61).unwrap());
    let note = NewClipNote::new(12, 34, group, channel, key, 56);
    assert_eq!(
        (
            note.start,
            note.length,
            note.group,
            note.channel,
            note.key,
            note.velocity
        ),
        (12, 34, group, channel, key, 56)
    );
    let released = note.with_release(78);
    assert_eq!(
        (
            note.release,
            released.release,
            released.with_release(0).release
        ),
        (None, Some(78), Some(0))
    );
    assert_eq!((released.start, released.velocity), (12, 56));

    let mut made = Clip::new(NonZeroU16::new(480).unwrap());
    let mut adding = made.add_before();
    assert_eq!(
        format!("{adding:?}"),
        "AddingToClip(before the start, 0 pending)"
    );
    adding.packet(0, packet(VOLUME)).unwrap();
    assert_eq!(
        format!("{adding:?}"),
        "AddingToClip(before the start, 1 pending)"
    );
    adding.done().unwrap();
    let mut adding = made.add_after();
    // Its beginning and its end.
    adding.note(&released).unwrap();
    assert_eq!(
        format!("{adding:?}"),
        "AddingToClip(after the start, 2 pending)"
    );
}

#[test]
fn wrong_values_are_refused_when_set() {
    let mut made = Clip::new(NonZeroU16::new(480).unwrap());
    made.set_start(10).unwrap();
    assert_eq!(
        made.add_after().packet(9, packet(VOLUME)),
        Err(BuildError::WrongSideOfStart)
    );
    assert_eq!(
        made.add_before().packet(11, packet(VOLUME)),
        Err(BuildError::WrongSideOfStart)
    );
    assert_eq!(
        made.add_before().packet(1, packet(TEMPO)),
        Err(BuildError::StartOnly)
    );
    let mut late = plain(1);
    late.start = Tick::MAX;
    assert_eq!(made.add_after().note(&late), Err(BuildError::TimeTooLarge));
    assert_eq!(
        made.add_after()
            .time_signature(10, Group::MIN, NonZeroU8::MIN, 6),
        Err(BuildError::Impossible)
    );
    // 6,000,000,000 units of 10 ns do not fit into 32 bits.
    assert_eq!(
        made.add_after()
            .tempo(10, Group::MIN, beats(1), beats(1))
            .err(),
        Some(BuildError::Impossible)
    );
    for words in [
        &dcs(1)[..],
        NOOP,
        &quarter(1),
        START,
        END,
        &[0x3016_7D01, 0],
        &[0xD010_0000, 0, 0, 0],
        &[0x3007_0000, 0],
    ] {
        assert_eq!(
            ClipMessage::new(&[packet(words)]).err(),
            Some(BuildError::Impossible),
            "{words:08X?}"
        );
    }
    assert_eq!(ClipMessage::new(&[]).err(), Some(BuildError::Impossible));
    assert_eq!(
        ClipMessage::sysex7(Group::MIN, &[0x7D, 0x80]).err(),
        Some(BuildError::Impossible)
    );
    assert_eq!(
        ClipMessage::sysex7(Group::MIN, &unhex("7E 7F 0D 34 02 01")).err(),
        Some(BuildError::Impossible)
    );
    let long = "x".repeat(385);
    assert_eq!(
        ClipMessage::text(Group::MIN, Address::Group, FlexText::Lyrics, &long).err(),
        Some(BuildError::TooLong)
    );
    let mut adding = made.add_after();
    adding.packet(20, packet(VOLUME)).unwrap();
    adding.done().unwrap();
    assert_eq!(made.end, sure(20));
    assert_eq!(made.set_end(19), Err(BuildError::EndBeforeLastEvent));
    assert_eq!(made.set_start(21), Err(BuildError::WrongSideOfStart));
}

#[test]
fn notes_stand_in_their_order() {
    let mut made = Clip::new(NonZeroU16::new(480).unwrap());
    let mut adding = made.add_after();
    adding.note(&plain(10)).unwrap();
    let mut short = plain(0).with_release(1);
    short.start = 10;
    adding.note(&short).unwrap();
    adding.packet(5, packet(VOLUME)).unwrap();
    adding.done().unwrap();
    let mut adding = made.add_after();
    adding.packet(5, packet(ON)).unwrap();
    adding.packet(6, packet(OFF)).unwrap();
    adding.done().unwrap();
    let soft: &[u32] = &[0x4080_3C00, 0x0001_0000];
    let wanted = [
        (0, ON),
        (5, VOLUME),
        (5, ON),
        (6, OFF),
        (10, OFF),
        (10, ON),
        (10, soft),
    ];
    assert_eq!(
        told(&made.after),
        wanted.map(|(tick, words)| (tick, words.to_vec()))
    );
    let _ = again("notes", &made);
}

#[test]
fn a_new_note_changes_no_other() {
    let note = |start, length| {
        let mut note = plain(length);
        note.start = start;
        note
    };
    let made = |notes: &[NewClipNote]| {
        let mut made = Clip::new(NonZeroU16::new(480).unwrap());
        let mut adding = made.add_after();
        for note in notes {
            adding.note(note).unwrap();
        }
        adding.done().map(|()| made)
    };
    let refused = |made: &mut Clip, add: &dyn Fn(&mut Clip) -> Result<(), BuildError>| {
        let before = made.try_clone().unwrap();
        assert_eq!(add(made), Err(BuildError::NotesWouldChange));
        assert_eq!(*made, before);
    };
    let add = |new: NewClipNote| {
        move |made: &mut Clip| {
            let mut adding = made.add_after();
            adding.note(&new).unwrap();
            adding.done()
        }
    };
    // From 10 to 20. The first beginning gets the first end, so a note inside it would end it, and one around it would end first.
    let mut old = made(&[note(10, 10)]).unwrap();
    refused(&mut old, &add(note(12, 3)));
    refused(&mut old, &add(note(5, 30)));
    // Two new ones do the same to each other.
    assert_eq!(
        made(&[note(10, 10), note(12, 3)]).err(),
        Some(BuildError::NotesWouldChange)
    );
    // Of two that overlap otherwise each keeps its end, and so do another key and a note that begins where the other ends.
    let mut other = note(12, 3);
    other.key = U7::new(61).unwrap();
    for new in [note(15, 10), note(20, 5), note(0, 10), other] {
        let mut made = old.try_clone().unwrap();
        add(new)(&mut made).unwrap();
        let _ = again("one note more", &made);
    }
    // A note without an end would get that of the new one.
    let mut open = with_events(&[], &[(20, ON)]);
    refused(&mut open, &add(note(30, 5)));
    // Before the start too.
    let mut settings = with_events(&[(0, ON), (9, OFF)], &[]);
    refused(&mut settings, &|made| {
        let mut adding = made.add_before();
        adding.note(&note(2, 3)).unwrap();
        adding.done()
    });
    // Who adds the messages by themselves says so what ends what.
    let mut adding = old.add_after();
    adding.packet(12, packet(ON)).unwrap();
    adding.packet(15, packet(OFF)).unwrap();
    assert_eq!(adding.done(), Ok(()));
}

#[test]
fn differences() {
    let bytes = music(&[&dcs(5), VOLUME]);
    let reading = open(&bytes);
    let one = clip(&reading);
    let copy = one.try_clone().unwrap();
    assert_eq!(&copy, one);
    let change = |change: fn(&mut Clip)| {
        let mut other = one.try_clone().unwrap();
        change(&mut other);
        assert_eq!(
            one.same_content(&other).err(),
            other.same_content(one).err()
        );
        one.same_content(&other).err()
    };
    assert_eq!(
        change(|clip| clip.ticks_per_quarter = None),
        Some(Difference::Division)
    );
    assert_eq!(
        change(|clip| clip.after.truncate(2)),
        Some(Difference::Clip(ClipPlace::After(2)))
    );
    assert_eq!(
        change(|clip| clip.start = None),
        Some(Difference::Clip(ClipPlace::Start))
    );
    assert_eq!(
        change(|clip| clip.end = Some(Tick {
            at: 6,
            certain: true
        })),
        Some(Difference::Clip(ClipPlace::End))
    );
    assert_eq!(change(|clip| clip.after[1].worsen(Level::Repaired)), None);
}

#[test]
fn sizes() {
    // An event of a clip has 4 bytes at least, so the events take at most ten times the size of the file.
    assert!(std::mem::size_of::<ClipEvent>() <= 40);
    assert!(std::mem::size_of::<What>() <= 40);
}

// ------------------------------------------------------------------------------------------ by chance

const SEED: u64 = 20_261_226;

fn pick<T: Copy>(rng: &mut Rng, from: &[T]) -> T {
    from[rng.below(from.len())]
}

/// A message without regard to time: none that ends or begins a note, no tempo and no meter.
fn random_message(rng: &mut Rng) -> ClipMessage {
    let group = Group::low_bits(rng.next() as u8);
    let head = u32::from(group.get()) << 24;
    let any = rng.next() as u32;
    let bytes = (0..rng.below(60))
        .map(|_| rng.next() as u8)
        .collect::<Vec<_>>();
    let one = |words: &[u32]| ClipMessage::new(&[packet(words)]).unwrap();
    match rng.below(11) {
        // Each group has one protocol only: those below 8 that of MIDI 2.0.
        0 => one(&[0x28B0_0700 | head | any & 0x7F]),
        1 => one(&[0x40E0_0000 | head & 0x0700_0000, any]),
        2 => one(&[0x40C0_0001 | head & 0x0700_0000, any & 0x7F00_7F7F]),
        3 => one(&[0x10F8_0000 | head]),
        4 => one(&[0x0010_0000 | any & 0xFFFF]),
        5 => one(&[pick(rng, &[0x6000_0000, 0x7000_0000]) | any & 0x0FFF_FFFF]),
        6 => one(&[
            pick(rng, &[0xB000_0000, 0xC000_0000]) | any & 0x0FFF_FFFF,
            any,
            !any,
        ]),
        7 => {
            let data = bytes.iter().map(|byte| byte & 0x7F);
            ClipMessage::sysex7(group, &[0x7D].into_iter().chain(data).collect::<Vec<_>>()).unwrap()
        }
        8 => ClipMessage::sysex8(group, any as u8, &[&[0x00, 0x7D][..], &bytes].concat()).unwrap(),
        9 => {
            let text = (0..rng.below(40))
                .map(|_| pick(rng, &['a', ' ', 'ő', '月', '𝄞']))
                .collect::<String>();
            let kind = pick(
                rng,
                &[
                    FlexText::Lyrics,
                    FlexText::ClipName,
                    FlexText::Ruby,
                    FlexText::PianoDescription,
                ],
            );
            let address = if rng.below(2) == 0 {
                Address::Group
            } else {
                Address::Channel(Channel::low_bits(any as u8))
            };
            ClipMessage::text(group, address, kind, &text).unwrap()
        }
        _ => {
            let set = U4::low_bits(any as u8);
            let set = MixedSet {
                group,
                set,
                manufacturer: Manufacturer16::One(U7::MAX),
                device: 1,
                sub1: 2,
                sub2: 3,
            };
            ClipMessage::new(&set.cut(&bytes).unwrap().collect::<Vec<_>>()).unwrap()
        }
    }
}

fn random_clip(rng: &mut Rng) -> Clip {
    let quarter = pick(rng, &[1, 24, 96, 100, 480, 65_535]);
    let mut made = Clip::new(NonZeroU16::new(quarter).unwrap());
    let start = pick(rng, &[0, 0, 7, 480, 2_000_000]);
    made.set_start(start).unwrap();
    for _ in 0..rng.below(3) {
        made.add_profile(
            Group::low_bits(rng.next() as u8),
            U7::low_bits(rng.next() as u8),
            [U7::MAX; 5],
            U14::MIN,
        )
        .unwrap();
    }
    let mut adding = made.add_before();
    for _ in 0..rng.below(5) {
        let group = Group::low_bits(rng.next() as u8 & 3);
        match rng.below(4) {
            0 => drop(
                adding
                    .tempo(0, group, beats(2 + rng.below(300) as u32), beats(1))
                    .unwrap(),
            ),
            1 => {
                adding
                    .tempo(0, group, beats(2 + rng.below(300) as u32), beats(1))
                    .unwrap();
                adding
                    .time_signature(
                        0,
                        group,
                        NonZeroU8::new(1 + rng.next() as u8 % 12).unwrap(),
                        8,
                    )
                    .unwrap();
            }
            _ => adding
                .message(rng.next() % (start + 1), random_message(rng))
                .unwrap(),
        }
    }
    adding.done().unwrap();
    let length = pick(rng, &[1, 50, 5_000, 5_000_000]);
    for _ in 0..1 + rng.below(2) {
        // Whole notes may not overlap on one key; single starts and ends may.
        let as_notes = rng.below(2) == 0;
        let before = made.try_clone().unwrap();
        let mut adding = made.add_after();
        for _ in 0..rng.below(25) {
            let tick = start + rng.next() % length;
            let group = Group::low_bits(rng.next() as u8 & 3);
            match rng.below(8) {
                0 => drop(
                    adding
                        .tempo(tick, group, beats(2 + rng.below(300) as u32), beats(1))
                        .unwrap(),
                ),
                1 => adding
                    .time_signature(
                        tick,
                        group,
                        NonZeroU8::new(1 + rng.next() as u8 % 12).unwrap(),
                        pick(rng, &[2, 4, 8, 32]),
                    )
                    .unwrap(),
                2 | 3 => {
                    let key = U7::low_bits(60 | rng.next() as u8 & 3);
                    let release = if rng.below(2) == 0 {
                        None
                    } else {
                        Some(rng.next() as u16)
                    };
                    let (length, velocity) = (rng.next() % length, rng.next() as u16);
                    let mut note =
                        NewClipNote::new(tick, length, group, Channel::MIN, key, velocity);
                    note.release = release;
                    if as_notes {
                        adding.note(&note).unwrap();
                        continue;
                    }
                    let voice = |kind| {
                        Voice2 {
                            group,
                            channel: Channel::MIN,
                            kind,
                        }
                        .packet()
                    };
                    adding
                        .packet(
                            tick,
                            voice(Voice2Kind::NoteOn {
                                key,
                                velocity,
                                attribute: Attribute::None,
                            }),
                        )
                        .unwrap();
                    let release = release.unwrap_or(0x8000);
                    adding
                        .packet(
                            tick + length,
                            voice(Voice2Kind::NoteOff {
                                key,
                                velocity: release,
                                attribute: Attribute::None,
                            }),
                        )
                        .unwrap();
                }
                _ => adding.message(tick, random_message(rng)).unwrap(),
            }
        }
        if let Err(error) = adding.done() {
            assert!(as_notes && error == BuildError::NotesWouldChange, "{error}");
            assert_eq!(made, before);
        }
    }
    if rng.below(2) == 0 {
        made.set_end(made.end.unwrap().at + rng.next() % 3_000_000)
            .unwrap();
    }
    made
}

#[test]
fn random_clips_there_and_back() {
    let mut rng = Rng(SEED);
    let mut long = 0;
    for index in 0..4000 {
        let mut made = random_clip(&mut rng);
        made.settle_places().unwrap();
        let written = again(&format!("clip {index}"), &made);
        let overridden = |change: &Change| {
            matches!(
                change.kind,
                ChangeKind::LeftOut(LeftOut::Overridden) | ChangeKind::OrderChanged
            )
        };
        assert!(
            written.changes.iter().all(overridden),
            "{index}: {:?}",
            written.changes
        );
        long += usize::from(events(&made).any(|event| event.message.packets().len() > 1));
    }
    assert!(long > 2000, "{long}");
}

/// Reads whatever it is, settles it as a careless user would, and writes it.
fn anything(name: &str, bytes: &[u8]) -> bool {
    let mut read = match open(bytes).content {
        Content::Clip(clip) => clip,
        _ => panic!("{name}: not a clip"),
    };
    let _ = read.settle();
    read.take_in_after_end().unwrap();
    read.leave_out_damaged().unwrap();
    read.settle_places().unwrap();
    read.ticks_per_quarter = read.ticks_per_quarter.or(NonZeroU16::new(480));
    read.settle_places().unwrap();
    // A meter before the start needs a tempo.
    for number in 0..16 {
        let stated = |status: u32| {
            let head = 0xD010_0000 | u32::from(number) << 24 | status;
            // A message to the whole group may have any channel.
            read.before
                .iter()
                .any(|event| event.message.first().words()[0] & !0x000F_0000 == head)
        };
        if stated(1) && !stated(0) {
            let mut adding = read.add_before();
            adding
                .tempo(0, group(number), beats(120), beats(1))
                .unwrap();
            adding.done().unwrap();
        }
    }
    let Err(WriteError::Refused(list)) = read.write() else {
        let _ = again(name, &read);
        return true;
    };
    let is_open = |why| matches!(why, Why::NoteWithoutEnd | Why::BothProtocols(_));
    assert!(
        list.iter().all(|refusal| is_open(refusal.why)),
        "{name}: {list:?}: {}",
        hex(bytes)
    );
    false
}

#[test]
fn damage_by_chance() {
    let mut rng = Rng(SEED + 1);
    let mut written = 0;
    for index in 0..20_000 {
        let mut made = random_clip(&mut rng);
        made.settle_places().unwrap();
        let mut bytes = made.write().unwrap().bytes;
        for _ in 0..1 + rng.below(4) {
            let at = 8 + rng.below(bytes.len() - 8);
            // Whole words too, so that packets come in another order.
            let word = 8 + (at - 8) / 4 * 4;
            let end = (word + 4 * rng.below(6)).min(bytes.len());
            match rng.below(7) {
                0 => bytes[at] = rng.next() as u8,
                1 => bytes[at] ^= 1 << rng.below(8),
                2 => drop(bytes.remove(at)),
                3 => bytes.insert(at, rng.next() as u8),
                4 => drop(bytes.drain(word..end)),
                5 => {
                    let copy = bytes[word..end].to_vec();
                    let to = 8 + rng.below((bytes.len() - 8) / 4 + 1) * 4;
                    let to = to.min(bytes.len());
                    bytes.splice(to..to, copy);
                }
                _ => bytes.truncate(at),
            }
            if bytes.len() <= 9 {
                break;
            }
        }
        written += usize::from(anything(&format!("damage {index}"), &bytes));
    }
    assert!(written > 10_000, "{written}");
}

#[test]
fn bytes_by_chance() {
    let mut rng = Rng(SEED + 2);
    // Words that mean something, so that all states are met.
    let known = [
        0x0040_0000,
        0x0040_0005,
        0x0030_01E0,
        0,
        0xF020_0000,
        0xF021_0000,
        0xD010_0000,
        0xD010_0001,
        0x3016_7E00,
        0x3026_0D22,
        0x3031_0100,
        0x3006_7E00,
        0x0D22_0000,
        0x0D34_0000,
        0x5014_0100,
        0x5024_0100,
        0x5031_0100,
        0x5080_0020,
        0x5090_0000,
        0x0001_0001,
        0x0002_0001,
        0xD050_0102,
        0xD090_0102,
        0xD0D0_0102,
        0xF403_4142,
        0xFC03_4344,
        0x4090_3C00,
        0x4080_3C00,
        0x20B0_7B00,
        0x10F8_0000,
    ];
    for index in 0..20_000 {
        let mut bytes = b"SMF2CLIP".to_vec();
        for _ in 0..rng.below(60) {
            let word = if rng.below(5) == 0 {
                rng.next() as u32
            } else {
                pick(&mut rng, &known)
            };
            bytes.extend(word.to_be_bytes());
        }
        bytes.truncate(
            bytes.len()
                - if rng.below(4) == 0 {
                    rng.below(4).min(bytes.len() - 8)
                } else {
                    0
                },
        );
        anything(&format!("words {index}"), &bytes);
        let noise = (0..rng.below(200)).map(|_| rng.next() as u8);
        anything(
            &format!("noise {index}"),
            &b"SMF2CLIP".iter().copied().chain(noise).collect::<Vec<_>>(),
        );
    }
}

/// Damage at every byte of a clip: what is told is Uncertain, or it is a finding of its own, or the file is a sound one with
/// another content.
#[test]
fn every_byte_changed() {
    let bytes = file(&[
        PROFILE,
        &dcs(0),
        &quarter(480),
        TEMPO,
        METER,
        &dcs(0),
        VOLUME,
        &dcs(10),
        START,
        TEMPO,
        &dcs(0),
        &[0x3016_7D01, 0x0203_0405],
        &[0x3031_0600, 0],
        &dcs(0),
        ON,
        &dcs(480),
        OFF,
        &dcs(0),
        END,
    ]);
    for at in 8..bytes.len() {
        for value in 0..=255 {
            let mut changed = bytes.clone();
            changed[at] = value;
            anything(&format!("byte {at} as {value:02X}"), &changed);
        }
        let mut shorter = bytes.clone();
        shorter.remove(at);
        expect_damage(&shorter, ClipFault::SizeOdd);
        for added in [0x00, 0x40, 0xF0] {
            let mut longer = bytes.clone();
            longer.insert(at, added);
            if added == 0 && at >= bytes.len() - 14 {
                // The zeros at the end of End of Clip: the same file as with a zero behind it.
                expect(
                    &longer,
                    &[fault(ClipFault::AfterEndOfClip, Level::Repaired)],
                );
            } else {
                expect_damage(&longer, ClipFault::SizeOdd);
            }
        }
    }
}

// ------------------------------------------------------------------------------------------ time and real files

/// The processor time of this thread where the system tells it, so that a busy machine does not count.
fn now() -> Duration {
    static BEGIN: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").ok();
    let nanos = own.and_then(|text| text.split(' ').next()?.parse().ok());
    nanos.map_or_else(|| BEGIN.elapsed(), Duration::from_nanos)
}

fn quickest(bytes: &[u8]) -> Duration {
    let once = || {
        let start = now();
        let reading = black_box(read::read(black_box(bytes), &ReadOptions::new(u32::MAX)));
        let time = now().saturating_sub(start);
        drop(reading);
        time
    };
    (0..5).map(|_| once()).min().unwrap()
}

#[test]
fn the_time_grows_with_the_size() {
    // A set of streams that are all open, so that the table of open messages is as large as it can be.
    let mut streams = Vec::new();
    for stream in 0..0x1000_u32 {
        streams.push(vec![
            0x5016_0000 | (stream >> 8) << 24 | (stream & 0xFF) << 8,
            0,
            0,
            0,
        ]);
    }
    let streams = streams.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let patterns: [(&str, Vec<&[u32]>); 9] = [
        ("NOOP", vec![NOOP]),
        ("notes", vec![&[0x0040_0001], &[0x2090_3C40]]),
        ("starts of clip", vec![START]),
        ("ends of clip", vec![END]),
        ("ticks", vec![&[0x0030_0001]]),
        ("one endless message", vec![&[0x3020_0000, 0]]),
        ("beginnings", vec![&[0x3010_0000, 0], &[0x3012_7E00, 0]]),
        ("tempos", vec![TEMPO, METER]),
        ("streams", streams),
    ];
    for (name, pattern) in patterns {
        let made = |size: usize| {
            let words = pattern
                .iter()
                .flat_map(|packet| packet.iter())
                .cycle()
                .take(size / 4);
            b"SMF2CLIP"
                .iter()
                .copied()
                .chain(words.flat_map(|word| word.to_be_bytes()))
                .collect::<Vec<_>>()
        };
        let (small, large) = (made(1 << 20), made(4 << 20));
        let (first, second) = (quickest(&small), quickest(&large));
        // A time that grows with the square would take sixteen times as long.
        assert!(
            second <= first * 10 + Duration::from_millis(20),
            "{name}: {first:?}, then {second:?}"
        );
    }
}

/// The reference files of the Piano Profile (M2-126-RF). They may not be passed on, so they are read only where they are
/// there. All seven are Standard MIDI Files, none is a clip: section 11 of `piano-profile.md`.
#[test]
fn reference_files_of_the_piano_profile() {
    let mut folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("local-data/midi-standard/unpacked/reference");
    if let Some(given) = std::env::var_os("MIDI_FORMAT_REFERENCE") {
        folder = given.into();
        assert!(
            folder.is_dir(),
            "MIDI_FORMAT_REFERENCE names no folder: {}",
            folder.display()
        );
    }
    let Ok(entries) = std::fs::read_dir(&folder) else {
        eprintln!("skipped: {} is not there", folder.display());
        return;
    };
    let mut files = 0;
    for path in entries.map(|entry| entry.unwrap().path()) {
        let bytes = std::fs::read(&path).unwrap();
        let reading = common::open(&bytes, Habits::NONE);
        let smf = common::smf(&reading);
        files += 1;
        println!(
            "{}: {:?}",
            path.file_name().unwrap().display(),
            findings(&reading)
        );
        assert_eq!(
            (common::format_number(smf.format), smf.tracks.len()),
            (0, 1)
        );
        assert_eq!(common::division_bytes(smf.division), [1, 0xE0]);
        let misplaced = path.to_string_lossy().contains("Brahms");
        assert_eq!(
            reading.report.worst(),
            if misplaced {
                Level::Repaired
            } else {
                Level::Exact
            },
            "{}",
            path.display()
        );
    }
    assert_eq!(files, 7);
}

/// Clips that another author made with another program, sound ones and faulty ones (the collection "test-midi-files").
#[test]
fn clips_of_another_author() {
    let mut folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("local-data/test-midi-files");
    if let Some(given) = std::env::var_os("TEST_MIDI_FILES") {
        folder = given.into();
        assert!(
            folder.join("midi2").is_dir(),
            "TEST_MIDI_FILES names a folder without a folder midi2: {}",
            folder.display()
        );
    }
    let Ok(entries) = std::fs::read_dir(folder.join("midi2")) else {
        eprintln!("skipped: {} is not there", folder.display());
        return;
    };
    let mut files = 0;
    for path in entries
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|end| end == "midi2"))
    {
        files += 1;
        let name = path
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .trim_start_matches("test-")
            .to_owned();
        let bytes = std::fs::read(&path).unwrap();
        if matches!(&name[..], "empty-file" | "not-a-midi-file") {
            assert!(
                read::read(&bytes, &ReadOptions::new(u32::MAX)).is_err(),
                "{name}"
            );
            continue;
        }
        let reading = open(&bytes);
        let is_faulty =
            name.starts_with("out-of-order") || matches!(&name[..], "empty" | "no-header");
        assert_eq!(
            reading.report.worst() >= Level::Uncertain,
            is_faulty,
            "{name}: {:?}",
            findings(&reading)
        );
        let written = clip(&reading).write();
        // Its last text is no UTF-8: the halves of a letter in UTF-16, each written alone.
        if is_faulty || name == "text-message" {
            assert!(written.is_err(), "{name}");
            continue;
        }
        let again = open(&written.unwrap().bytes);
        // Its message of System Exclusive with 8 bits has 13 bytes behind the stream id in each part, but says 13 with it.
        let is_miscounted = name == "data";
        assert_eq!(
            has(&reading, FindingKind::Clip(ClipFault::ReservedBits)),
            is_miscounted,
            "{name}"
        );
        let same = if is_miscounted {
            Err(Difference::Clip(ClipPlace::After(1)))
        } else {
            Ok(())
        };
        assert_eq!(clip(&reading).same_content(clip(&again)), same, "{name}");
    }
    assert_eq!(files, 19);
}

#[test]
fn adding_tempo_after_settle_places_wins_at_front() {
    let mut clip = Clip::new(NonZeroU16::new(480).unwrap());
    let tempo_at = |clip: &Clip, tick: u64| {
        let written = clip.write().unwrap();
        let read = open(&written.bytes);
        let c = self::clip(&read);
        c.after
            .iter()
            .filter(|e| e.tick().at == tick)
            .filter_map(|e| match e.message.message() {
                midi_format::message::packet::PacketMessage::Flex(f) => match f.kind {
                    midi_format::message::packet::FlexKind::Tempo(Some(t)) => Some(t.get()),
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    {
        let mut add = clip.add_after();
        add.note(&NewClipNote::new(
            0,
            480,
            Group::MIN,
            Channel::MIN,
            U7::new(60).unwrap(),
            0x8000,
        ))
        .unwrap();
        add.tempo_bpm(5, Group::MIN, 120).unwrap();
        add.done().unwrap();
    }
    let moved = clip.settle_places().unwrap();
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].to, 0);
    // Now add tempo 90 at tick 0; it must land after the moved tempo 120 so 90 wins.
    {
        let mut add = clip.add_after();
        add.tempo_bpm(0, Group::MIN, 90).unwrap();
        add.done().unwrap();
    }
    // 90 BPM = 66,666,667 units of 10 ns.
    assert_eq!(tempo_at(&clip, 0), [66_666_667]);
}

#[test]
fn noop_order_profile_split_and_mds_size_checks() {
    // NOOP followed directly by DCTPQ (no DCS): both ClockstampMissing and Order must be reported.
    let noop: &[u32] = &[0x0000_0000];
    let bytes = file(&[noop, &quarter(480), &dcs(0), START, &dcs(0), END]);
    let _ = expect(
        &bytes,
        &[
            fault(ClipFault::ClockstampMissing, Level::Repaired),
            fault(ClipFault::Order, Level::Repaired),
            (FindingKind::NoTempo, Level::Exact),
        ],
    );

    // NOOP before Set Profile On reports Order.
    let prof_start: &[u32] = &[0x3016_7E7F, 0x0D22_0201];
    let prof_end: &[u32] = &[0x3036_0203, 0x0405_0607];
    let bytes = file(&[noop, prof_start, prof_end, &dcs(0), &quarter(480), &dcs(0), START, &dcs(0), END]);
    let reading = open(&bytes);
    assert!(reading.report.faults().any(|f| f.kind == FindingKind::Clip(ClipFault::Order)));

    // Multi-packet Set Profile On split across Start of Clip reports ClockstampInside.
    let bytes = file(&[&dcs(0), &quarter(480), &dcs(0), prof_start, &dcs(0), START, prof_end, &dcs(0), END]);
    let reading = open(&bytes);
    assert!(reading.report.faults().any(|f| f.kind == FindingKind::Clip(ClipFault::ClockstampInside)));

    // MDS header declaring 17 valid bytes (17 & 15 == 1, impossible: header holds 14 bytes, payload holds 1..=14 bytes -> mod 16 must be 0 or >= 3).
    let bad_mds_hdr: &[u32] = &[0x5080_0011, 0, 0, 0];
    let bad_mds_pay: &[u32] = &[0x5090_0000, 0, 0, 0];
    assert!(ClipMessage::new(&[packet(bad_mds_hdr), packet(bad_mds_pay)]).is_err());
    let bytes = music(&[&dcs(0), bad_mds_hdr, &dcs(0), bad_mds_pay]);
    let reading = open(&bytes);
    assert!(refusals(clip(&reading)).iter().any(|(_, why)| *why == Why::PartsBroken));
}
