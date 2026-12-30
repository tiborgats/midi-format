//! The stream of events and the notes made from it: catalogue E1 to E7, points F10 and F16.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

use midi_format::{
    message::ChannelMessage,
    music::{About, EndedBy, Music, NoMusic, Note, NoteFindingKind, Spot, Velocity},
    report::Level,
    smf::{DamageReason, Division, Event, Format, Meta, Smf, TextKind, Tick, Track, What},
    value::{Channel, U7},
};

fn at(tick: u64) -> Tick {
    Tick { at: tick, certain: true }
}

fn event(tick: u64, what: What) -> Event {
    Event::new(at(tick), 0..0, Level::Exact, what).unwrap()
}

fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

/// A channel message at a tick, as its three bytes.
fn ch(tick: u64, status: u8, first: u8, second: u8) -> Event {
    event(tick, What::Channel(ChannelMessage::from_parts(status, u7(first), u7(second)).unwrap()))
}

fn damaged(tick: u64, reason: DamageReason, bytes: &[u8]) -> Event {
    Event::new(at(tick), 0..0, Level::Uncertain, What::Damaged(reason, bytes.to_vec())).unwrap()
}

fn end(tick: u64) -> Event {
    event(tick, What::Meta(Meta::EndOfTrack))
}

fn track(events: Vec<Event>) -> Track {
    let mut track = Track::default();
    track.events = events;
    track
}

fn smf(format: Format, tracks: Vec<Vec<Event>>) -> Smf {
    let mut smf = Smf::new(Format::Together, Division::Quarter(96.try_into().unwrap())).unwrap();
    smf.format = format;
    smf.tracks = tracks.into_iter().map(track).collect();
    smf
}

fn one(events: Vec<Event>) -> Smf {
    smf(Format::Single, vec![events])
}

/// Start and end of every note.
fn spans(music: &Music<'_>) -> Vec<(u64, Option<u64>)> {
    music.notes().all().iter().map(|note| (note.start.at, note.end.map(|end| end.tick.at))).collect()
}

fn kinds(music: &Music<'_>) -> Vec<NoteFindingKind> {
    music.notes().findings().iter().map(|finding| finding.kind).collect()
}

/// The single piece of a file.
macro_rules! music {
    ($name:ident, $smf:expr) => {
        let smf = $smf;
        let mut list = smf.music().unwrap();
        assert_eq!(list.len(), 1);
        let $name = list.remove(0);
    };
}

#[test]
fn a_plain_note() {
    music!(music, one(vec![ch(10, 0x91, 60, 100), ch(30, 0x81, 60, 64), end(40)]));
    let note: Note = music.notes().all()[0];
    assert_eq!((note.key, note.channel.get(), note.port, note.length()), (Some(u7(60)), 1, None, Some(20)));
    assert_eq!(note.velocity, Some(Velocity { high: u7(100), low: None }));
    let ending = note.end.unwrap();
    assert_eq!((ending.by, ending.release), (EndedBy::NoteOff, Some(Velocity { high: u7(64), low: None })));
    assert_eq!((note.spot, ending.spot), (Spot { track: 0, event: 0 }, Spot { track: 0, event: 1 }));
    assert_eq!((note.level, note.overlaps, kinds(&music)), (Level::Exact, false, vec![]));
}

#[test]
fn e1_velocity_zero_ends() {
    music!(music, one(vec![ch(0, 0x90, 60, 100), ch(5, 0x90, 60, 0)]));
    let note = music.notes().all()[0];
    assert_eq!((note.end.unwrap().by, note.end.unwrap().release), (EndedBy::VelocityZero, None));
    assert_eq!(note.level, Level::Exact);
}

#[test]
fn e1_perhaps_a_note() {
    music!(music, one(vec![ch(0, 0x90, 60, 0), ch(5, 0x80, 60, 64)]));
    assert!(music.notes().all().is_empty());
    let ends = music.notes().unmatched_ends();
    assert_eq!(ends.iter().map(|end| (end.tick.at, end.perhaps_note)).collect::<Vec<_>>(), [(0, true), (5, false)]);
    assert_eq!(kinds(&music), [NoteFindingKind::NoStart, NoteFindingKind::PerhapsNote, NoteFindingKind::NoStart]);
    assert_eq!(music.notes().findings()[2].about, About::End(1));
    // A note of the key in between, or another key: nothing of the kind.
    music!(music, one(vec![ch(0, 0x90, 60, 0), ch(1, 0x90, 60, 9), ch(5, 0x80, 60, 64), ch(6, 0x80, 61, 64)]));
    assert!(music.notes().unmatched_ends().iter().all(|end| !end.perhaps_note));
}

