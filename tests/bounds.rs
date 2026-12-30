//! The borders of what a file can hold, and files made to take long.
// What is counted in bytes of memory is counted for 64 bits only.
#![cfg(feature = "alloc")]
#![cfg_attr(not(target_pointer_width = "64"), allow(dead_code, unused_imports))]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod survey;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
    path::PathBuf,
    time::{Duration, Instant},
};

use common::{all_events, certain, check_refusal, content, every_habit, note_and_end, noticed, open, smf, try_read};
use midi_format::{
    bytes::{Cursor, Number, NumberFault},
    habit::Habits,
    message::{ChannelKind, ChannelMessage},
    music::{ChannelState, Music, NoMusic},
    read::{Content, ReadOptions, Reading, Refused, RefusedKind, read},
    report::Level,
    smf::{Division, Format, Smf},
    value::{Channel, U7},
};
use survey::files::{self, EOT, NOTE, cat, chunk, head, one, raw};

const MEGABYTE: usize = 1 << 20;

// Places near 2^32.

#[test]
fn a_cursor_near_the_largest_place() {
    const LAST: u32 = u32::MAX;
    let mut cursor = Cursor::new(&[0x81, 0x00, 1, 2, 3, 4, 5, 6, 7], LAST - 9);
    assert_eq!(cursor.number(), Ok(Number { value: 128, len: 2 }));
    assert_eq!((cursor.at(), cursor.be32()), (LAST - 7, Some(0x0102_0304)));
    assert_eq!((cursor.at(), cursor.be16()), (LAST - 3, Some(0x0506)));
    assert_eq!((cursor.at(), cursor.le32()), (LAST - 1, None));
    assert_eq!((cursor.byte(), cursor.at(), cursor.is_empty()), (Some(7), LAST, true));
    assert_eq!((cursor.byte(), cursor.take(1), cursor.take(0)), (None, None, Some(&[][..])));
    assert_eq!(cursor.number(), Err(NumberFault::Cut));
    assert_eq!(cursor.at(), LAST);
}

#[test]
fn a_cursor_that_would_pass_the_largest_place() {
    // No file is that long, but nothing may wrap round to a small place or stop the program.
    let bytes = [0xFF; 16];
    for start in [u32::MAX - 3, u32::MAX] {
        let mut cursor = Cursor::new(&bytes, start);
        assert_eq!(cursor.take(10).map(<[u8]>::len), Some(10));
        assert_eq!((cursor.at(), cursor.left().len()), (u32::MAX, 6));
        assert_eq!(cursor.number(), Err(NumberFault::Cut));
        assert_eq!((cursor.at(), cursor.left().len()), (u32::MAX, 0));
        let mut cursor = Cursor::new(&bytes, start);
        assert_eq!(cursor.take(usize::MAX), None);
        assert_eq!((cursor.at(), cursor.left().len()), (start, 16));
    }
}

#[test]
fn lengths_near_the_largest() {
    // Every length that a chunk can state, added to its place, passes 2^32 or nearly does.
    for stated in [u32::MAX, u32::MAX - 1, u32::MAX - 21, u32::MAX - 22, 0x8000_0000, 0x7FFF_FFFF] {
        for at in [4, 18] {
            let mut bytes = one(NOTE);
            bytes[at..at + 4].copy_from_slice(&stated.to_be_bytes());
            assert_eq!(content(&open(&bytes, Habits::NONE)), [note_and_end()], "{stated:08X} at {at}");
        }
        // An unknown chunk before the track.
        let track = chunk(b"MTrk", &cat(&[NOTE, EOT]));
        let bytes = cat(&[&head(1, 1, 480), b"XFIH", &stated.to_be_bytes(), &track]);
        match try_read(&bytes, Habits::NONE) {
            Ok(reading) => assert!(noticed(&reading), "{stated:08X}"),
            Err(refused) => check_refusal(&bytes, &refused),
        }
    }
}

#[test]
fn larger_than_the_caller_allows() {
    let bytes = one(NOTE);
    let size = bytes.len() as u32;
    let refused = read(&bytes, &ReadOptions::new(size - 1)).expect_err("larger than allowed");
    assert!(matches!(refused.kind, RefusedKind::TooLarge));
    assert!(read(&bytes, &ReadOptions::new(size)).is_ok(), "exactly as large as allowed");
}

// The time grows with the size.

/// The processor time of this thread where the system tells it, so that a busy machine does not count;
/// else the time of day.
fn now() -> Duration {
    static BEGIN: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").ok();
    let nanos = own.and_then(|text| text.split(' ').next()?.parse().ok());
    nanos.map_or_else(|| BEGIN.elapsed(), Duration::from_nanos)
}

fn quickest(bytes: &[u8]) -> Duration {
    let options = ReadOptions::new(u32::MAX);
    let once = || {
        let start = now();
        let result = black_box(read(black_box(bytes), &options));
        let time = now().saturating_sub(start);
        drop(result);
        time
    };
    (0..5).map(|_| once()).min().unwrap()
}

/// Four times the size may take ten times as long: a time that grows with the square takes sixteen times.
/// Below `NOISE` nothing is compared.
#[track_caller]
fn grows_with_the_size(name: &str, make: impl Fn(usize) -> Vec<u8>) {
    const NOISE: Duration = Duration::from_millis(20);
    let (small, large) = (make(MEGABYTE), make(4 * MEGABYTE));
    for bytes in [&small, &large] {
        for accept in [Habits::NONE, every_habit()] {
            if let Err(refused) = try_read(bytes, accept) {
                check_refusal(bytes, &refused);
            }
        }
    }
    let (first, second) = (quickest(&small), quickest(&large));
    assert!(second <= first * 10 + NOISE, "{name}: {first:?} for {} bytes, {second:?} for {}", small.len(), large.len());
}

