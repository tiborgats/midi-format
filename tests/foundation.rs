#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]
use midi_format::{bytes::{Cursor, Number, NumberFault}, habit::{Habit, Habits}, live::PacketStream, message::ChannelMessage, read::ReadOptions, report::Level, smf::{Event, Meta, Tempo, Tick, What, edit::Difference, write::{At, EventPlace, Refusal, Why}}, value::{Channel, Group, OutOfRange, U7, U14}};

#[test]
fn sizes() {
    assert!(size_of::<ChannelMessage>() <= 8);
    assert!(size_of::<Event>() <= 48, "{}", size_of::<Event>());
}

#[test]
fn numbers_of_the_standard() {
    // RP-001 page 2, smf.md section 1: all twelve.
    for (value, bytes) in [(0, &[0][..]), (0x40, &[0x40]), (0x7F, &[0x7F]), (0x80, &[0x81, 0]), (0x2000, &[0xC0, 0]), (0x3FFF, &[0xFF, 0x7F]), (0x4000, &[0x81, 0x80, 0]),
        (0x10_0000, &[0xC0, 0x80, 0]), (0x1F_FFFF, &[0xFF, 0xFF, 0x7F]), (0x20_0000, &[0x81, 0x80, 0x80, 0]), (0x800_0000, &[0xC0, 0x80, 0x80, 0]), (0xFFF_FFFF, &[0xFF, 0xFF, 0xFF, 0x7F])] {
        let mut c = Cursor::new(bytes, 7);
        assert_eq!(c.number(), Ok(Number { value, len: bytes.len() as u32 }));
        assert_eq!((c.at(), c.is_empty()), (7 + bytes.len() as u32, true));
    }
}

#[test]
fn numbers_out_of_the_ordinary() {
    let read = |b: &[u8]| Cursor::new(b, 0).number();
    assert_eq!(read(&[0x80, 0x80, 0x80, 0x80, 0x80, 5]), Ok(Number { value: 5, len: 6 }));
    assert_eq!(read(&[0x81, 0x80, 0x80, 0x80, 0]), Err(NumberFault::TooLarge));
    // Large in the middle, small at the end: still too large.
    assert_eq!(read(&[0x81, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 3]), Err(NumberFault::TooLarge));
    assert_eq!(read(&[]), Err(NumberFault::Cut));
    assert_eq!(read(&[0xFF, 0xFF]), Err(NumberFault::Cut));
}

#[test]
fn cursor_stays_at_the_end() {
    let mut c = Cursor::new(&[1, 2, 3], u32::MAX - 1);
    assert_eq!(c.be32(), None);
    assert_eq!(c.take(usize::MAX), None);
    assert_eq!(c.at(), u32::MAX - 1);
    assert_eq!(c.take(3), Some(&[1, 2, 3][..]));
    assert_eq!((c.at(), c.byte(), c.peek()), (u32::MAX, None, None));
}

#[test]
fn values() {
    assert!(U7::new(127).is_some() && U7::new(128).is_none() && U14::new(0x4000).is_none() && Channel::new(16).is_none());
    for v in 0..=0x3FFF { let v = U14::new(v).unwrap(); assert_eq!(U14::from_parts(v.high(), v.low()), v); }
    assert_eq!((Channel::from_number(0), Channel::from_number(17)), (None, None));
    for n in 1..=16 { assert_eq!(Channel::from_number(n).unwrap().number(), n); }
    for v in 0..=255_u8 {
        let above = |most: u8| OutOfRange { value: v.into(), most: most.into() };
        assert_eq!((U7::try_from(v), Channel::try_from(v), Group::try_from(v)), (U7::new(v).ok_or(above(127)), Channel::new(v).ok_or(above(15)), Group::new(v).ok_or(above(15))));
    }
    assert_eq!((U14::try_from(0x3FFF), U14::try_from(0x4000)), (Ok(U14::MAX), Err(OutOfRange { value: 0x4000, most: 0x3FFF })));
}

#[test]
fn channel_messages_come_back() {
    for status in 0..=255_u8 {
        let n = ChannelMessage::data_len(status);
        assert_eq!(n.is_some(), (0x80..0xF0).contains(&status));
        for (a, b) in [(0, 0), (60, 100), (127, 127), (1, 64)] {
            let (a, b) = (U7::new(a).unwrap(), U7::new(b).unwrap());
            let m = ChannelMessage::from_parts(status, a, b);
            assert_eq!(m.is_some(), n.is_some());
            if let Some(m) = m { assert_eq!((m.status(), m.data()), (status, (a, (n == Some(2)).then_some(b)))); assert!(!(m.is_note_start() && m.is_note_end())); }
        }
    }
}

#[test]
fn the_same_message_on_another_channel() {
    for status in 0x80..0xF0 {
        let message = ChannelMessage::from_parts(status, U7::new(60).unwrap(), U7::new(100).unwrap()).unwrap();
        for channel in (0..16).filter_map(Channel::new) {
            let moved = message.with_channel(channel);
            assert_eq!((moved.channel, moved.kind), (channel, message.kind));
            assert_eq!((moved.status(), moved.data()), (status & 0xF0 | channel.get(), message.data()));
        }
    }
}