#[test]
fn e2_zero_length() {
    music!(music, one(vec![ch(7, 0x99, 35, 100), ch(7, 0x89, 35, 0)]));
    assert_eq!(spans(&music), [(7, Some(7))]);
    assert_eq!((music.notes().all()[0].level, kinds(&music)), (Level::Exact, vec![]));
}

#[test]
fn e3_no_end() {
    music!(music, one(vec![ch(0, 0x90, 60, 100), ch(3, 0x90, 62, 90), ch(9, 0x80, 62, 0), end(20)]));
    assert_eq!(spans(&music), [(0, None), (3, Some(9))]);
    assert_eq!((music.notes().all()[0].level, music.notes().all()[1].level), (Level::Uncertain, Level::Exact));
    assert_eq!(kinds(&music), [NoteFindingKind::NoEnd]);
    let ends = music.track_ends(0).unwrap();
    assert_eq!((ends.stated, ends.last_event, ends.last_note), (Some(at(20)), Some(at(9)), None));
    assert_eq!((music.end(), music.notes().last_end()), (Some(at(20)), None));
}

#[test]
fn e4_first_start_with_first_end() {
    music!(music, one(vec![ch(0, 0x90, 60, 1), ch(10, 0x90, 60, 2), ch(20, 0x80, 60, 0), ch(30, 0x80, 60, 0), ch(40, 0x90, 60, 3), ch(50, 0x80, 60, 0)]));
    assert_eq!(spans(&music), [(0, Some(20)), (10, Some(30)), (40, Some(50))]);
    let notes = music.notes().all();
    assert_eq!(notes.iter().map(|note| (note.overlaps, note.level)).collect::<Vec<_>>(), [(true, Level::Uncertain), (true, Level::Uncertain), (false, Level::Exact)]);
    // Fewer ends than starts: the rest is E3.
    music!(music, one(vec![ch(0, 0x90, 60, 1), ch(10, 0x90, 60, 2), ch(20, 0x80, 60, 0)]));
    assert_eq!(spans(&music), [(0, Some(20)), (10, None)]);
    assert_eq!(kinds(&music), [NoteFindingKind::Overlap, NoteFindingKind::NoEnd, NoteFindingKind::Overlap]);
}

#[test]
fn e5_ended_twice() {
    music!(music, one(vec![ch(0, 0x90, 60, 1), ch(10, 0x80, 60, 0), ch(20, 0x80, 60, 5)]));
    assert_eq!(spans(&music), [(0, Some(10))]);
    assert_eq!(music.notes().all()[0].level, Level::Exact);
    let ends = music.notes().unmatched_ends();
    assert_eq!((ends.len(), ends[0].tick.at, ends[0].release), (1, 20, Some(Velocity { high: u7(5), low: None })));
}

#[test]
fn e6_end_in_another_track() {
    let tracks = || vec![vec![], vec![ch(0, 0x90, 60, 1)], vec![ch(0, 0x90, 60, 2), ch(4, 0x80, 60, 0), ch(8, 0x80, 60, 0)]];
    music!(music, smf(Format::Together, tracks()));
    // The end at 4 belongs to the note of its own track, though that of track 1 stands first.
    assert_eq!(spans(&music), [(0, Some(8)), (0, Some(4))]);
    let notes = music.notes().all();
    assert_eq!((notes[0].ends_in_other_track(), notes[0].level, notes[1].level), (true, Level::Uncertain, Level::Exact));
    assert_eq!((kinds(&music), music.notes().unmatched_ends().len()), (vec![NoteFindingKind::EndInOtherTrack], 0));
    // Never before the start, never across channels, never in format 2.
    music!(music, smf(Format::Together, vec![vec![ch(5, 0x90, 60, 1)], vec![ch(4, 0x80, 60, 0), ch(9, 0x81, 60, 0)]]));
    assert_eq!((spans(&music), music.notes().unmatched_ends().len()), (vec![(5, None)], 2));
    let patterns = smf(Format::Patterns, tracks());
    let list = patterns.music().unwrap();
    assert_eq!(list.iter().map(spans).collect::<Vec<_>>(), [vec![], vec![(0, None)], vec![(0, Some(4))]]);
    assert_eq!(list[2].notes().all()[0].spot, Spot { track: 2, event: 0 });
    assert_eq!((list[1].track_ends(1).unwrap().last_event, list[1].track_ends(0)), (Some(at(0)), None));
}