/// The bytes over and over, `size` in all.
fn filled(pattern: &[u8], size: usize) -> Vec<u8> {
    pattern.iter().copied().cycle().take(size).collect()
}

/// The pattern as a whole file, as the body of a track of the right length, and behind a track length of 0.
#[track_caller]
fn in_every_place(name: &str, pattern: &[u8]) {
    grows_with_the_size(&format!("{name}, the whole file"), |size| filled(pattern, size));
    grows_with_the_size(&format!("{name}, a track"), |size| raw(&filled(pattern, size)));
    grows_with_the_size(&format!("{name}, a track of length 0"), |size| {
        let mut bytes = raw(&filled(pattern, size));
        bytes[18..22].fill(0);
        bytes
    });
    grows_with_the_size(&format!("{name}, behind a sound track"), |size| cat(&[&one(NOTE), &filled(pattern, size)]));
}

#[test]
fn zeros() {
    in_every_place("zeros", &[0]);
}

#[test]
fn ones() {
    in_every_place("FF", &[0xFF]);
}

#[test]
fn chunk_names() {
    in_every_place("MTrk", b"MTrk");
}

#[test]
fn notes() {
    in_every_place("00 90 3C 40", &[0x00, 0x90, 0x3C, 0x40]);
    let reading = open(&raw(&filled(&[0x00, 0x90, 0x3C, 0x40], MEGABYTE)), Habits::NONE);
    assert_eq!(smf(&reading).tracks[0].events.len(), MEGABYTE / 4);
}

#[test]
fn headers_and_line_ends() {
    in_every_place("MThd 00 00 00 06", b"MThd\0\0\0\x06");
    in_every_place("0D 0A", b"\r\n");
    // In a RIFF frame without `data` the header of the MIDI file is looked for, and the blocks before it are read twice.
    for (name, pattern) in [("headers", &b"MThd\0\0\0\x06"[..]), ("blocks", b"vers\0\0\0\0"), ("zeros", &[0])] {
        grows_with_the_size(&format!("{name} in a frame"), |size| {
            cat(&[b"RIFF\0\0\0\0RMID", &filled(pattern, size / 8 * 8), b"dat\0\0\0\0", &one(NOTE)])
        });
    }
}

/// Tracks of twelve bytes, each with one note and no End of Track, whose lengths all lead to one place, so many bytes before
/// the end of the file.
fn tiny_tracks(count: usize, before_end: usize, last: &[u8]) -> Vec<u8> {
    let size = 14 + 12 * count + last.len();
    let mut bytes = Vec::with_capacity(size);
    bytes.extend(head(1, u16::try_from(count).unwrap_or(u16::MAX), 480));
    for index in 0..count {
        let body = 14 + 12 * index + 8;
        bytes.extend(b"MTrk");
        bytes.extend(u32::try_from((size - before_end).saturating_sub(body)).unwrap().to_be_bytes());
        bytes.extend([0x00, 0x90, 0x3C, 0x40]);
    }
    bytes.extend(last);
    bytes
}

#[test]
fn tiny_tracks_that_lead_to_one_place() {
    const COUNT: usize = 100_000;
    // The place is no chunk and not the end of the file. Building.md, end of a track: the plain reading goes no further than
    // the next MTrk whose first event can be read. So each keeps its note, and none is certain.
    let bytes = tiny_tracks(COUNT, 1, &[]);
    for accept in [Habits::NONE, every_habit()] {
        let reading = open(&bytes, accept);
        assert_eq!(smf(&reading).tracks.len(), COUNT);
        assert!(smf(&reading).tracks.iter().all(|track| track.events.len() == 1));
        assert!(noticed(&reading));
    }
    let reading = open(&bytes, Habits::NONE);
    assert!(!all_events(&reading).any(certain), "2.4: a wrong length without a known cause is damage");

    let tracks = |size: usize| size / 12;
    grows_with_the_size("a place inside the last track", |size| tiny_tracks(tracks(size), 1, &[]));
    grows_with_the_size("the end of the file", |size| tiny_tracks(tracks(size), 0, &[]));
    let last = chunk(b"MTrk", &cat(&[NOTE, EOT]));
    grows_with_the_size("the last chunk", |size| tiny_tracks(tracks(size), last.len(), &last));
}

#[test]
fn many_findings() {
    // One breach in every event, and one in every track: the report grows with the file, its time too.
    let values = [0x00, 0xB0, 0x07, 0xC8];
    grows_with_the_size("values above 127", |size| raw(&cat(&[&filled(&values, size), EOT])));
    let reading = open(&raw(&cat(&[&filled(&values, MEGABYTE), EOT])), every_habit());
    assert_eq!(reading.report.worst(), Level::Repaired);
    let places = reading.report.findings().iter().map(|finding| finding.places().len()).max();
    assert_eq!(places, Some(MEGABYTE / 4), "building.md: all places of all findings");
    let track = chunk(b"MTrk", NOTE);
    grows_with_the_size("tracks without an end", |size| {
        cat(&[&head(1, u16::MAX, 480), &filled(&track, size / track.len() * track.len())])
    });
    let texts = files::meta(2, b"");
    grows_with_the_size("texts not at their place", |size| one(&cat(&[NOTE, &filled(&texts, size / texts.len() * texts.len())])));
}

// The memory grows with the size, and by how much is stated at `read`.