#[test]
fn marks_of_an_event() {
    let end = || What::Meta(Meta::EndOfTrack);
    for level in [Level::Exact, Level::Repaired, Level::Uncertain, Level::Lost] { for certain in [true, false] { for at in [0, 1, Tick::MAX] {
        let mut e = Event::new(Tick { at, certain }, 3..9, level, end()).unwrap();
        assert_eq!((e.tick(), e.level(), e.bytes()), (Tick { at, certain }, level, 3..9));
        e.worsen(Level::Uncertain); e.doubt_time();
        assert_eq!((e.tick(), e.level()), (Tick { at, certain: false }, level.max(Level::Uncertain)));
    } } }
    assert!(Event::new(Tick { at: Tick::MAX + 1, certain: true }, 0..0, Level::Exact, end()).is_none());
    assert!(Tempo::new(0).is_none() && Tempo::new(0x100_0000).is_none());
    for micros in [1, 500_000, 0xFF_FFFF] { assert_eq!(Tempo::new(micros).unwrap().micros().get(), micros); }
    assert_eq!(Tempo::DEFAULT.micros().get(), 500_000);
}

#[test]
fn habits_are_apart() {
    for one in Habit::ALL.iter().copied() { for other in Habit::ALL.iter().copied() { assert_eq!(Habits::NONE.with(one).contains(other), one == other); }
        assert_eq!(Habits::NONE.with(one).without(one), Habits::NONE); }
}

#[test]
fn sets_of_habits() {
    assert_eq!(Habit::ALL.iter().fold(Habits::NONE, |set, habit| set.with(*habit)), Habits::ALL);
    assert!(Habits::ALL.iter().eq(Habit::ALL.iter().copied()) && Habits::NONE.iter().next().is_none());
    assert!(Habits::NONE.is_empty() && Habit::ALL.iter().all(|habit| !Habits::NONE.with(*habit).is_empty()));
    let (one, other) = (Habits::NONE.with(Habit::LooseBytes).with(Habit::StatusInSysEx), Habits::NONE.with(Habit::StatusInSysEx).with(Habit::TrackLengthWrong));
    assert_eq!(one.intersection(other), Habits::NONE.with(Habit::StatusInSysEx));
    // In the order of the list, not in that in which they were added.
    assert_eq!(one.iter().collect::<Vec<_>>(), [Habit::StatusInSysEx, Habit::LooseBytes]);
}

#[test]
fn options_one_by_one() {
    let options = ReadOptions::new(9).with_accept(Habits::ALL).with_most_memory(7);
    assert_eq!((options.largest, options.accept, options.most_memory), (9, Habits::ALL, Some(7)));
    assert_eq!(ReadOptions::new(1).with_accept(Habits::ALL).with_most_memory(7).with_largest(9), options);
}

#[test]
fn order_and_ends_the_wrong_way_round() {
    let seven = |value| U7::new(value).unwrap();
    assert_eq!([3, 7, 12].map(|value| seven(value).clamp(seven(5), seven(9))), [5, 7, 9].map(seven));
    // The library's own `clamp` would panic here. The lower end first, then the upper: the upper it is.
    assert_eq!([3, 7, 12].map(|value| seven(value).clamp(seven(9), seven(5))), [5; 3].map(seven));
    let places = |track| [0, 9].map(|event| EventPlace { track, event });
    let ats = [vec![At::File, At::Track(0), At::Track(1)], [places(0), places(1)].concat().into_iter().map(At::Event).collect(), places(0).map(At::AfterEnd).into(), vec![At::Chunk(0), At::Chunk(1), At::RiffBlock(0)]].concat();
    assert!(ats.windows(2).all(|pair| pair[0] < pair[1] && pair[1].cmp(&pair[0]).is_gt() && pair[0].clamp(pair[1], pair[0]) == pair[0]));
    assert!([Level::Exact, Level::Repaired, Level::Uncertain, Level::Lost].is_sorted_by(|one, next| one < next));
}

#[test]
fn faults_of_bytes_and_packets_as_errors() {
    use std::{collections::HashSet, error::Error};
    let errors: [Box<dyn Error>; 3] = [Box::new(NumberFault::Cut), Box::new(NumberFault::TooLarge), Box::new(Difference::Format)];
    assert_eq!(errors[0].to_string(), "unexpected end of input inside variable-length quantity (VLQ)");
    assert_eq!(errors[1].to_string(), "variable-length quantity (VLQ) exceeds 0x0FFFFFFF");
    let mut stream = PacketStream::new();
    let mut cut = |words: &[u32]| {
        stream.read(words, |_| panic!("no whole packet"));
        let cut: Box<dyn Error> = Box::new(stream.end_of_transfer().unwrap_err());
        cut.to_string()
    };
    assert_eq!(cut(&[0x4090_3C00]), "incomplete UMP packet (received 1 of 2 words)");
    assert_eq!(cut(&[0xF000_0000, 0, 0]), "incomplete UMP packet (received 3 of 4 words)");
    let refusal = Refusal { at: At::File, why: Why::NoTrack };
    assert_eq!(HashSet::from([refusal, refusal]).len(), 1);
    assert_eq!(HashSet::from([NumberFault::Cut, NumberFault::Cut]).len(), 1);
    assert_eq!(HashSet::from([Number { value: 1, len: 1 }, Number { value: 1, len: 2 }]).len(), 2);
}

/// The names at the root of the crate are those of the modules.
#[test]
fn the_names_at_the_root() {
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x04\0\xFF\x2F\0";
    let reading: midi_format::Reading = midi_format::read(bytes, &midi_format::ReadOptions::new(100)).unwrap();
    assert!(reading.report.accepts(midi_format::Level::Exact));
    let midi_format::Content::Standard(smf) = reading.content else { panic!("a clip") };
    assert_eq!(smf, midi_format::read::read(bytes, &ReadOptions::new(100)).unwrap().into_standard().unwrap());
}
