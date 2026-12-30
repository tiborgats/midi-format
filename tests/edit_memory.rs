//! Too little memory in an edit, in `write` and in `Adding`: always the memory error, and the file is as it was.
//!
//! Each job runs again and again; the first request for memory fails in the first round, the second in the second, until a
//! round ends before one has failed. In half of the rounds all later requests fail too.
#![cfg(feature = "alloc")]
#![allow(
    clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    num::NonZeroU16,
};

use midi_format::{
    mem::OutOfMemory,
    message::ChannelMessage,
    music::ChannelState,
    report::Level,
    smf::{
        Chunk, Division, Event, Format, KeySignature, Meta, Smf, Tempo, TextKind, Tick, Track, What,
        build::{BuildError, NewEnd, NewNote},
        edit::{AtEdge, EditError, Edges, Inexact, OpenEnd},
        write::{EventPlace, WriteError, WriteOptions},
    },
    value::{Channel, U7},
};

thread_local! {
    /// How many requests are granted before one fails; `None` if all are.
    static GRANTED: Cell<Option<usize>> = const { Cell::new(None) };
    static LATER_TOO: Cell<bool> = const { Cell::new(false) };
    static HAS_FAILED: Cell<bool> = const { Cell::new(false) };
}

/// The system's allocator, which fails on demand, for each thread apart.
struct Failing;

#[global_allocator]
static ALLOCATOR: Failing = Failing;

impl Failing {
    fn refuses() -> bool {
        let Some(granted) = GRANTED.get() else { return false };
        if granted > 0 {
            GRANTED.set(Some(granted - 1));
            return false;
        }
        if !LATER_TOO.get() {
            GRANTED.set(None);
        }
        HAS_FAILED.set(true);
        true
    }
}

// SAFETY: hands all calls on to the system's allocator, or gives a null pointer, which means that there is no memory.
unsafe impl GlobalAlloc for Failing {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller keeps the rules of this function, which are the same.
        if Self::refuses() { std::ptr::null_mut() } else { unsafe { System.alloc(layout) } }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: as above; every pointer came from the system's allocator.
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: as above.
        if Self::refuses() { std::ptr::null_mut() } else { unsafe { System.realloc(pointer, layout, size) } }
    }
}

/// How a job ended.
#[derive(Debug, PartialEq, Eq)]
enum End {
    Done,
    Refused,
    Memory,
}

trait Fault {
    fn end(&self) -> End;
}

impl Fault for EditError {
    fn end(&self) -> End {
        if *self == Self::Memory { End::Memory } else { End::Refused }
    }
}

impl Fault for BuildError {
    fn end(&self) -> End {
        if *self == Self::Memory { End::Memory } else { End::Refused }
    }
}

impl Fault for WriteError {
    fn end(&self) -> End {
        if matches!(self, Self::Memory) { End::Memory } else { End::Refused }
    }
}

impl Fault for OutOfMemory {
    fn end(&self) -> End {
        End::Memory
    }
}

fn end<T, E: Fault>(result: Result<T, E>) -> End {
    result.map_or_else(|error| error.end(), |_| End::Done)
}

/// Runs a job until nothing fails any more. Gives how it ended then, and after how many rounds.
fn run(name: &str, file: &Smf, job: impl Fn(&mut Smf) -> End) -> (End, usize) {
    let (mut wanted, mut now) = (file.try_clone().unwrap(), file.try_clone().unwrap());
    let undisturbed = job(&mut wanted);
    for round in 0.. {
        let mut ends = vec![];
        for later_too in [false, true] {
            HAS_FAILED.set(false);
            LATER_TOO.set(later_too);
            GRANTED.set(Some(round));
            let result = job(&mut now);
            GRANTED.set(None);
            if HAS_FAILED.get() {
                assert_eq!(result, End::Memory, "{name}, round {round}");
                assert_eq!(now, *file, "{name}, round {round}");
            } else {
                assert_eq!(result, undisturbed, "{name}");
                assert_eq!(now, wanted, "{name}");
                now = file.try_clone().unwrap();
            }
            ends.push(HAS_FAILED.get());
        }
        if ends == [false, false] {
            return (undisturbed, round);
        }
    }
    unreachable!()
}