thread_local! {
    /// The bytes that this thread holds, and the most that it held. The tests run side by side, each in its own thread.
    static HELD: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// The system's allocator, which counts. It leaves `realloc` as the trait has it: a new piece, a copy, the old one given
/// back. So both count while a list grows, as they may both be held in truth.
struct Counting;

#[global_allocator]
static ALLOCATOR: Counting = Counting;

// SAFETY: hands all calls on to the system's allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = HELD.try_with(|held| {
            let now = held.get().0 + layout.size();
            held.set((now, held.get().1.max(now)));
        });
        // SAFETY: the caller's promise is the same.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // What another thread took may be given back here.
        let _ = HELD.try_with(|held| held.set((held.get().0.saturating_sub(layout.size()), held.get().1)));
        // SAFETY: the caller's promise is the same.
        unsafe { System.dealloc(pointer, layout) }
    }
}

/// The most that reading holds at one time, what it gives back included, the file not.
fn most_held(bytes: &[u8], accept: Habits) -> usize {
    let (result, most) = read_and_count(bytes, &ReadOptions::new(u32::MAX).with_accept(accept));
    if let Err(refused) = &result {
        check_refusal(bytes, refused);
    }
    most
}

fn read_and_count(bytes: &[u8], options: &ReadOptions) -> (Result<Reading, Refused>, usize) {
    let before = HELD.get().0;
    HELD.set((before, before));
    let result = read(bytes, options);
    (result, HELD.get().1 - before)
}

/// As `read` states it: for each byte of the file, and beside that.
///
/// Counted by the types: the most is held when the findings of all tracks become one list. A track then takes 64 bytes, 24 for its
/// list of findings, 24 for each of two stretches, 24 for the place of its length, and an eighth of the lists that grow, 170 in
/// all. A finding takes 48 bytes, once more in the new list, and 24 for its place: 120. An event takes 48 and its content, a tempo
/// 48 more in the list of tempos, which may have twice the room it needs, and a finding about two tempos a list of its own, 27.
///
/// Two findings of a track take no byte in the file. With them the 8 bytes of its head hold 410 bytes, 51 times. Only what
/// takes more than 68 for each of its bytes brings that further up: a clock (169 for 2 bytes), a message with a status inside (289
/// for 4), a status left out behind a message and a meta event (288 for 2), a second event of zeros (168 for 2), and what
/// these need: a status (170 for 3) and a tempo that is too long (487 for 8). All together are the worst track below: 1,977
/// bytes for 29, 68.2 times. Another event with one finding takes about 170 bytes for 3 or more and brings it down again.
#[cfg(target_pointer_width = "64")]
const MOST_FOR_A_BYTE: usize = 72;
#[cfg(target_pointer_width = "64")]
const MOST_BESIDE: usize = 4096;