#[test]
fn ports_are_apart() {
    let port = |port| event(0, What::Meta(Meta::Port(port)));
    music!(music, smf(Format::Together, vec![
        vec![port(0), ch(0, 0x90, 60, 1), ch(9, 0x80, 60, 0)],
        vec![port(1), ch(0, 0x90, 60, 1), ch(5, 0x80, 60, 0)],
        vec![port(2), ch(7, 0x80, 60, 0)],
    ]));
    assert_eq!(spans(&music), [(0, Some(9)), (0, Some(5))]);
    assert_eq!((music.notes().all()[1].port, music.notes().unmatched_ends()[0].port), (Some(1), Some(2)));
}

#[test]
fn mode_messages_end_open_notes() {
    for number in 0..=127_u8 {
        music!(music, one(vec![ch(0, 0xB0, number, 0), ch(1, 0x90, 60, 1), ch(5, 0xB1, number, 0), ch(6, 0xB0, number, 0), ch(9, 0xB0, number, 0)]));
        let note = music.notes().all()[0];
        if matches!(number, 120 | 123..=127) {
            assert_eq!((note.end.unwrap().tick.at, note.end.unwrap().by, note.level), (6, EndedBy::Mode(u7(number)), Level::Repaired));
            assert_eq!(kinds(&music), [NoteFindingKind::EndedByMode]);
        } else {
            assert_eq!(note.end, None);
        }
    }
    // Its own end counts first, even behind the mode message, and even in another track.
    music!(music, one(vec![ch(0, 0x90, 60, 1), ch(5, 0xB0, 123, 0), ch(9, 0x80, 60, 0)]));
    assert_eq!((spans(&music), music.notes().all()[0].level), (vec![(0, Some(9))], Level::Exact));
    // It ends the notes of its channel in every track.
    music!(music, smf(Format::Together, vec![vec![ch(0, 0x90, 60, 1)], vec![ch(5, 0xB0, 123, 0)]]));
    assert_eq!((spans(&music), kinds(&music)), (vec![(0, Some(5))], vec![NoteFindingKind::EndedByMode]));
}

#[test]
fn a_new_start_behind_a_mode_message_closes_the_note() {
    let events = || vec![ch(0, 0x90, 60, 1), ch(5, 0xB0, 123, 0), ch(6, 0x90, 60, 1), ch(8, 0x80, 60, 0)];
    music!(music, one(events()));
    assert_eq!((spans(&music), kinds(&music)), (vec![(0, Some(5)), (6, Some(8))], vec![NoteFindingKind::EndedByMode]));
    assert_eq!(music.notes().all().iter().map(|note| note.level).collect::<Vec<_>>(), [Level::Repaired, Level::Exact]);
    // The end that is left over is one without a note.
    let mut more = events();
    more.push(ch(9, 0x80, 60, 0));
    music!(music, one(more));
    assert_eq!(kinds(&music), [NoteFindingKind::EndedByMode, NoteFindingKind::NoStart]);
    // All that waited end at the message; two such notes overlap.
    music!(music, one(std::iter::once(ch(0, 0x90, 60, 1)).chain(events()).chain([ch(9, 0x80, 60, 0)]).collect()));
    assert_eq!(spans(&music), [(0, Some(5)), (0, Some(5)), (6, Some(8))]);

    // The message stands in another track, also for the pairing inside one track; and all four in four.
    let [first, mode, second, end] = events().try_into().unwrap();
    music!(music, smf(Format::Together, vec![vec![first, second, end], vec![mode]]));
    assert_eq!(spans(&music), [(0, Some(5)), (6, Some(8))]);
    music!(music, smf(Format::Together, events().into_iter().map(|event| vec![event]).collect()));
    assert_eq!(spans(&music), [(0, Some(5)), (6, Some(8))]);

    // Another channel; and a message that is not certain, so that the note behind it is not either.
    music!(music, one(vec![ch(0, 0x90, 60, 1), ch(5, 0xB1, 123, 0), ch(6, 0x90, 60, 1), ch(8, 0x80, 60, 0)]));
    assert_eq!(spans(&music), [(0, Some(8)), (6, None)]);
    let mut doubtful = events();
    doubtful[1].worsen(Level::Uncertain);
    music!(music, one(doubtful));
    assert!(music.notes().all().iter().all(|note| note.level == Level::Uncertain));
}