fn sent(status: u8, first: u8, second: u8) -> What {
    What::Channel(ChannelMessage::from_parts(status, U7::new(first).unwrap(), U7::new(second).unwrap()).unwrap())
}

fn text(kind: TextKind, words: &str) -> What {
    What::Text(kind, words.as_bytes().to_vec())
}

fn smf(format: Format, tracks: Vec<Vec<(u64, What)>>) -> Smf {
    let event = |(at, what)| Event::new(Tick { at, certain: true }, 0..0, Level::Exact, what).unwrap();
    let track = |events: Vec<_>| {
        let mut track = Track::default();
        track.events = events.into_iter().map(event).collect();
        track
    };
    let mut smf = Smf::new(format, Division::Quarter(NonZeroU16::new(96).unwrap())).unwrap();
    smf.tracks = tracks.into_iter().map(track).collect();
    smf.chunks = vec![Chunk { name: *b"XFIH", bytes: vec![1, 2, 3], after_tracks: 1 }];
    smf.riff = Some(vec![Chunk { name: *b"LIST", bytes: b"INFO".to_vec(), after_tracks: 0 }]);
    smf
}

fn port(port: u8) -> What {
    What::Meta(Meta::Port(port))
}

fn prefix(channel: u8) -> What {
    What::Meta(Meta::ChannelPrefix(Channel::new(channel).unwrap()))
}

const END: What = What::Meta(Meta::EndOfTrack);

/// Something of everything: notes with ends of all kinds, open and overlapping ones, parts of messages, prefixes, repeats.
fn first_track() -> Vec<(u64, What)> {
    vec![
        (0, text(TextKind::Copyright, "c")), (0, text(TextKind::Name, "n")), (0, What::Meta(Meta::Tempo(Tempo::DEFAULT))),
        (0, What::Meta(Meta::KeySignature(KeySignature { sharps: 1, minor: false }))), (0, sent(0xC0, 5, 0)), (0, sent(0xB0, 7, 9)),
        (1, sent(0x90, 60, 1)), (2, sent(0x90, 60, 2)), (3, prefix(1)), (3, sent(0xB0, 7, 9)), (4, text(TextKind::Text, "t")),
        (4, sent(0x91, 62, 1)), (5, sent(0x80, 60, 3)), (6, What::SysEx(vec![1])), (7, What::Escape(vec![2, 0xF7])),
        (8, sent(0xB0, 123, 0)), (9, sent(0x81, 62, 0)), (9, sent(0x82, 64, 0)), (10, What::SysEx(vec![3])), (12, END),
    ]
}

fn second_track(last: What) -> Vec<(u64, What)> {
    vec![(2, sent(0x93, 60, 1)), (4, prefix(3)), (5, sent(0x83, 60, 0)), (5, text(TextKind::Marker, "m")), (8, last), (12, END)]
}