/// Files made to take much memory, for each of these sizes.
fn greedy(sizes: impl Iterator<Item = usize>) -> Vec<(String, Vec<u8>)> {
    // Pieces of the file, each over and over: small tracks with little in them and each kind of fault, small events with
    // each kind of fault, chunks, bytes that belong to none, and changed line ends.
    let track = |length: u32, body: &[u8]| cat(&[b"MTrk", &length.to_be_bytes(), body]);
    let tempo = |value: u8| [0, 0xFF, 0x51, 3, 7, 0xA1, value];
    // A status above 127, a message with a status inside and no end, a tempo that is too long and not that of the last track,
    // two events of zeros without a status, a clock.
    let worst = |tempo: u8| {
        cat(&[&[0, 0xC0, 0xFF, 0, 0xF0, 1, 0xFF], &files::meta(0x51, &[1, 1, tempo, 0]), &[0, 0, 0, 0, 0, 0xF8]])
    };
    let whole: Vec<(&str, Vec<u8>)> = vec![
        ("empty tracks", track(0, &[])),
        ("empty tracks, length wrong", track(5, &[])),
        ("tracks of a clock", track(2, &[0, 0xF8])),
        ("tracks of a clock, length wrong", track(1, &[0, 0xF8])),
        ("tracks of a clock, length 0", track(0, &[0, 0xF8])),
        ("tracks of a clock and a cut event", track(2, &[0, 0xF8, 0])),
        ("tracks of a clock and a program without a status", track(1, &[0, 0xF8, 0, 0])),
        ("tracks that cannot be read", track(2, &[0, 0xF4])),
        ("tracks that cannot be read, length wrong", track(1, &[0, 0xF4])),
        ("tracks of an F1 above 127", track(3, &[0, 0xF1, 0xFF])),
        ("tracks of an F1 above 127, length 2", track(2, &[0, 0xF1, 0xFF])),
        ("tracks of an F1 above 127, length 1", track(1, &[0, 0xF1, 0xFF])),
        ("tracks of an F1 above 127, length 4", track(4, &[0, 0xF1, 0xFF])),
        ("tracks of an F3 above 127, length 2", track(2, &[0, 0xF3, 0xFF])),
        ("tracks of a program above 127", track(3, &[0, 0xC0, 0xFF])),
        ("tracks of an open message", track(3, &[0, 0xF0, 0])),
        ("tracks of an End of Track", track(4, EOT)),
        ("tracks of an End of Track, length wrong", track(9, EOT)),
        ("tracks of a late name and a clock", track(6, &[1, 0xFF, 3, 0, 0, 0xF8])),
        ("tracks of a tempo", track(7, &tempo(0))),
        ("tracks of two tempos", track(14, &cat(&[&tempo(0), &tempo(1)]))),
        ("tracks of two tempos and an End of Track", track(18, &cat(&[&tempo(0), &tempo(1), EOT]))),
        ("tracks with a clock behind End of Track", track(6, &cat(&[EOT, &[0, 0xF8]]))),
        ("tracks with six findings", track(6, &[0, 0xF1, 0xFF, 0, 0xF0, 1, 0xFF])),
        ("tracks with twelve findings", cat(&[&track(20, &worst(1)), &track(20, &worst(2))])),
        ("empty chunks", b"XFIH\0\0\0\0".to_vec()),
        ("chunks of a byte", b"XFIH\0\0\0\x01a".to_vec()),
        ("a byte, then an empty track", cat(&[&[1], &track(0, &[])])),
        ("a zero, then an empty track", cat(&[&[0], &track(0, &[])])),
        ("line ends", b"\r\n".to_vec()),
        ("letters of a track", b"MTrk".to_vec()),
    ];
    let events: Vec<(&str, Vec<u8>)> = vec![
        ("clocks", vec![0, 0xF8]),
        ("F1 above 127", vec![0, 0xF1, 0xFF]),
        ("programs", vec![0, 5]),
        ("programs above 127", vec![0, 0xC0, 0xFF]),
        ("notes", vec![0, 60, 100]),
        ("notes of zeros", vec![0, 0, 0]),
        ("empty messages", vec![0, 0xF0, 0]),
        ("messages of a byte", vec![0, 0xF0, 1, 0]),
        ("empty F7", vec![0, 0xF7, 0]),
        ("empty texts", vec![0, 0xFF, 1, 0]),
        ("texts of a byte", vec![0, 0xFF, 1, 1, b'a']),
        ("late names", vec![1, 0xFF, 3, 0]),
        ("unknown meta events", vec![0, 0xFF, 0x91, 0]),
        ("key signatures without contents", vec![0, 0xFF, 0x59, 0]),
        ("longer channel prefixes", vec![0, 0xFF, 0x20, 2, 1, 1]),
        ("tempos", tempo(0).to_vec()),
        ("two tempos", cat(&[&tempo(0), &tempo(1)])),
        ("two empty tempos", vec![0, 0xFF, 0x51, 0]),
        ("times too large", vec![0xFF, 0xFF, 0xFF, 0xFF, 0x7F, 0xF8]),
        ("ends", EOT.to_vec()),
        ("ends with a byte", vec![0, 0xFF, 0x2F, 1, 0]),
        ("line ends in texts", vec![0, 0xFF, 1, 2, b'\r', b'\n']),
    ];
    let mut inputs: Vec<(String, Vec<u8>)> = Vec::new();
    for size in sizes {
        for (name, pattern) in &whole {
            inputs.push((format!("{name}, {size}"), cat(&[&head(1, u16::MAX, 480), &filled(pattern, size / pattern.len() * pattern.len())])));
        }
        for (name, pattern) in &events {
            let filled = filled(pattern, size / pattern.len() * pattern.len());
            inputs.push((format!("{name}, {size}"), one(&filled)));
            inputs.push((format!("{name}, no End of Track, {size}"), raw(&filled)));
            inputs.push((format!("{name}, behind End of Track, {size}"), raw(&cat(&[EOT, &filled, EOT]))));
            let after_status = cat(&[&[0, 0x90, 60, 100], &filled]);
            inputs.push((format!("{name}, behind a note, {size}"), one(&after_status)));
        }
        let blocks = filled(b"vers\0\0\0\0", size / 8 * 8);
        let midi = one(NOTE);
        let length = |length: usize| u32::try_from(length).unwrap().to_le_bytes();
        let frame = [&b"RMIDdata"[..], &length(midi.len()), &midi, &blocks].concat();
        inputs.push((format!("blocks of a RIFF file, {size}"), cat(&[b"RIFF", &length(frame.len()), &frame])));
        let nameless = cat(&[b"RIFF\0\0\0\0RMID", &blocks, b"dat\0\0\0\0", &midi]);
        inputs.push((format!("blocks of a RIFF file without data, {size}"), nameless));
    }
    inputs
}

#[cfg(target_pointer_width = "64")]
#[test]
fn memory_grows_with_the_size() {
    // A long list grows by a quarter from time to time, and the most is held just then: so sizes up to a quarter more.
    let inputs = greedy((100_000..126_000).step_by(3_000));
    let mut measured = Vec::new();
    for (name, bytes) in &inputs {
        for accept in [Habits::NONE, every_habit()] {
            let most = most_held(bytes, accept);
            let what = if accept == Habits::NONE { "nothing accepted" } else { "all accepted" };
            measured.push((most as f64 / bytes.len() as f64, format!("{name}, {what}"), most, bytes.len()));
        }
    }
    measured.sort_by(|one, other| other.0.total_cmp(&one.0));
    println!("the most: {:.1} times the size, {}", measured[0].0, measured[0].1);
    for (_, name, most, size) in measured {
        assert!(most <= MOST_FOR_A_BYTE * size + MOST_BESIDE, "{name}: {most} bytes for {size}");
    }
    // The small ones too.
    for (name, bytes) in files::good().iter().chain(&files::bad()) {
        let most = most_held(bytes, Habits::NONE);
        assert!(most <= MOST_FOR_A_BYTE * bytes.len() + MOST_BESIDE, "{name}: {most} bytes for {}", bytes.len());
    }
}