#[test]
fn an_end_in_another_track_before_the_mode_message_counts() {
    let track = |end| vec![ch(0, 0x90, 60, 1), ch(100, 0xB0, 123, 0), ch(200, 0x90, 60, 1), ch(end, 0x80, 60, 0)];
    // The key starts again behind the message, but its first note had ended before it.
    music!(music, smf(Format::Together, vec![track(300), vec![ch(50, 0x80, 60, 0)]]));
    assert_eq!((spans(&music), kinds(&music)), (vec![(0, Some(50)), (200, Some(300))], vec![NoteFindingKind::EndInOtherTrack]));
    assert!(music.notes().unmatched_ends().is_empty());
    // One end behind the message and one before it, in either order of the tracks.
    for ends in [[50, 150], [150, 50]] {
        let [one, other] = ends.map(|tick| vec![ch(tick, 0x80, 60, 0)]);
        music!(music, smf(Format::Together, vec![track(300), one, other]));
        assert_eq!(spans(&music), [(0, Some(50)), (200, Some(300))]);
        assert_eq!(music.notes().unmatched_ends().iter().map(|end| end.tick.at).collect::<Vec<_>>(), [150]);
    }
    // Two notes wait, one of them finds its end; the other ended at the message.
    let mut two = track(300);
    two.insert(1, ch(10, 0x90, 60, 2));
    music!(music, smf(Format::Together, vec![two, vec![ch(50, 0x80, 60, 0), ch(150, 0x80, 60, 0)]]));
    assert_eq!((spans(&music), music.notes().unmatched_ends().len()), (vec![(0, Some(50)), (10, Some(100)), (200, Some(300))], 1));
    // Behind the message there is none for it.
    music!(music, smf(Format::Together, vec![track(300), vec![ch(150, 0x80, 60, 0)]]));
    assert_eq!((spans(&music), music.notes().unmatched_ends().len()), (vec![(0, Some(100)), (200, Some(300))], 1));
}