type Job = (&'static str, fn(&mut Smf) -> End);

/// Every edit, `write` and `Adding`, with arguments that make it do much.
const JOBS: &[Job] = &[
    ("try_clone", |smf| end(smf.try_clone())),
    ("Track::try_clone", |smf| end(smf.tracks[0].try_clone())),
    ("Chunk::try_clone", |smf| end(smf.chunks[0].try_clone())),
    ("write", |smf| end(smf.write(&WriteOptions::default()))),
    ("to_format_1", |smf| end(smf.to_format_1())),
    ("split_by_channel", |smf| end(smf.split_by_channel(0))),
    ("to_format_0", |smf| end(smf.to_format_0())),
    ("set_ticks_per_quarter", |smf| end(smf.set_ticks_per_quarter(NonZeroU16::new(50).unwrap(), Inexact::Round))),
    ("set_ticks_per_quarter, refused", |smf| end(smf.set_ticks_per_quarter(NonZeroU16::new(50).unwrap(), Inexact::Refuse))),
    ("passage", |smf| {
        let edges = Edges { start: AtEdge::Cut, end: AtEdge::LeaveOut };
        end(smf.passage(2, 9, edges))
    }),
    ("move_in_time", |smf| end(smf.move_in_time(None, 5))),
    ("move_in_time, one track", |smf| end(smf.move_in_time(Some(0), 5))),
    ("move_in_time, too far", |smf| end(smf.move_in_time(None, -5))),
    ("move_in_key", |smf| end(smf.move_in_key(None, 5, &[Channel::MAX]))),
    ("leave_out_loose_ends", |smf| end(smf.leave_out_loose_ends())),
    ("leave_out_repeats", |smf| end(smf.leave_out_repeats())),
    ("leave_out_empty_tracks", |smf| end(smf.leave_out_empty_tracks())),
    ("end_open_notes", |smf| end(smf.end_open_notes(OpenEnd::AtEndOfTrack))),
    ("end_open_notes, at the next start", |smf| end(smf.end_open_notes(OpenEnd::AtNextStart))),
    ("end_notes", |smf| end(smf.end_notes(&[NewEnd { start: EventPlace { track: 0, event: 7 }, tick: 11, release: None }]))),
    ("replace", |smf| end(smf.replace(EventPlace { track: 0, event: 10 }, What::Meta(Meta::Port(0))))),
    ("add_track", |smf| end(smf.add_track())),
    ("leave_out_damaged", |smf| end(smf.leave_out_damaged())),
    ("leave_out_unwritable", |smf| end(smf.leave_out_unwritable())),
    ("take_in_after_end", |smf| end(smf.take_in_after_end())),
    ("leave_out_after_end", |smf| end(smf.leave_out_after_end())),
    ("Adding, notes and events", |smf| end(add(smf, false))),
    ("Adding, behind all", |smf| end(add(smf, true))),
];

fn add(smf: &mut Smf, behind: bool) -> Result<(), BuildError> {
    let first = if behind { 20 } else { 1 };
    let mut adding = smf.at_track(0)?;
    for start in [first + 2, first] {
        adding.note(&NewNote { start, length: 2, channel: Channel::MIN, key: U7::MIN, velocity: U7::MAX, release: Some(U7::MIN) })?;
    }
    if !behind {
        adding.program(first, Channel::MIN, None, U7::MIN)?;
        adding.text(first, TextKind::Lyric, "[la]")?;
        adding.event(first, What::Meta(Meta::Port(0)))?;
    }
    adding.done().map(|_| ())
}

fn files() -> Vec<(&'static str, Smf)> {
    let mut with_more = smf(Format::Together, vec![first_track(), second_track(END)]);
    with_more.tracks[1].events.remove(4);
    let after = |what| Event::new(Tick { at: 13, certain: true }, 0..0, Level::Exact, what).unwrap();
    with_more.tracks[1].after_end = vec![after(text(TextKind::Text, "a")), after(sent(0xC3, 1, 0))];
    let last = with_more.tracks[1].events.len() - 1;
    with_more.tracks[1].events.insert(last, Event::new(
        Tick { at: 12, certain: true }, 0..0, Level::Exact, What::Damaged(midi_format::smf::DamageReason::MetaTooShort, vec![1]),
    ).unwrap());
    // A second name, and a status byte in the last part of a message, behind one that is open and before an escape.
    let unwritable = vec![
        (0, text(TextKind::Name, "n")), (0, text(TextKind::Name, "o")), (0, sent(0x90, 60, 1)), (1, What::SysEx(vec![1])),
        (2, What::SysEx(vec![2])), (3, What::Escape(vec![0x90, 0xF7])), (4, What::Escape(vec![0xF3])), (5, sent(0x80, 60, 0)), (5, END),
    ];
    let good = vec![
        (0, text(TextKind::Name, "n")), (0, sent(0x90, 60, 1)), (3, prefix(2)), (4, text(TextKind::Text, "t")), (5, sent(0x90, 60, 0)),
        (6, port(1)), (6, sent(0xC0, 1, 0)), (9, sent(0x91, 60, 1)), (9, sent(0xB1, 123, 0)), (9, END),
    ];
    // A stated code set, a ruby over two lyrics, and much that holds on a channel.
    let lyric = |bytes: &[u8]| What::Text(TextKind::Lyric, bytes.to_vec());
    let sung = vec![
        (0, lyric(b"{@JP}")), (0, sent(0xB0, 121, 0)), (0, sent(0xB0, 101, 0)), (0, sent(0xB0, 100, 0)), (0, sent(0xB0, 6, 2)),
        (0, sent(0xC0, 1, 0)), (0, sent(0xE0, 1, 2)), (1, sent(0xB0, 88, 1)), (1, sent(0x90, 60, 1)), (1, sent(0xA0, 60, 1)),
        (1, sent(0xB0, 99, 0)), (1, sent(0xB0, 98, 0)), (1, sent(0xB0, 96, 0)), (4, lyric(b"\x83\x5C[ru")), (5, lyric(b"by]b")),
        (12, sent(0x80, 60, 1)), (12, END),
    ];
    vec![
        ("lyrics and states", smf(Format::Together, vec![sung, vec![(6, sent(0xB0, 7, 1)), (6, lyric(b"\x83\x5C")), (12, END)]])),
        ("format 0", smf(Format::Single, vec![first_track()])),
        ("format 1", smf(Format::Together, vec![first_track(), second_track(port(0)), vec![(3, END)]])),
        ("format 2", smf(Format::Patterns, vec![first_track(), second_track(sent(0xB3, 1, 1))])),
        ("without a fault", smf(Format::Together, vec![good, vec![(4, sent(0x95, 60, 1)), (5, sent(0x85, 60, 1)), (9, END)]])),
        ("to be settled", with_more),
        ("not to be written", smf(Format::Together, vec![vec![(0, END)], unwritable])),
    ]
}

#[test]
fn the_memory_error_and_the_file_as_it_was() {
    let mut done = vec![];
    for (kind, file) in files() {
        for (name, job) in JOBS {
            let (end, _) = run(&format!("{name}, {kind}"), &file, job);
            if end == End::Done {
                done.push(*name);
            }
        }
        // A file behind itself, and behind one of another division, so that all times are rounded.
        let next = file.try_clone().unwrap();
        let mut other = file.try_clone().unwrap();
        other.division = Division::Quarter(NonZeroU16::new(50).unwrap());
        for next in [next, other] {
            if run(&format!("append, {kind}"), &file, |smf| end(smf.append(&next, Inexact::Round))).0 == End::Done {
                done.push("append");
            }
        }
    }
    // Each job came to its end with some file, but those that are to be refused.
    for (name, _) in JOBS.iter().chain(&[("append", (|_| End::Done) as fn(&mut Smf) -> End)]) {
        let is_refused = name.ends_with("refused") || name.ends_with("too far");
        assert_eq!(done.contains(name), !is_refused, "{name}");
    }
}

#[test]
fn a_channel_state_stays_as_it_was() {
    let control = |controller, value| ChannelMessage::from_parts(0xB0, U7::new(controller).unwrap(), U7::new(value).unwrap()).unwrap();
    let mut state = ChannelState::new();
    // A value of registered parameter 0, then parameter 128: its high byte is new, so its first value needs memory.
    for (controller, value) in [(101, 0), (100, 0), (6, 1), (38, 2), (101, 1), (100, 0)] {
        state.apply(control(controller, value)).unwrap();
    }
    let before = state.try_clone().unwrap();
    for controller in [6, 38] {
        for later_too in [false, true] {
            HAS_FAILED.set(false);
            LATER_TOO.set(later_too);
            GRANTED.set(Some(0));
            let result = state.apply(control(controller, 99));
            GRANTED.set(None);
            assert!(HAS_FAILED.get());
            assert_eq!((result, &state), (Err(OutOfMemory), &before), "controller {controller}");
        }
        let mut again = before.try_clone().unwrap();
        assert_eq!(again.apply(control(controller, 99)), Ok(None));
        assert_eq!(again.controller(U7::new(controller).unwrap()), U7::new(99));
        assert_ne!(again, before);
    }
}