/// Small tracks of all bytes that begin or end something, with right and wrong lengths, over and over: the first test names
/// the patterns that somebody thought of, this one looks for the others.
#[cfg(target_pointer_width = "64")]
#[test]
fn memory_of_every_small_track() {
    const BYTES: [u8; 16] = [0, 1, 3, 0x2F, 0x3C, 0x51, 0x7F, 0x80, 0x90, 0xC0, 0xF0, 0xF1, 0xF4, 0xF7, 0xF8, 0xFF];
    // Without optimisation all of them would take minutes.
    let longest = if cfg!(debug_assertions) { 2 } else { 4 };
    let mut bodies: Vec<Vec<u8>> = vec![Vec::new()];
    let mut last = bodies.clone();
    for length in 1..=longest {
        // Of four bytes the first two are a time and a status.
        let begins = |body: &&Vec<u8>| length < 4 || (body[0] == 0 && body[1] > 0x7F);
        last = last.iter().filter(begins).flat_map(|body| BYTES.map(|byte| cat(&[body, &[byte]]))).collect();
        bodies.extend(last.iter().cloned());
    }
    let whole = |unit: &[u8], size: usize| cat(&[&head(1, u16::MAX, 480), &filled(unit, size / unit.len() * unit.len())]);
    let mut found = Vec::new();
    for body in &bodies {
        let right = body.len() as u32;
        let mut lengths = vec![0, right.saturating_sub(1), right, right + 1, u32::MAX];
        lengths.dedup();
        for length in lengths {
            let unit = cat(&[b"MTrk", &length.to_be_bytes(), body]);
            let bytes = whole(&unit, 3_000);
            found.push((most_held(&bytes, Habits::NONE).saturating_sub(MOST_BESIDE) as f64 / bytes.len() as f64, unit));
        }
    }
    found.sort_by(|one, other| other.0.total_cmp(&one.0));
    let mut worst = (0.0, Vec::new());
    // The worst again at the sizes at which some list has just grown.
    for (_, unit) in found.iter().take(40) {
        for size in (100_000..126_000).step_by(3_000) {
            let bytes = whole(unit, size);
            let most = most_held(&bytes, Habits::NONE);
            assert!(most <= MOST_FOR_A_BYTE * bytes.len() + MOST_BESIDE, "{unit:02X?}: {most} bytes for {}", bytes.len());
            let times = most as f64 / bytes.len() as f64;
            if times > worst.0 {
                worst = (times, unit.clone());
            }
        }
    }
    println!("{} small tracks, the most: {:.1} times the size, {:02X?}", found.len(), worst.0, worst.1);
}

/// What the table of open messages adds, as `read` states it.
#[cfg(target_pointer_width = "64")]
const MOST_FOR_OPEN: usize = 76 * 1024;

/// The same for Clip Files. In those whose name holds `stream` messages stay open that need the large table.
fn greedy_clips(sizes: impl Iterator<Item = usize>) -> Vec<(String, Vec<u8>)> {
    let words = |words: &[u32]| words.iter().flat_map(|word| word.to_be_bytes()).collect::<Vec<_>>();
    // Clockstamp and ticks per quarter note; Start of Clip; End of Clip.
    let settings = words(&[0x0040_0000, 0x0030_01E0]);
    let music = cat(&[&settings, &words(&[0x0040_0000, 0xF020_0000, 0, 0, 0])]);
    let ended = cat(&[&music, &words(&[0x0040_0000, 0xF021_0000, 0, 0, 0])]);
    let patterns: Vec<(&str, Vec<u32>)> = vec![
        ("songs above 127", vec![0x10F3_FF00]),
        ("notes above 127", vec![0x2090_3CFF]),
        ("reserved packets", vec![0x6000_0000]),
        ("clocks", vec![0x10F8_0000]),
        ("clocks with a clockstamp", vec![0x0040_0001, 0x10F8_0000]),
        ("clockstamps with reserved bits", vec![0x0F40_0000]),
        ("ticks per quarter note", vec![0x0030_0001]),
        ("ticks per quarter note with reserved bits", vec![0x0F30_0001]),
        ("Start of Clip", vec![0xF020_0000, 0, 0, 0]),
        ("End of Clip", vec![0xF021_0000, 0, 0, 0]),
        ("beginnings", vec![0x3010_0000, 0]),
        ("ends", vec![0x3030_0000, 0]),
        ("parts with too many bytes", vec![0x3017_0000, 0]),
        ("messages in two parts", vec![0x3010_0000, 0, 0x3030_0000, 0]),
        ("the same with a clockstamp inside", vec![0x3010_0000, 0, 0x0040_0001, 0x3030_0000, 0]),
        ("a clock inside", vec![0x3010_0000, 0, 0x10F6_0000, 0x3030_0000, 0]),
        ("two groups by turns", vec![0x3010_0000, 0, 0x3110_0000, 0, 0x3030_0000, 0, 0x3130_0000, 0]),
        ("three parts", vec![0x3010_0000, 0, 0x3020_0000, 0, 0x3030_0000, 0]),
        ("one endless message", vec![0x3020_0000, 0]),
        ("one endless message with clockstamps", vec![0x0040_0001, 0x3020_0000, 0]),
        ("two endless ones by turns", vec![0x3020_0000, 0, 0x3120_0000, 0]),
        ("profiles", vec![0x3006_7E00, 0x0D22_0000]),
        ("profiles with a clockstamp", vec![0x0040_0001, 0x3006_7E00, 0x0D22_0000]),
        ("Property Exchange", vec![0x3006_7E00, 0x0D34_0000]),
        ("tempos of 0", vec![0xD010_0000, 0, 0, 0]),
        ("tempos to a channel", vec![0xD000_0000, 0, 0, 0]),
        ("two tempos", vec![0xD010_0000, 1, 0, 0, 0xD010_0000, 2, 0, 0]),
        ("both protocols", vec![0x20B0_0700, 0x40B0_0700, 0]),
    ];
    // As many streams of System Exclusive 8 as there can be, all open.
    let streams = (0..0x1000_u32).flat_map(|at| [0x5016_0000 | (at >> 8) << 24 | (at & 0xFF) << 8, 0, 0, 0]).collect::<Vec<_>>();
    let mut inputs = vec![("the last stream alone".to_owned(), cat(&[b"SMF2CLIP", &words(&[0x5F16_FF00, 0, 0, 0])]))];
    for size in sizes {
        for (part, lead) in [("nothing", &Vec::new()), ("the settings", &settings), ("the start", &music), ("the end", &ended)] {
            for (name, pattern) in patterns.iter().chain([&("streams", streams.clone())]) {
                let bytes = cat(&[b"SMF2CLIP", lead, &filled(&words(pattern), size / 4 * 4)]);
                inputs.push((format!("{name} behind {part}, {size}"), bytes));
            }
        }
    }
    // Behind other bytes, tracks among them, the header is looked for.
    for (name, lead) in [("zeros", &b"\0"[..]), ("headers", b"SMF2CLIP\xF0"), ("tracks", b"MTrk\0\0\0\x04\0\xFF\x2F\0")] {
        let songs = filled(&words(&[0x10F3_FF00]), 50_000);
        inputs.push((format!("songs behind {name}"), cat(&[&filled(lead, 60_000), b"SMF2CLIP", &settings, &songs])));
    }
    inputs
}