#[test]
fn a_mode_message_behind_a_damaged_event() {
    use midi_format::{habit::{Habit, Habits}, read::{Content, ReadOptions, read}};
    // On 60 at 0, an Off with a damaged key at 96, controller 123 at 992.
    let track = [0, 0x90, 60, 64, 0x60, 0x80, 0xC8, 0x40, 0x87, 0, 0xB0, 123, 0, 0, 0xFF, 0x2F, 0];
    let bytes = [&b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x11"[..], &track].concat();
    let accept = Habits::NONE.with(Habit::DataByteAbove127);
    let Content::Standard(file) = read(&bytes, &ReadOptions::new(u32::MAX).with_accept(accept)).unwrap().content else { panic!() };
    music!(music, file);
    let note = music.notes().all()[0];
    assert_eq!((spans(&music), note.end.unwrap().by, note.level), (vec![(0, Some(992))], EndedBy::Mode(u7(123)), Level::Uncertain));

    let level = |tick, bytes: &[u8]| {
        let bad = Event::new(at(tick), 0..0, Level::Repaired, What::Damaged(DamageReason::DataByteAbove127, bytes.to_vec())).unwrap();
        music!(music, smf(Format::Together, vec![vec![ch(5, 0x90, 60, 1), ch(20, 0xB0, 123, 0), ch(40, 0xB0, 123, 0)], vec![bad]]));
        assert_eq!(spans(&music), [(5, Some(20))]);
        music.notes().all()[0].level
    };
    // Its end, or an earlier mode message.
    let perhaps: [&[u8]; 7] = [&[0x80, 200, 64], &[0x90, 200, 0], &[0xB0, 200, 0], &[0xB0, 200, 200], &[0xB0, 120, 200], &[0xB0, 123, 200], &[0xB0, 127, 200]];
    for bytes in perhaps {
        assert_eq!(level(10, bytes), Level::Uncertain, "{bytes:X?}");
        // Behind the end, or before the start. There a controller without a number was perhaps an 88, which
        // gives low bits to the note.
        let before = if bytes[0] == 0xB0 && bytes[1] == 200 { Level::Uncertain } else { Level::Repaired };
        assert_eq!((level(4, bytes), level(30, bytes)), (before, Level::Repaired), "{bytes:X?}");
    }
    // Another channel, another key, controllers that end no note.
    let others: [&[u8]; 6] = [&[0x81, 200, 64], &[0xB1, 200, 0], &[0x80, 61, 200], &[0xB0, 7, 200], &[0xB0, 121, 200], &[0xB0, 122, 200]];
    for bytes in others { assert_eq!(level(10, bytes), Level::Repaired, "{bytes:X?}"); }
}

#[test]
fn damaged_notes_stay() {
    let bad = |tick, bytes: &[u8]| damaged(tick, DamageReason::DataByteAbove127, bytes);
    music!(music, one(vec![bad(0, &[0x92, 200, 80]), bad(1, &[0x92, 60, 200]), bad(5, &[0x82, 60, 200]), bad(6, &[0x82, 200, 1]), ch(9, 0xB2, 123, 0)]));
    let notes = music.notes().all();
    assert_eq!((notes[0].key, notes[0].velocity.unwrap().high, notes[0].end), (None, u7(80), None));
    assert_eq!((notes[1].key, notes[1].velocity, notes[1].channel.get()), (Some(u7(60)), None, 2));
    let ending = notes[1].end.unwrap();
    assert_eq!((ending.tick.at, ending.by, ending.release, notes[1].level), (5, EndedBy::NoteOff, None, Level::Uncertain));
    assert_eq!((music.notes().unmatched_ends().len(), music.notes().unmatched_ends()[0].key), (1, None));
}

#[test]
fn velocity_with_14_bits() {
    music!(music, one(vec![
        ch(0, 0xB0, 88, 5), ch(0, 0xB1, 7, 1), ch(0, 0x90, 60, 1), ch(1, 0x90, 61, 127),
        ch(2, 0xB0, 88, 127), ch(2, 0x80, 60, 127), ch(3, 0xB1, 88, 9), ch(3, 0x80, 61, 3),
    ]));
    let notes = music.notes().all();
    // 1 * 128 + 5, and 127 * 128 without a prefix of its own.
    assert_eq!(notes.iter().map(|note| note.velocity.unwrap().bits14().get()).collect::<Vec<_>>(), [133, 16_256]);
    assert_eq!((notes[1].velocity.unwrap().low, notes[0].end.unwrap().release.unwrap().bits14().get()), (None, 0x3FFF));
    assert_eq!(notes[1].end.unwrap().release.unwrap().low, None);
}

#[test]
fn damaged_low_bits() {
    let bad = |level| Event::new(at(0), 0..0, level, What::Damaged(DamageReason::DataByteAbove127, vec![0xB0, 88, 200])).unwrap();
    for (level, expected) in [(Level::Exact, Level::Repaired), (Level::Repaired, Level::Repaired), (Level::Uncertain, Level::Uncertain)] {
        // It takes the place of the 5 before it, and counts for the next note only.
        music!(music, one(vec![ch(0, 0xB0, 88, 5), bad(level), ch(0, 0x90, 60, 1), ch(0, 0x90, 61, 1), ch(1, 0x80, 60, 0), ch(1, 0x80, 61, 0)]));
        let notes: Vec<_> = music.notes().all().iter().map(|note| (note.velocity.unwrap().low, note.level)).collect();
        assert_eq!(notes, [(None, expected), (None, Level::Exact)]);
        // For an end likewise.
        music!(music, one(vec![ch(0, 0x90, 60, 1), bad(level), ch(0, 0x80, 60, 9)]));
        let note = music.notes().all()[0];
        assert_eq!((note.end.unwrap().release, note.level), (Some(Velocity { high: u7(9), low: None }), expected));
    }
    // Low bits behind End of Track (B7): used, but no more certain than they are themselves.
    let mut file = smf(Format::Together, vec![vec![end(0)], vec![ch(5, 0x90, 60, 1), ch(6, 0x80, 60, 0)]]);
    file.tracks[0].after_end = vec![ch(3, 0xB0, 88, 5)];
    music!(music, file);
    let note = music.notes().all()[0];
    assert_eq!((note.velocity.unwrap().low, note.level), (Some(u7(5)), Level::Uncertain));
}

#[test]
fn behind_end_of_track() {
    let mut file = one(vec![ch(0, 0x90, 60, 1), end(10)]);
    file.tracks[0].after_end = vec![ch(15, 0x80, 60, 0)];
    music!(music, file);
    assert_eq!((spans(&music), music.notes().all()[0].level), (vec![(0, Some(15))], Level::Uncertain));
    let spot = music.notes().all()[0].end.unwrap().spot;
    assert_eq!(spot, Spot { track: 0, event: 2 });
    assert_eq!(music.event(spot).unwrap().tick(), at(15));
    assert_eq!(music.events().unwrap().map(|event| event.after_end).collect::<Vec<_>>(), [false, false, true]);
    assert_eq!(music.track_ends(0).unwrap().stated, Some(at(10)));
}

#[test]
fn e7_f16_one_stream() {
    music!(music, smf(Format::Together, vec![
        vec![ch(5, 0xB0, 64, 0), ch(5, 0xB0, 65, 0), ch(9, 0xB0, 66, 0)],
        vec![],
        vec![ch(0, 0xB0, 67, 0), ch(5, 0xB0, 68, 0), ch(6, 0xB0, 69, 0)],
    ]));
    let order: Vec<_> = music.events().unwrap().map(|event| (event.tick.at, event.spot.track, event.spot.event)).collect();
    assert_eq!(order, [(0, 2, 0), (5, 0, 0), (5, 0, 1), (5, 2, 1), (6, 2, 2), (9, 0, 2)]);
    // 48 ticks of 96 at 120 a minute are 250 ms.
    music!(music, one(vec![end(48)]));
    assert_eq!(music.events().unwrap().next().unwrap().time.unwrap().as_millis(), 250);
}

#[test]
fn the_stream_against_a_plain_sort() {
    let mut state = 7_u64;
    let mut random = |below: u64| { state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1); (state >> 33) % below };
    for tracks in [1, 2, 3, 7, 40] {
        let mut list = vec![];
        for _ in 0..tracks {
            let (mut tick, mut events) = (0, vec![]);
            for _ in 0..random(60) { tick += random(4); events.push(ch(tick, 0x90, 60, 1)); }
            list.push(events);
        }
        let mut expected: Vec<_> = list.iter().enumerate().flat_map(|(t, events)| events.iter().enumerate().map(move |(n, e)| (e.tick().at, t, n))).collect();
        expected.sort();
        music!(music, smf(Format::Together, list));
        let order: Vec<_> = music.events().unwrap().map(|event| (event.tick.at, event.spot.track, event.spot.event)).collect();
        assert_eq!(order, expected);
    }
}