#[cfg(target_pointer_width = "64")]
#[test]
fn memory_of_clips_grows_with_the_size() {
    let inputs = greedy_clips((100_000..126_000).step_by(3_000).chain([400, 4_000, 20_000]));
    let mut worst = (0.0, "");
    for (name, bytes) in &inputs {
        let most = most_held(bytes, Habits::NONE);
        let is_open = name.contains("stream");
        assert!(
            most <= MOST_FOR_A_BYTE * bytes.len() + MOST_BESIDE + MOST_FOR_OPEN,
            "{name}: {most} bytes for {}",
            bytes.len()
        );
        let times = most as f64 / bytes.len() as f64;
        if !is_open && bytes.len() > 100_000 && times > worst.0 {
            worst = (times, name);
        }
    }
    println!("the most: {:.1} times the size, {}", worst.0, worst.1);
    let alone = most_held(&inputs[0].1, Habits::NONE);
    println!("one open stream: {alone} bytes");
    assert!(alone <= MOST_BESIDE + MOST_FOR_OPEN);
}

// The caller's own limit for memory.

/// Reads the file with one limit after the other: never is more held, and what comes is the same as without a limit or the
/// refusal for this reason. What reading takes without a limit is just enough. Gives that.
#[track_caller]
fn keeps_every_limit(name: &str, bytes: &[u8], accept: Habits) -> usize {
    let options = ReadOptions::new(u32::MAX).with_accept(accept);
    let (free, enough) = read_and_count(bytes, &options);
    let with = |limit: usize| {
        let (result, most) = read_and_count(bytes, &options.with_most_memory(limit as u64));
        assert!(most <= limit, "{name}: {most} bytes with a limit of {limit}");
        let is_refused = matches!(result, Err(Refused { kind: RefusedKind::MemoryLimit, .. }));
        assert!(is_refused || result == free, "{name}: another reading with a limit of {limit}");
        is_refused
    };
    assert!(!with(enough) && !with(enough + 1), "{name}: {enough} are enough");
    assert!(enough == 0 || with(enough - 1), "{name}: {enough} are needed");
    // Small ones too, at which the first lists are made, and sixty between them and what is enough.
    for limit in [0, 1, 24, 100, 1_000].into_iter().chain((1..=60).map(|part| enough * part / 61)).filter(|limit| *limit < enough) {
        assert!(with(limit), "{name}: {limit} were enough, but {enough} are held");
    }
    enough
}

#[test]
fn never_more_memory_than_the_caller_allows() {
    let line_ends = common::change_line_ends_back;
    let text = files::meta(1, &[b'\n'; 40]);
    let sound = one(&cat(&[&text, NOTE]));
    let changed: Vec<u8> = sound.iter().flat_map(|byte| if *byte == b'\n' { vec![b'\r', b'\n'] } else { vec![*byte] }).collect();
    assert_eq!(line_ends(&changed), sound);
    let mut inputs = greedy([300, 5_000].into_iter());
    inputs.extend(greedy_clips([300, 5_000].into_iter()));
    inputs.push(("line ends changed".to_owned(), changed.clone()));
    inputs.push(("line ends changed, without the proof".to_owned(), changed[..changed.len() - 1].to_vec()));
    inputs.extend(files::good().into_iter().chain(files::bad()).map(|(name, bytes)| (name.to_string(), bytes)));
    for (name, bytes) in &inputs {
        for accept in [Habits::NONE, every_habit()] {
            keeps_every_limit(name, bytes, accept);
        }
    }
}

/// Makes the view of the music, and gives the most that it holds at one time, the file and its reading not.
fn music_and_count<'a, E>(make: impl FnOnce() -> Result<Vec<Music<'a>>, E>) -> (Result<Vec<Music<'a>>, E>, usize) {
    let before = HELD.get().0;
    HELD.set((before, before));
    let result = make();
    (result, HELD.get().1 - before)
}

fn most_held_by_music(smf: &Smf) -> usize {
    let (music, most) = music_and_count(|| smf.music());
    drop(music.unwrap());
    most
}