#[test]
fn ticks_that_go_back() {
    music!(music, one(vec![ch(10, 0x90, 60, 1), ch(4, 0x80, 60, 0), ch(12, 0x90, 60, 1)]));
    let ticks: Vec<_> = music.events().unwrap().map(|event| event.tick).collect();
    assert_eq!(ticks, [at(10), Tick { at: 10, certain: false }, at(12)]);
    assert_eq!(spans(&music), [(10, Some(10)), (12, None)]);
}

#[test]
fn window() {
    music!(music, one(vec![
        ch(0, 0x90, 60, 1), ch(0, 0x90, 61, 1), ch(10, 0x80, 60, 0), ch(10, 0x90, 62, 1), ch(10, 0x80, 62, 0),
        ch(15, 0x90, 63, 1), ch(20, 0x90, 64, 1), ch(30, 0x80, 63, 0), ch(30, 0x80, 64, 0),
    ]));
    let keys = |from, to| music.notes().in_window(from, to).map(|note| note.key.unwrap().get()).collect::<Vec<_>>();
    // 60 ends at 10, 61 has no end, 62 has length 0, 64 begins at 20.
    assert_eq!(keys(10, 20), [61, 62, 63]);
    assert_eq!((keys(9, 10), keys(20, 21), keys(30, 99)), (vec![60, 61], vec![61, 63, 64], vec![61]));
}