/// As [`keeps_every_limit`], for the view of the music.
#[track_caller]
fn music_keeps_every_limit(name: &str, smf: &Smf) -> usize {
    let (free, enough) = music_and_count(|| smf.music());
    let free = format!("{:?}", free.unwrap());
    let with = |limit: usize| {
        let (result, most) = music_and_count(|| smf.music_within(limit as u64));
        assert!(most <= limit, "{name}: {most} bytes with a limit of {limit}");
        match result {
            Ok(music) => {
                assert!(format!("{music:?}") == free, "{name}: other music with a limit of {limit}");
                false
            }
            Err(error) => {
                assert_eq!(error, NoMusic::MemoryLimit, "{name}, with a limit of {limit}");
                true
            }
        }
    };
    assert!(!with(enough) && !with(enough + 1), "{name}: {enough} are enough");
    assert!(enough == 0 || with(enough - 1), "{name}: {enough} are needed");
    for limit in [0, 1, 24, 100, 1_000].into_iter().chain((1..=60).map(|part| enough * part / 61)).filter(|limit| *limit < enough) {
        assert!(with(limit), "{name}: {limit} were enough, but {enough} are held");
    }
    enough
}

#[test]
fn never_more_memory_for_the_music_than_the_caller_allows() {
    let mut inputs = greedy_for_music(3_000, &[11, 700], 60);
    // Lists of one track are given back before the next one is looked at, so the order decides when the most is held.
    let modes = chunk(b"MTrk", &[0, 0xB0, 123, 0].repeat(900));
    let open = chunk(b"MTrk", &[0, 0x90, 60, 100].repeat(500));
    let ends = chunk(b"MTrk", &[0, 0x80, 60, 100].repeat(300));
    let other_port = chunk(b"MTrk", &cat(&[&[0, 0xFF, 0x21, 1, 3], NOTE]));
    for (name, tracks) in [
        ("modes, open notes, ends", [&modes, &open, &ends, &other_port]),
        ("ends, open notes, modes", [&ends, &other_port, &open, &modes]),
        ("open notes, modes, open notes", [&open, &modes, &open, &other_port]),
    ] {
        inputs.push((name.to_owned(), cat(&[&head(1, 4, 480), tracks[0], tracks[1], tracks[2], tracks[3]])));
    }
    inputs.extend(files::good().into_iter().chain(files::bad()).map(|(name, bytes)| (name.to_string(), bytes)));
    let mut tried = 0;
    for (name, mut bytes) in inputs {
        for format in [1, 2] {
            if bytes.starts_with(b"MThd") {
                bytes[9] = format;
            }
            let Ok(reading) = try_read(&bytes, Habits::NONE) else { continue };
            let Content::Standard(smf) = &reading.content else { continue };
            music_keeps_every_limit(&format!("{name}, format {format}"), smf);
            tried += 1;
        }
    }
    assert!(tried > 300, "only {tried} were tried");
    for format in [Format::Together, Format::Patterns] {
        let empty = Smf::new(format, Division::Quarter(480.try_into().unwrap())).unwrap();
        music_keeps_every_limit("no track", &empty);
    }
}

/// The files of `local-data/test-midi-files`, or of the folder that `TEST_MIDI_FILES` names. Only without the usual folder is
/// nothing tested: one that is named must be there, and each must hold `.mid` files.
/// Those that this crate reads are measured: the figures stand at `read` and at `Smf::music`.
#[test]
fn memory_of_real_files() {
    let usual = concat!(env!("CARGO_MANIFEST_DIR"), "/local-data/test-midi-files");
    let named = std::env::var_os("TEST_MIDI_FILES");
    let is_named = named.is_some();
    let top = named.map_or_else(|| PathBuf::from(usual), PathBuf::from);
    if !top.is_dir() {
        assert!(!is_named, "TEST_MIDI_FILES names {top:?}, which is no folder");
        eprintln!("skipped: no folder {}", top.display());
        return;
    }
    let (mut folders, mut found) = (vec![top.clone()], 0);
    let (mut files, mut clips, mut music) = (Vec::new(), Vec::new(), Vec::new());
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            found += usize::from(path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("mid")));
            let bytes = std::fs::read(&path).unwrap();
            let Ok(read) = try_read(&bytes, Habits::NONE) else { continue };
            let most = keeps_every_limit(&path.display().to_string(), &bytes, Habits::NONE);
            if let Content::Standard(smf) = &read.content {
                files.push((most, bytes.len()));
                music.push((music_keeps_every_limit(&path.display().to_string(), smf), bytes.len()));
            } else {
                clips.push((most, bytes.len()));
            }
        }
    }
    assert!(found > 0, "no .mid file in {top:?}, so nothing was tested");
    for (name, measured) in [("Standard MIDI Files", files), ("Clip Files", clips), ("the music", music)] {
        let (small, large): (Vec<_>, Vec<_>) = measured.into_iter().partition(|(_, size)| *size < 1_000);
        let mut times: Vec<f64> = large.iter().map(|(most, size)| *most as f64 / *size as f64).collect();
        times.sort_by(f64::total_cmp);
        println!(
            "{name}: {} of 1,000 bytes and more, median {:.1?} times the size, largest {:.1?}; {} smaller ones, at most {:?} bytes",
            times.len(),
            times.get(times.len() / 2),
            times.last(),
            small.len(),
            small.iter().map(|(most, _)| most).max()
        );
    }
}

/// As `Smf::music` states it: for each byte of the file, and for each port.
#[cfg(target_pointer_width = "64")]
const MUSIC_FOR_A_BYTE: usize = 150;
#[cfg(target_pointer_width = "64")]
const MUSIC_FOR_A_PORT: usize = 150 * 1024;