#[test]
fn f10_channel_prefix() {
    let text = |tick, letter: u8| event(tick, What::Text(TextKind::Text, vec![letter]));
    let prefix = |channel| event(0, What::Meta(Meta::ChannelPrefix(Channel::new(channel).unwrap())));
    music!(music, one(vec![
        text(0, b'a'), prefix(3), text(0, b'b'), event(0, What::SysEx(vec![0xF7])), text(0, b'c'), prefix(4), text(0, b'd'),
        ch(1, 0x90, 60, 1), text(1, b'e'), prefix(5), damaged(1, DamageReason::ChannelPrefix, &[0xFF, 0x20, 1, 16]), text(1, b'f'),
    ]));
    let texts = music.texts(None).unwrap();
    let channels: Vec<_> = texts.iter().map(|text| (text.content.bytes[0], text.channel.map(Channel::get))).collect();
    assert_eq!(channels, [(b'a', None), (b'b', Some(3)), (b'c', Some(3)), (b'd', Some(4)), (b'e', None), (b'f', None)]);
    let sysex = music.events().unwrap().nth(3).unwrap();
    assert_eq!(sysex.channel().map(Channel::get), Some(3));
}

#[test]
fn f10_a_short_prefix_ends_the_one_before() {
    let text = |letter: u8| event(0, What::Text(TextKind::Text, vec![letter]));
    let prefix = || event(0, What::Meta(Meta::ChannelPrefix(Channel::new(3).unwrap())));
    let short = |kind| damaged(0, DamageReason::MetaTooShort, &[0xFF, kind, 0]);
    music!(music, one(vec![prefix(), text(b'a'), short(0x59), text(b'b'), short(0x20), text(b'c')]));
    let channels: Vec<_> = music.texts(None).unwrap().iter().map(|text| text.channel.map(Channel::get)).collect();
    assert_eq!(channels, [Some(3), Some(3), None]);
}

#[test]
fn f11_port_and_prefix_with_surplus_bytes() {
    let longer = |meta| event(0, What::MetaLonger(meta, vec![7]));
    let text = event(0, What::Text(TextKind::Text, vec![b'a']));
    let prefix = Meta::ChannelPrefix(Channel::new(3).unwrap());
    music!(music, one(vec![longer(Meta::Port(2)), longer(prefix), text, ch(0, 0x90, 60, 1), ch(1, 0x80, 60, 0)]));
    assert_eq!(music.texts(None).unwrap()[0].channel.map(Channel::get), Some(3));
    let note = music.notes().all()[0];
    assert_eq!((note.port, note.level), (Some(2), Level::Exact));
}

#[test]
fn a_million_open_notes() {
    const COUNT: u64 = 1_000_000;
    let on = (0..COUNT).map(|tick| ch(tick, 0x90, 60, 1));
    let off = (0..COUNT).map(|tick| ch(COUNT + tick, 0x80, 60, 0));
    music!(music, one(on.chain(off).collect()));
    assert_eq!(music.notes().all().len(), 1_000_000);
    assert!(music.notes().all().iter().all(|note| note.length() == Some(COUNT) && note.overlaps));
    // Every key of every channel, never ended.
    let on = (0..COUNT).map(|n| ch(n, 0x90 | u8::try_from(n >> 7 & 15).unwrap(), u8::try_from(n & 127).unwrap(), 1));
    music!(music, one(on.collect()));
    assert!(music.notes().all().len() == 1_000_000 && music.notes().all().iter().all(|note| note.end.is_none()));
}

#[test]
fn nothing_at_all() {
    assert_eq!(smf(Format::Patterns, vec![]).music().unwrap().len(), 0);
    music!(music, smf(Format::Together, vec![]));
    assert!(music.events().unwrap().next().is_none() && music.end().is_none() && music.track_ends(0).is_none());
    assert_eq!(music.state_at(9).unwrap().states().all().len(), 0);
}

#[test]
fn no_port_is_port_0() {
    let port = |port| event(0, What::Meta(Meta::Port(port)));
    let ends = |tracks| {
        let smf = smf(Format::Together, tracks);
        let music = smf.music().unwrap();
        (spans(&music[0]), music[0].notes().all()[0].port)
    };
    let start = || ch(0, 0x90, 60, 1);
    let stop = || ch(5, 0x80, 60, 0);
    assert_eq!(ends(vec![vec![start()], vec![port(0), stop()]]), (vec![(0, Some(5))], None));
    assert_eq!(ends(vec![vec![start()], vec![port(1), stop()]]), (vec![(0, None)], None));
}