/// Files made so that the view of the music takes much: patterns of `size` bytes, events of each of these numbers, and so many
/// small tracks.
fn greedy_for_music(size: usize, counts: &[usize], small_tracks: usize) -> Vec<(String, Vec<u8>)> {
    let mut inputs = greedy([size].into_iter());
    // All keys with a velocity of 0, then all their ends.
    let all_keys = |status: u8| (0..128_u8).flat_map(move |key| if key == 0 { vec![0, status, key, 0] } else { vec![0, key, 0] });
    let silent = all_keys(0x90).chain(all_keys(0x80)).collect();
    let events: Vec<(&str, usize, Vec<u8>)> = vec![
        ("starts", 1, vec![0, 60, 1]),
        ("starts of all keys", 128, (0..128).flat_map(|key| [0, key, 1]).collect()),
        ("ends", 1, vec![0, 60, 0]),
        ("ends that were perhaps notes", 256, silent),
        ("modes", 1, vec![0, 0xB0, 123, 0]),
        ("starts that a mode ends", 2, vec![0, 0x90, 60, 100, 0, 0xB0, 123, 0]),
        ("two meters", 2, cat(&[&files::meta(0x58, &[4, 2, 24, 8]), &[1], &files::meta(0x58, &[3, 2, 24, 8])[1..]])),
        ("two tempos", 2, cat(&[&files::meta(0x51, &[7, 0xA1, 0x20]), &[1], &files::meta(0x51, &[7, 0xA1, 0x21])[1..]])),
    ];
    for &count in counts {
        for (name, of_each, pattern) in &events {
            let body = cat(&[&[0, 0x90, 60, 100], &pattern.repeat(count.div_ceil(*of_each))]);
            inputs.push((format!("{name}, {count}"), one(&body)));
            let mode = chunk(b"MTrk", &[1, 0xB0, 123, 0]);
            let two = cat(&[&head(1, 2, 480), &chunk(b"MTrk", &body), &mode]);
            inputs.push((format!("{name}, {count}, and a mode in another track"), two));
        }
    }
    let bodies: [(&str, &[u8]); 5] = [
        ("empty", &[]),
        ("a start", &[0, 0x90, 60, 100]),
        ("a start and an end", &[0, 0x90, 60, 100, 0, 59, 0]),
        ("a mode", &[0, 0xB0, 123, 0]),
        ("a tempo", &[1, 0xFF, 0x51, 3, 7, 0xA1, 0x20]),
    ];
    for (name, body) in bodies {
        inputs.push((format!("tracks, {name}"), cat(&[&head(1, u16::MAX, 480), &chunk(b"MTrk", body).repeat(small_tracks)])));
    }
    for ports in [1_u8, 2, 3, 5, 17, 129, 255] {
        let track = |port| chunk(b"MTrk", &[0, 0xFF, 0x21, 1, port, 0, 0x90, 60, 100]);
        let tracks = (0..ports).flat_map(track).collect::<Vec<_>>();
        inputs.push((format!("{ports} ports"), cat(&[&head(1, u16::from(ports), 480), &tracks])));
    }
    inputs
}

#[cfg(target_pointer_width = "64")]
#[test]
fn memory_of_the_music() {
    // Counted by the types: a note that begins, with 3 bytes in the file, is a note of 88 bytes, a step and a wait of 24
    // each, and two findings of 24 at most. All lists may have twice the room they need, and one that grows is there as the old one
    // too: 416 bytes, 139 times. Of two ends that are perhaps a note each has 72 and 24, 48 in the result, and three findings
    // and 16 bytes for both: 848 bytes at most for 6 in the file, 142 times. An empty track of format 2 has 8 bytes in the
    // file, and a view of 1,000.
    // The counts lie just behind the sizes at which one list or the other has doubled.
    let inputs = greedy_for_music(24_000, &[10_923, 16_385, 21_846, 32_769], 5_000);
    let mut worst = (0.0, String::new());
    for (name, mut bytes) in inputs {
        for format in [1, 2] {
            if bytes.starts_with(b"MThd") {
                bytes[9] = format;
            }
            let Ok(reading) = try_read(&bytes, Habits::NONE) else { continue };
            let most = most_held_by_music(smf(&reading));
            let ports = name.strip_suffix(" ports").map_or(1, |ports| ports.parse().unwrap());
            let rest = most.saturating_sub(ports * MUSIC_FOR_A_PORT);
            assert!(rest <= MUSIC_FOR_A_BYTE * bytes.len(), "{name}, format {format}: {most} bytes for {}", bytes.len());
            let times = most as f64 / bytes.len() as f64;
            if ports == 1 && bytes.len() > 10_000 && times > worst.0 {
                worst = (times, format!("{name}, format {format}"));
            }
        }
    }
    println!("the most: {:.1} times the size, {}", worst.0, worst.1);
}

/// Specification section 7.2: 512 bytes for each kind and high byte of a parameter, in a list that doubles.
#[cfg(target_pointer_width = "64")]
#[test]
fn memory_of_the_state_of_a_channel() {
    let before = HELD.get().0;
    HELD.set((before, before));
    let mut state = ChannelState::new();
    for (high_part, low_part) in [(101, 100), (99, 98)] {
        for high in (0..=127).filter_map(U7::new) {
            for (controller, value) in [(high_part, high), (low_part, U7::MIN), (6, U7::MAX)] {
                let kind = ChannelKind::Control { controller: U7::new(controller).unwrap(), value };
                state.apply(ChannelMessage { channel: Channel::MIN, kind }).unwrap();
            }
        }
    }
    let (held, most) = HELD.get();
    assert_eq!((state.parameters().count(), held - before, most - before), (256, 128 * 1024, 192 * 1024));
}