#[test]
fn events_that_were_perhaps_something_else() {
    let above = |tick, bytes: &[u8]| damaged(tick, DamageReason::DataByteAbove127, bytes);
    // A Note On whose velocity cannot be read was perhaps the end of the first note.
    music!(music, one(vec![ch(0, 0x90, 60, 1), above(5, &[0x90, 60, 0xC8]), ch(9, 0xB0, 123, 0)]));
    assert_eq!(music.notes().all()[0].level, Level::Uncertain);
    music!(music, one(vec![ch(0, 0x90, 60, 1), above(5, &[0x91, 60, 0xC8]), ch(9, 0xB0, 123, 0)]));
    assert_eq!(music.notes().all()[0].level, Level::Repaired);
    // A controller whose number cannot be read was perhaps an 88 with other bits.
    music!(music, one(vec![ch(0, 0xB0, 88, 5), above(0, &[0xB0, 0xC8, 7]), ch(0, 0x90, 60, 1), ch(1, 0x80, 60, 0)]));
    let note = music.notes().all()[0];
    assert_eq!((note.velocity.unwrap().low, note.level), (Some(u7(5)), Level::Uncertain));
}

#[test]
fn a_window_without_length_is_empty() {
    music!(music, one(vec![ch(50, 0x90, 60, 1), ch(120, 0x90, 61, 1), ch(120, 0x80, 61, 0), ch(150, 0x80, 60, 0)]));
    let count = |from, to| music.notes().in_window(from, to).count();
    assert_eq!((count(100, 100), count(120, 120), count(130, 60), count(0, 0), count(u64::MAX, 0)), (0, 0, 0, 0, 0));
    assert_eq!((count(100, 101), count(120, 121)), (1, 2));
}

#[test]
fn the_last_end_is_as_certain_as_all_ends() {
    let unsure = |tick, key| Event::new(Tick { at: tick, certain: false }, 0..0, Level::Uncertain, ch(tick, 0x80, key, 0).what).unwrap();
    // An end that is not certain, at the tick of the last one and before it, where it may be the later one in truth.
    for tick in [9, 5] {
        music!(music, one(vec![ch(0, 0x90, 60, 1), ch(0, 0x90, 61, 1), unsure(tick, 60), ch(9, 0x80, 61, 0)]));
        let expected = Some(Tick { at: 9, certain: false });
        assert_eq!((music.notes().last_end(), music.track_ends(0).unwrap().last_note), (expected, expected));
    }
    music!(music, one(vec![ch(0, 0x90, 60, 1), ch(0, 0x90, 61, 1), ch(5, 0x80, 60, 0), ch(9, 0x80, 61, 0)]));
    assert_eq!((music.notes().last_end(), music.track_ends(0).unwrap().last_note), (Some(at(9)), Some(at(9))));
}

#[test]
fn many_ports_that_come_late() {
    // Each of the 256 ports begins a note before the next port is met, and ends it when all are known.
    let port = |tick, port| event(tick, What::Meta(Meta::Port(port)));
    let starts = (0..=255_u8).flat_map(|number| [port(u64::from(number), number), ch(u64::from(number), 0x9F, 127, 1)]);
    let ends = (0..=255_u8).flat_map(|number| [port(1000 + u64::from(number), number), ch(1000 + u64::from(number), 0x8F, 127, 0)]);
    music!(music, one(starts.chain(ends).collect()));
    assert!(music.notes().all().len() == 256 && music.notes().findings().is_empty());
    assert!(music.notes().all().iter().all(|note| note.length() == Some(1000)));
}

#[test]
fn the_single_music() {
    let note = || vec![ch(0, 0x90, 60, 1), ch(9, 0x80, 60, 0)];
    let single = |format, tracks| smf(format, tracks).single_music().map(|music| spans(&music));
    for format in [Format::Single, Format::Together, Format::Patterns] {
        assert_eq!(single(format, vec![note()]), Ok(vec![(0, Some(9))]));
    }
    assert_eq!(single(Format::Together, vec![note(), note()]), Ok(vec![(0, Some(9)); 2]));
    assert_eq!(single(Format::Together, vec![]), Ok(vec![]));
    // Format 2: each track is a piece.
    assert_eq!(single(Format::Patterns, vec![note(), note()]), Err(NoMusic::NotSingle));
    assert_eq!(single(Format::Patterns, vec![]), Err(NoMusic::NotSingle));
}
