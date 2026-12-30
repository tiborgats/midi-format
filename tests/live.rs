//! Messages as they come and go on a connection. The rules are those of messages-midi1.md section 1 and of the
//! specification, 7.1 and 7.2.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

use midi_format::{
    live::{
        ByteStream, ByteWriter, CutPacket, Live, Message, NotOneMessage, PacketStream, SendFault, Sounding, Still, StreamFault,
        SysExEnd, SysExPart, from_bytes,
    },
    message::{
        ChannelKind, ChannelMessage,
        packet::{Attribute, Packet, Voice2, Voice2Kind},
        system::{QuarterFrame, SystemMessage},
    },
    value::{Channel, Group, U7, U14},
};
#[cfg(feature = "alloc")]
use midi_format::{
    live::{Joined, SysExBuffer},
    message::{
        sysex::{Manufacturer, SysEx},
        universal::{GeneralMidi, Universal, UniversalMessage},
    },
    read::{Content, ReadOptions, read},
    smf::What,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
};

thread_local! { static TAKEN: Cell<usize> = const { Cell::new(0) }; }

/// Counts what each thread takes, so that tests beside this one do not count.
struct Counting;

#[global_allocator]
static ALLOCATOR: Counting = Counting;

// SAFETY: hands all calls on to the system's allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TAKEN.with(|taken| taken.set(taken.get() + 1));
        // SAFETY: the caller keeps the rules of this function, which are the same.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(pointer, layout) }
    }
}

fn allocations(work: impl FnOnce()) -> usize {
    let before = TAKEN.get();
    work();
    TAKEN.get() - before
}

fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

fn channel(value: u8) -> Channel {
    Channel::new(value).unwrap()
}

/// What a stream said, System Exclusive data byte by byte, so that the cutting into parts does not show.
#[derive(Clone, Debug, PartialEq)]
enum Said {
    Message(Vec<u8>),
    Raw(u8),
    Open,
    Data(u8),
    Complete,
    Cut,
    Fault(StreamFault),
}

fn say(live: Live<'_>, said: &mut Vec<Said>) {
    match live {
        Live::Channel(message) => said.push(Said::Message(message.to_bytes().as_slice().to_vec())),
        Live::System(message) => said.push(Said::Message(message.to_bytes().as_slice().to_vec())),
        Live::Raw(byte) => said.push(Said::Raw(byte)),
        Live::Fault(fault) => said.push(Said::Fault(fault)),
        Live::SysEx(part) => {
            said.extend(part.first.then_some(Said::Open));
            said.extend(part.bytes.iter().map(|byte| Said::Data(*byte)));
            said.extend(match part.end {
                SysExEnd::GoesOn => None,
                SysExEnd::Complete => Some(Said::Complete),
                SysExEnd::Cut => Some(Said::Cut),
            });
        }
    }
}

fn hear<'a>(pieces: impl IntoIterator<Item = &'a [u8]>) -> Vec<Said> {
    let (mut stream, mut said) = (ByteStream::new(), Vec::new());
    for piece in pieces {
        stream.read(piece, |live| say(live, &mut said));
    }
    said
}

/// The rules once more, written as plainly as they can be: the other side of the comparison.
fn by_the_rules(bytes: &[u8]) -> Vec<Said> {
    let mut said = Vec::new();
    let (mut status, mut begun, mut in_sysex, mut lost) = (None, None::<Vec<u8>>, false, false);
    for &byte in bytes {
        if byte >= 0xF8 {
            said.push(if matches!(byte, 0xF9 | 0xFD) { Said::Raw(byte) } else { Said::Message(vec![byte]) });
        } else if byte >= 0x80 {
            (status, lost) = (None, false);
            if std::mem::take(&mut in_sysex) {
                if byte == 0xF7 {
                    said.push(Said::Complete);
                    continue;
                }
                said.extend([Said::Cut, Said::Fault(StreamFault::SysExCut)]);
            }
            if begun.take().is_some() {
                said.push(Said::Fault(StreamFault::Unfinished));
            }
            match byte {
                0xF0 => {
                    in_sysex = true;
                    said.push(Said::Open);
                }
                0xF4 | 0xF5 | 0xF7 => said.push(Said::Raw(byte)),
                0xF6 => said.push(Said::Message(vec![byte])),
                _ => (status, begun) = (Some(byte), Some(vec![byte])),
            }
        } else if in_sysex {
            said.push(Said::Data(byte));
        } else if let Some(running) = status {
            let mut message = begun.take().unwrap_or(vec![running]);
            message.push(byte);
            if message.len() == length(running) {
                said.push(Said::Message(message));
                status = status.filter(|status| *status < 0xF0);
            } else {
                begun = Some(message);
            }
        } else if !std::mem::replace(&mut lost, true) {
            said.push(Said::Fault(StreamFault::NoStatus));
        }
    }
    said
}

/// messages-midi1.md, tables of sections 2 and 6.
fn length(status: u8) -> usize {
    match status {
        0xC0..=0xDF | 0xF1 | 0xF3 => 2,
        0xF4..=0xF7 => 1,
        _ => 3,
    }
}

/// Every message of the tables in sections 2, 6 and 7 with a length of its own, on every channel.
fn table() -> Vec<(Live<'static>, Vec<u8>)> {
    let (a, b) = (u7(0x12), u7(0x34));
    let mut rows = Vec::new();
    for number in 0..16 {
        let kinds = [
            (ChannelKind::NoteOff { key: a, velocity: b }, vec![0x80 | number, 0x12, 0x34]),
            (ChannelKind::NoteOn { key: a, velocity: b }, vec![0x90 | number, 0x12, 0x34]),
            (ChannelKind::NoteOn { key: a, velocity: u7(0) }, vec![0x90 | number, 0x12, 0]),
            (ChannelKind::KeyPressure { key: a, pressure: b }, vec![0xA0 | number, 0x12, 0x34]),
            (ChannelKind::Control { controller: a, value: b }, vec![0xB0 | number, 0x12, 0x34]),
            (ChannelKind::Control { controller: u7(123), value: u7(0) }, vec![0xB0 | number, 123, 0]),
            (ChannelKind::Program { program: a }, vec![0xC0 | number, 0x12]),
            (ChannelKind::ChannelPressure { pressure: a }, vec![0xD0 | number, 0x12]),
            (ChannelKind::PitchBend { bend: U14::new(0x34 * 128 + 0x12).unwrap() }, vec![0xE0 | number, 0x12, 0x34]),
        ];
        rows.extend(kinds.map(|(kind, bytes)| (Live::Channel(ChannelMessage { channel: channel(number), kind }), bytes)));
    }
    rows.extend([
        (Live::System(SystemMessage::QuarterFrame(QuarterFrame::new(1, 2).unwrap())), vec![0xF1, 0x12]),
        (Live::System(SystemMessage::SongPosition(U14::new(0x34 * 128 + 0x12).unwrap())), vec![0xF2, 0x12, 0x34]),
        (Live::System(SystemMessage::SongSelect(a)), vec![0xF3, 0x12]),
        (Live::Raw(0xF4), vec![0xF4]),
        (Live::Raw(0xF5), vec![0xF5]),
        (Live::System(SystemMessage::TuneRequest), vec![0xF6]),
        (Live::Raw(0xF7), vec![0xF7]),
    ]);
    rows.extend(real_time());
    rows
}

fn real_time() -> [(Live<'static>, Vec<u8>); 8] {
    [
        (Live::System(SystemMessage::Clock), vec![0xF8]),
        (Live::Raw(0xF9), vec![0xF9]),
        (Live::System(SystemMessage::Start), vec![0xFA]),
        (Live::System(SystemMessage::Continue), vec![0xFB]),
        (Live::System(SystemMessage::Stop), vec![0xFC]),
        (Live::Raw(0xFD), vec![0xFD]),
        (Live::System(SystemMessage::ActiveSensing), vec![0xFE]),
        (Live::System(SystemMessage::Reset), vec![0xFF]),
    ]
}

/// The messages of the table and two System Exclusive ones, as bytes.
fn messages() -> Vec<Vec<u8>> {
    let sysex = [vec![0xF0, 0x7E, 0x7F, 9, 1, 0xF7], vec![0xF0, 0xF7]];
    table().into_iter().map(|(_, bytes)| bytes).chain(sysex).collect()
}

/// Each result with the number of the byte, counted from 1, that brought it.
fn byte_by_byte(bytes: &[u8]) -> Vec<(usize, Live<'_>)> {
    let (mut stream, mut given) = (ByteStream::new(), Vec::new());
    for (at, byte) in bytes.chunks(1).enumerate() {
        stream.read(byte, |live| given.push((at + 1, live)));
    }
    given
}

struct Random(u64);

impl Random {
    fn below(&mut self, end: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % end
    }

    fn byte(&mut self, end: u64) -> u8 {
        u8::try_from(self.below(end)).unwrap()
    }

    /// Data bytes mostly, and every kind of status byte.
    fn stream(&mut self, len: usize) -> Vec<u8> {
        let one = |random: &mut Self| match random.below(12) {
            0 => 0x80 | random.byte(0x70),
            1 => 0xF0 | random.byte(16),
            2 => [0xF0, 0xF7, 0xF8][random.below(3) as usize],
            _ => random.byte(128),
        };
        (0..len).map(|_| one(self)).collect()
    }
}

#[test]
fn each_message_comes_with_its_last_byte() {
    for (message, bytes) in table() {
        assert_eq!(byte_by_byte(&bytes), [(bytes.len(), message)], "{bytes:02X?}");
        let mut whole = Vec::new();
        ByteStream::new().read(&bytes, |live| whole.push(live));
        assert_eq!(whole, [message]);
        // Nothing is held back for what follows, and nothing depends on what went before.
        for (next, more) in table() {
            let both = [bytes.as_slice(), &more].concat();
            assert_eq!(byte_by_byte(&both), [(bytes.len(), message), (both.len(), next)], "{both:02X?}");
        }
    }
}

#[test]
fn running_status() {
    let on = |key, velocity| Live::Channel(ChannelMessage { channel: channel(2), kind: ChannelKind::NoteOn { key: u7(key), velocity: u7(velocity) } });
    let program = |program| Live::Channel(ChannelMessage { channel: channel(0), kind: ChannelKind::Program { program: u7(program) } });
    let clock = Live::System(SystemMessage::Clock);
    assert_eq!(byte_by_byte(&[0x92, 60, 64, 60, 0, 0xF8, 61, 1]), [(3, on(60, 64)), (5, on(60, 0)), (6, clock), (8, on(61, 1))]);
    assert_eq!(byte_by_byte(&[0xC0, 1, 2, 3]), [(2, program(1)), (3, program(2)), (4, program(3))]);
    // All from F0 to F7 end it, the real-time bytes do not.
    for (_, common) in table().into_iter().filter(|(_, bytes)| (0xF1..=0xF7).contains(&bytes[0])) {
        let said = hear([[&[0x92, 60, 64], common.as_slice(), &[60, 0, 1]].concat().as_slice()]);
        assert_eq!((said.len(), said.last()), (3, Some(&Said::Fault(StreamFault::NoStatus))), "{common:02X?}");
    }
    let said = hear([[0x92, 60, 64, 0xF0, 1, 0xF7, 60, 0].as_slice()]);
    assert_eq!(said.last(), Some(&Said::Fault(StreamFault::NoStatus)));
    for (_, byte) in real_time() {
        assert_eq!(hear([[&[0x92, 60, 64], byte.as_slice(), &[60, 0]].concat().as_slice()]).last(), Some(&Said::Message(vec![0x92, 60, 0])));
    }
}

#[test]
fn cut_at_every_place() {
    for bytes in messages() {
        let whole = hear([bytes.as_slice()]);
        assert_eq!(whole, by_the_rules(&bytes));
        for first in 0..=bytes.len() {
            for second in first..=bytes.len() {
                assert_eq!(hear([&bytes[..first], &bytes[first..second], &bytes[second..]]), whole, "{bytes:02X?} at {first}, {second}");
            }
        }
    }
}

#[test]
fn real_time_bytes_at_every_place() {
    for bytes in messages() {
        let whole = hear([bytes.as_slice()]);
        for (_, real) in real_time() {
            let alone = hear([real.as_slice()]);
            for at in 0..=bytes.len() {
                let mixed = [&bytes[..at], &real, &bytes[at..]].concat();
                let mut said = hear([mixed.as_slice()]);
                assert_eq!(said, hear(mixed.chunks(1)));
                // It comes at once: behind it stands what the bytes behind it brought.
                let place = hear([&bytes[..at]]).len();
                assert_eq!(said.splice(place..=place, []).collect::<Vec<_>>(), alone, "{mixed:02X?}");
                assert_eq!(said, whole, "{mixed:02X?}");
            }
        }
    }
}

#[test]
fn every_status_byte_in_the_middle() {
    for bytes in messages().iter().filter(|bytes| bytes.len() > 1) {
        for at in 1..bytes.len() {
            for status in 0x80..=0xF7 {
                let mixed = [&bytes[..at], &[status]].concat();
                let given = byte_by_byte(&mixed);
                let mut last: Vec<Live<'_>> = given.iter().filter(|(place, _)| *place == at + 1).map(|(_, live)| *live).collect();
                let part = |end| Live::SysEx(SysExPart { bytes: &[], first: false, end });
                if bytes[0] != 0xF0 {
                    assert_eq!(last.remove(0), Live::Fault(StreamFault::Unfinished), "{mixed:02X?}");
                } else if status == 0xF7 {
                    assert_eq!(last, [part(SysExEnd::Complete)]);
                    continue;
                } else {
                    assert_eq!((last.remove(0), last.remove(0)), (part(SysExEnd::Cut), Live::Fault(StreamFault::SysExCut)), "{mixed:02X?}");
                }
                // What the byte says itself.
                match status {
                    0xF0 => assert_eq!(last, [Live::SysEx(SysExPart { bytes: &[], first: true, end: SysExEnd::GoesOn })]),
                    0xF6 => assert_eq!(last, [Live::System(SystemMessage::TuneRequest)]),
                    0xF4 | 0xF5 | 0xF7 => assert_eq!(last, [Live::Raw(status)]),
                    _ => assert_eq!(last, []),
                }
                // Nothing of the dropped message goes into the next.
                let next = [&mixed[..], &bytes[1..], &[0x90, 1, 2]].concat();
                assert_eq!(hear([next.as_slice()]).last(), Some(&Said::Message(vec![0x90, 1, 2])));
                assert_eq!(hear([next.as_slice()]), by_the_rules(&next));
            }
        }
    }
}

#[test]
fn joined_in_the_middle() {
    let lost = Said::Fault(StreamFault::NoStatus);
    // One fault for the whole run, at its first byte, whatever real-time bytes stand in it.
    let bytes = [64, 60, 0xF8, 1, 2, 3, 0x90, 60, 64];
    let given = byte_by_byte(&bytes);
    assert_eq!(given[..2], [(1, Live::Fault(StreamFault::NoStatus)), (3, Live::System(SystemMessage::Clock))]);
    assert_eq!((given.len(), given[2].0), (3, 9));
    // Each run has its own; inside a System Exclusive message its end is a raw byte.
    assert_eq!(hear([[1, 0xF6, 2, 3].as_slice()]), [lost.clone(), Said::Message(vec![0xF6]), lost.clone()]);
    assert_eq!(hear([[1, 2, 0xF7, 0xC0, 5].as_slice()]), [lost, Said::Raw(0xF7), Said::Message(vec![0xC0, 5])]);
}

#[test]
fn parts_of_a_sysex() {
    let parts = |pieces: &[&'static [u8]]| {
        let (mut stream, mut parts) = (ByteStream::new(), Vec::new());
        for piece in pieces {
            stream.read(piece, |live| if let Live::SysEx(part) = live { parts.push((part.bytes, part.first, part.end)) });
        }
        parts
    };
    use SysExEnd::{Complete, Cut, GoesOn};
    assert_eq!(parts(&[&[0xF0, 1, 2, 0xF7]]), [(&[1, 2][..], true, Complete)]);
    // One for each stretch between real-time bytes and ends of pieces.
    assert_eq!(parts(&[&[0xF0, 1, 0xF8, 0xF8, 2], &[3], &[], &[4, 0xF7]]), [(&[1][..], true, GoesOn), (&[2], false, GoesOn), (&[3], false, GoesOn), (&[4], false, Complete)]);
    // F0 and F7 alone.
    assert_eq!(parts(&[&[0xF0], &[1], &[0xF7]]), [(&[][..], true, GoesOn), (&[1], false, GoesOn), (&[], false, Complete)]);
    assert_eq!(parts(&[&[0xF0, 0xF8, 0xF7]]), [(&[][..], true, GoesOn), (&[], false, Complete)]);
    assert_eq!(parts(&[&[0xF0, 0xF7]]), [(&[][..], true, Complete)]);
    assert_eq!(parts(&[&[0xF0, 1, 0xF0, 2, 0x90]]), [(&[1][..], true, Cut), (&[2], true, Cut)]);
}

#[test]
fn end_of_message_at_every_place() {
    for bytes in messages() {
        for at in 0..=bytes.len() {
            let (mut stream, mut before, mut said) = (ByteStream::new(), Vec::new(), Vec::new());
            stream.read(&bytes[..at], |live| say(live, &mut before));
            stream.end_of_message(|live| say(live, &mut said));
            let expected: &[Said] = match (at, bytes[0]) {
                (0, _) => &[],
                (at, _) if at == bytes.len() => &[],
                (_, 0xF0) => &[Said::Cut, Said::Fault(StreamFault::SysExCut)],
                _ => &[Said::Fault(StreamFault::Unfinished)],
            };
            assert_eq!(said, expected, "{bytes:02X?} at {at}");
            // The next message is whole, and lends nothing to the one that was cut short.
            said.clear();
            stream.end_of_message(|live| say(live, &mut said));
            stream.read(&[0x91, 60, 64], |live| say(live, &mut said));
            assert_eq!(said, [Said::Message(vec![0x91, 60, 64])]);
        }
    }
    // Data behind the end of an unfinished message has no status; behind a whole one running status holds.
    for (piece, fault) in [(&[0x90, 60][..], true), (&[0x90, 60, 64], false)] {
        let (mut stream, mut said) = (ByteStream::new(), Vec::new());
        stream.read(piece, |_| {});
        stream.end_of_message(|_| {});
        stream.read(&[61, 65], |live| say(live, &mut said));
        assert_eq!(said, [if fault { Said::Fault(StreamFault::NoStatus) } else { Said::Message(vec![0x90, 61, 65]) }]);
    }
}

#[test]
fn reset() {
    for bytes in messages() {
        for at in 0..=bytes.len() {
            let mut stream = ByteStream::new();
            stream.read(&bytes[..at], |_| {});
            stream.reset();
            assert_eq!(stream, ByteStream::new());
        }
    }
}

#[test]
fn random_streams() {
    let mut random = Random(1);
    let mut total = 0;
    while total < 1_000_000 {
        let len = random.below(3000) as usize;
        let bytes = random.stream(len);
        total += len;
        let whole = hear([bytes.as_slice()]);
        assert_eq!(whole, by_the_rules(&bytes));
        let (mut pieces, mut rest) = (Vec::new(), bytes.as_slice());
        while !rest.is_empty() {
            let (piece, behind) = rest.split_at((random.below(9) as usize).min(rest.len()));
            pieces.push(piece);
            rest = behind;
        }
        assert_eq!(hear(pieces), whole);
    }
}

#[test]
fn a_million_short_streams() {
    let mut random = Random(5);
    for _ in 0..1_000_000 {
        let len = random.below(24) as usize;
        let bytes = random.stream(len);
        let (one, two) = bytes.split_at(random.below(len as u64 + 1) as usize);
        assert_eq!(hear([one, two]), by_the_rules(&bytes));
    }
}

#[test]
fn a_run_of_data_ends_with_the_message() {
    let (mut stream, mut faults) = (ByteStream::new(), 0);
    for byte in [5, 6] {
        stream.read(&[byte], |live| faults += u8::from(live == Live::Fault(StreamFault::NoStatus)));
    }
    assert_eq!(faults, 1);
    stream.end_of_message(|_| {});
    stream.read(&[7], |live| faults += u8::from(live == Live::Fault(StreamFault::NoStatus)));
    assert_eq!(faults, 2);
}

#[test]
fn no_memory_and_few_results() {
    let mut random = Random(2);
    let bytes = random.stream(200_000);
    let words: Vec<u32> = (0..50_000).map(|_| u32::from_be_bytes([random.byte(256), random.byte(256), 0, 0])).collect();
    let (mut stream, mut most, mut packets) = (ByteStream::new(), 0, 0);
    #[cfg(feature = "alloc")]
    let mut buffer = SysExBuffer::new(5).unwrap();
    let mut sounding = Sounding::new();
    let mut writer = ByteWriter::with_running_status(3);
    let taken = allocations(|| {
        for piece in bytes.chunks(1).chain(bytes.chunks(7)).chain([bytes.as_slice()]) {
            let mut results = 0;
            stream.read(piece, |live| {
                results += 1;
                match live {
                    #[cfg(feature = "alloc")]
                    Live::SysEx(part) => { std::hint::black_box(buffer.join(part)); }
                    Live::Channel(message) => {
                        sounding.sent(message);
                        std::hint::black_box(writer.channel(message).unwrap());
                    }
                    _ => {}
                }
            });
            if piece.len() == 1 { most = most.max(results); }
        }
        stream.end_of_message(|_| {});
        sounding.end_all(|still| { std::hint::black_box(still.message()); });
        for piece in words.chunks(3) { PacketStream::new().read(piece, |_| packets += 1); }
        for one in bytes.chunks(3) { let _ = std::hint::black_box(from_bytes(one)); }
    });
    assert_eq!((taken, most), (0, 3));
    assert!(packets > 0);
    assert!(allocations(|| drop(std::hint::black_box(vec![1]))) > 0, "the counting works");
}

#[test]
fn sizes_and_threads() {
    fn goes_to_another_thread<T: Copy + Send + 'static>() {}
    goes_to_another_thread::<ChannelMessage>();
    goes_to_another_thread::<SystemMessage>();
    goes_to_another_thread::<StreamFault>();
    goes_to_another_thread::<Still>();
    goes_to_another_thread::<Packet>();
    const START: SystemMessage = SystemMessage::Start;
    const NOTE: ChannelMessage = match ChannelMessage::from_parts(0x90, U7::MAX, U7::MAX) { Some(message) => message, None => panic!() };
    assert_eq!((START.status(), NOTE.status()), (0xFA, 0x90));
    assert!(size_of::<ChannelMessage>() <= 8 && size_of::<SystemMessage>() <= 8);
    assert_eq!((size_of::<ByteStream>(), size_of::<ByteWriter>()), (3, 6));
    assert!(size_of::<Live<'_>>() <= 3 * size_of::<usize>() && size_of::<PacketStream>() <= 20);
    assert_eq!(size_of::<Sounding>(), 16 * 128 * 2 + 16 * 4 + 16);
}

#[cfg(feature = "alloc")]
#[test]
fn joining_parts() {
    let mut buffer = SysExBuffer::new(4).unwrap();
    let mut stream = ByteStream::new();
    // What each message came to: everything that is not "goes on".
    let mut join = |bytes: &[u8], cut: usize| {
        let mut results = Vec::new();
        for piece in bytes.chunks(cut) {
            stream.read(piece, |live| if let Live::SysEx(part) = live {
                match buffer.join(part) {
                    Joined::GoesOn => {}
                    Joined::Whole(bytes) => results.push(("whole", bytes.to_vec())),
                    Joined::Cut(bytes) => results.push(("cut", bytes.to_vec())),
                    Joined::TooLong => results.push(("too long", Vec::new())),
                    Joined::NoBeginning => results.push(("no beginning", Vec::new())),
                }
            });
        }
        results
    };
    for cut in 1..12 {
        assert_eq!(join(&[0xF0, 1, 2, 3, 4, 0xF7], cut), [("whole", vec![1, 2, 3, 4])]);
        assert_eq!(join(&[0xF0, 1, 0xF8, 2, 3, 0xF7, 0xF0, 0xF7], cut), [("whole", vec![1, 2, 3]), ("whole", vec![])]);
        // One byte too many, and many; the next is read again.
        assert_eq!(join(&[0xF0, 1, 2, 3, 4, 5, 0xF7, 0xF0, 6, 0xF7], cut), [("too long", vec![]), ("whole", vec![6])]);
        assert_eq!(join(&[0xF0, 1, 2, 3, 4, 5, 6, 7, 8, 0x90, 1, 2, 0xF0, 6, 0xF7], cut), [("too long", vec![]), ("whole", vec![6])]);
        assert_eq!(join(&[0xF0, 1, 2, 0xF0, 3, 0xF7], cut), [("cut", vec![1, 2]), ("whole", vec![3])]);
    }
    let part = |bytes, first, end| SysExPart { bytes, first, end };
    assert_eq!(buffer.join(part(&[1], false, SysExEnd::GoesOn)), Joined::NoBeginning);
    assert_eq!(buffer.join(part(&[1], false, SysExEnd::Complete)), Joined::GoesOn);
    assert_eq!(buffer.join(part(&[1], false, SysExEnd::Complete)), Joined::NoBeginning);
    // A first part behind an open message: the stream was reset between them.
    assert_eq!(buffer.join(part(&[1], true, SysExEnd::GoesOn)), Joined::GoesOn);
    assert_eq!(buffer.join(part(&[2], true, SysExEnd::Complete)), Joined::Whole(&[2]));
    let mut none = SysExBuffer::new(0).unwrap();
    assert_eq!(none.join(part(&[], true, SysExEnd::Complete)), Joined::Whole(&[]));
    assert_eq!(none.join(part(&[1], true, SysExEnd::Complete)), Joined::TooLong);
}

#[cfg(feature = "alloc")]
#[test]
fn joined_messages_can_be_read() {
    let (mut buffer, mut stream, mut read) = (SysExBuffer::new(64).unwrap(), ByteStream::new(), 0);
    // sysex.md: General MIDI 1 on, for all devices.
    for piece in [&[0xF0, 0x7E][..], &[0x7F, 9, 0xF8, 1], &[0xF7]] {
        stream.read(piece, |live| if let Live::SysEx(part) = live
            && let Joined::Whole(bytes) = buffer.join(part)
        {
            read += 1;
            assert_eq!(SysEx::split(bytes).unwrap().manufacturer, Manufacturer::UNIVERSAL_NON_REAL_TIME);
            assert_eq!(Universal::read(bytes).unwrap().message, UniversalMessage::GeneralMidi(GeneralMidi::On1));
        });
    }
    assert_eq!(read, 1);
}

/// ump.md: the number of words by Message Type.
const SIZES: [usize; 16] = [1, 1, 1, 2, 2, 4, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4];

#[test]
fn packets() {
    let mut words = Vec::new();
    let mut expected = Vec::new();
    for kind in (0..16_u32).chain((0..16).rev()) {
        let packet: Vec<u32> = (0..SIZES[kind as usize]).map(|word| if word == 0 { kind << 28 | 0x0ABC_DEF0 | kind } else { u32::MAX - kind }).collect();
        words.extend(&packet);
        expected.push((words.len(), packet));
    }
    // One word at a time: each packet comes with its last word.
    let (mut stream, mut given) = (PacketStream::new(), Vec::new());
    for (at, word) in words.chunks(1).enumerate() {
        stream.read(word, |packet| given.push((at + 1, packet.words().to_vec())));
    }
    assert_eq!(given, expected);
    for first in 0..=words.len() {
        for second in first..=words.len() {
            let (mut stream, mut given) = (PacketStream::new(), Vec::new());
            for piece in [&words[..first], &words[first..second], &words[second..]] {
                stream.read(piece, |packet| given.push(packet.words().to_vec()));
            }
            assert!(given.iter().eq(expected.iter().map(|(_, packet)| packet)), "cut at {first}, {second}");
            assert_eq!(stream.end_of_transfer(), Ok(()));
        }
    }
}

#[test]
fn packets_and_their_first_words_are_given_as_words() {
    fn words(of: &impl AsRef<[u32]>) -> &[u32] {
        of.as_ref()
    }
    let own = [0x5003_017D, 1, 2, 3];
    assert_eq!(words(&Packet::from_words(&own).unwrap().0), own);
    assert_eq!(words(&Packet::from_words(&[0x4090_3C00, 0x8000_0000, 7]).unwrap().0), [0x4090_3C00, 0x8000_0000]);
    let mut stream = PacketStream::new();
    stream.read(&own[..3], |packet| panic!("{packet:?}"));
    assert_eq!(words(&stream.end_of_transfer().unwrap_err()), &own[..3]);
}

#[test]
fn packets_without_their_end() {
    for kind in 0..16_u32 {
        let size = SIZES[kind as usize];
        for len in 0..size {
            let words: Vec<u32> = (0..len).map(|word| if word == 0 { kind << 28 } else { 7 }).collect();
            let mut stream = PacketStream::new();
            stream.read(&words, |_| panic!("{kind:X} is not whole"));
            stream.reset();
            assert_eq!(stream, PacketStream::new());
            stream.read(&words, |_| panic!("{kind:X} is not whole"));
            match stream.end_of_transfer() {
                Ok(()) => assert_eq!(len, 0),
                Err(cut) => assert_eq!(CutPacket::words(&cut), words),
            }
            // Nothing is left of it.
            let mut given = Vec::new();
            stream.read(&[0x2090_3C40], |packet| given.push(packet.words().to_vec()));
            assert_eq!(given, [[0x2090_3C40]]);
        }
    }
}

#[test]
fn one_whole_message() {
    for (live, bytes) in table() {
        let expected = match live {
            Live::Channel(message) => Ok(Message::Channel(message)),
            Live::System(message) => Ok(Message::System(message)),
            Live::Raw(0xF7) => Err(NotOneMessage::NoStatus),
            Live::Raw(byte) => Ok(Message::System(SystemMessage::from_parts(byte, U7::MIN, U7::MIN).unwrap())),
            _ => unreachable!(),
        };
        assert_eq!(from_bytes(&bytes), expected);
        if expected.is_err() { continue; }
        for zeros in 1..6 {
            assert_eq!(from_bytes(&[bytes.as_slice(), &vec![0; zeros]].concat()), expected);
            assert_eq!(from_bytes(&[bytes.as_slice(), &vec![0; zeros - 1], &[1]].concat()), Err(NotOneMessage::TooLong));
            assert_eq!(from_bytes(&[bytes.as_slice(), &vec![0; zeros - 1], &[0xF8]].concat()), Err(NotOneMessage::TooLong));
        }
        for len in 1..bytes.len() {
            assert_eq!(from_bytes(&bytes[..len]), Err(NotOneMessage::TooShort));
            let mut inside = bytes.clone();
            inside[len] = 0xF8;
            assert_eq!(from_bytes(&inside), Err(NotOneMessage::StatusInside));
        }
    }
    assert_eq!(from_bytes(&[]), Err(NotOneMessage::Empty));
    assert_eq!(from_bytes(&[0, 0, 0]), Err(NotOneMessage::NoStatus));
    assert_eq!(from_bytes(&[60, 64]), Err(NotOneMessage::NoStatus));
    assert_eq!(from_bytes(&[0xF0, 1, 0, 0xF7]), Ok(Message::SysEx(&[1, 0])));
    assert_eq!(from_bytes(&[0xF0, 1, 0xF7, 0, 0]), Ok(Message::SysEx(&[1])));
    assert_eq!(from_bytes(&[0xF0, 1, 0xF7, 0, 2]), Err(NotOneMessage::TooLong));
    assert_eq!(from_bytes(&[0xF0, 1, 0, 0]), Err(NotOneMessage::TooShort));
    assert_eq!(from_bytes(&[0xF0, 1, 0xF8, 0xF7]), Err(NotOneMessage::StatusInside));
}

#[cfg(feature = "alloc")]
#[test]
fn file_and_stream_say_the_same() {
    // Section 3 of smf.md: channel messages stand in a file as on a cable, F0 has a length behind it.
    let messages: Vec<Vec<u8>> = messages().into_iter().filter(|message| message[0] <= 0xF0).collect();
    let mut track = Vec::new();
    for message in &messages {
        track.push(0);
        track.push(message[0]);
        if message[0] == 0xF0 { track.push(u8::try_from(message.len() - 1).unwrap()); }
        track.extend(&message[1..]);
    }
    track.extend([0, 0xFF, 0x2F, 0]);
    let mut file = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk".to_vec();
    file.extend(u32::try_from(track.len()).unwrap().to_be_bytes());
    file.extend(track);
    let reading = read(&file, &ReadOptions::new(1 << 20)).unwrap();
    let Content::Standard(smf) = reading.content else { panic!() };
    let mut from_file = Vec::new();
    for event in &smf.tracks[0].events {
        match &event.what {
            What::Channel(message) => say(Live::Channel(*message), &mut from_file),
            What::SysEx(bytes) => {
                let bytes = bytes.strip_suffix(&[0xF7]).unwrap();
                say(Live::SysEx(SysExPart { bytes, first: true, end: SysExEnd::Complete }), &mut from_file);
            }
            _ => {}
        }
    }
    assert_eq!(from_file.iter().filter(|said| matches!(said, Said::Message(_) | Said::Complete)).count(), messages.len());
    assert_eq!(hear([messages.concat().as_slice()]), from_file);
}

#[test]
fn writing_and_running_status() {
    let message = |bytes: &[u8]| match from_bytes(bytes).unwrap() { Message::Channel(message) => message, _ => panic!() };
    let on = message(&[0x90, 60, 64]);
    let off = message(&[0x80, 60, 11]);
    let send = |writer: &mut ByteWriter, message| writer.channel(message).unwrap().as_slice().to_vec();
    let system = |writer: &mut ByteWriter, message| writer.system(message).unwrap().as_slice().to_vec();
    let mut plain = ByteWriter::new();
    for _ in 0..5 { assert_eq!(send(&mut plain, on), [0x90, 60, 64]); }
    // At most two in a row without a status.
    let mut writer = ByteWriter::with_running_status(2);
    let row: Vec<_> = (0..7).map(|_| send(&mut writer, on).len()).collect();
    assert_eq!(row, [3, 2, 2, 3, 2, 2, 3]);
    assert_eq!(send(&mut writer, on), [60, 64]);
    // A Note Off keeps its status and its velocity.
    assert_eq!(send(&mut writer, off), [0x80, 60, 11]);
    assert_eq!(send(&mut writer, message(&[0xC3, 5])), [0xC3, 5]);
    assert_eq!(send(&mut writer, message(&[0xC3, 6])), [6]);
    writer.refresh();
    assert_eq!(send(&mut writer, message(&[0xC3, 6])), [0xC3, 6]);
    // Real-time messages leave it as it is, but for the Reset.
    for (live, bytes) in real_time() {
        let message = match live { Live::System(message) => message, _ => SystemMessage::from_parts(bytes[0], U7::MIN, U7::MIN).unwrap() };
        writer.refresh();
        send(&mut writer, on);
        assert_eq!(system(&mut writer, message), bytes);
        assert_eq!(send(&mut writer, on).len(), if bytes == [0xFF] { 3 } else { 2 });
    }
    for common in [SystemMessage::TuneRequest, SystemMessage::SongSelect(u7(1)), SystemMessage::from_parts(0xF4, U7::MIN, U7::MIN).unwrap()] {
        send(&mut writer, on);
        system(&mut writer, common);
        assert_eq!(send(&mut writer, on).len(), 3);
    }
    let mut out = [0; 8];
    assert_eq!((writer.write(Message::SysEx(&[1, 2]), &mut out), &out[..4]), (Ok(4), &[0xF0, 1, 2, 0xF7][..]));
    assert_eq!(send(&mut writer, on).len(), 3);
}

#[test]
fn writing_into_an_open_sysex() {
    let part = |bytes, first, end| SysExPart { bytes, first, end };
    let on = ChannelMessage::from_parts(0x90, u7(60), u7(64)).unwrap();
    let mut writer = ByteWriter::with_running_status(9);
    let mut out = [0; 4];
    writer.channel(on).unwrap();
    assert_eq!(writer.sysex(part(&[1], false, SysExEnd::GoesOn), &mut out), Err(SendFault::NoSysEx));
    assert_eq!((writer.sysex(part(&[1, 2], true, SysExEnd::GoesOn), &mut out), out), (Ok(3), [0xF0, 1, 2, 0]));
    assert_eq!(writer.channel(on), Err(SendFault::SysExOpen));
    assert_eq!(writer.system(SystemMessage::TuneRequest), Err(SendFault::SysExOpen));
    assert_eq!(writer.write(on.into(), &mut out), Err(SendFault::SysExOpen));
    assert_eq!(writer.write(Message::SysEx(&[]), &mut out), Err(SendFault::SysExOpen));
    assert_eq!(writer.sysex(part(&[1], true, SysExEnd::Complete), &mut out), Err(SendFault::SysExOpen));
    assert_eq!(writer.system(SystemMessage::Clock).unwrap().as_slice(), [0xF8]);
    assert_eq!(writer.sysex(part(&[1, 0x80], false, SysExEnd::GoesOn), &mut out), Err(SendFault::StatusByte));
    assert_eq!(writer.sysex(part(&[1, 2, 3, 4], false, SysExEnd::Complete), &mut out), Err(SendFault::DoesNotFit { needed: 5 }));
    // The faults changed nothing: it is still open, and can be ended.
    assert_eq!((writer.sysex(part(&[3], false, SysExEnd::Complete), &mut out), &out[..2]), (Ok(2), &[3, 0xF7][..]));
    assert_eq!(writer.channel(on).unwrap().as_slice(), [0x90, 60, 64]);
    // Given up, without a byte.
    writer.sysex(part(&[1], true, SysExEnd::GoesOn), &mut out).unwrap();
    writer.refresh();
    assert_eq!(writer.channel(on), Err(SendFault::SysExOpen));
    assert_eq!(writer.sysex(part(&[], false, SysExEnd::Cut), &mut []), Ok(0));
    assert_eq!(writer.channel(on).unwrap().as_slice(), [0x90, 60, 64]);
    assert_eq!(SendFault::DoesNotFit { needed: 1 }.to_string(), "buffer too small for message (needs 1 byte)");
    assert_eq!(SendFault::DoesNotFit { needed: 5 }.to_string(), "buffer too small for message (needs 5 bytes)");
    // A buffer that is too small: nothing is written, and the status still counts as not sent.
    let program = ChannelMessage::from_parts(0xC0, u7(5), U7::MIN).unwrap();
    let mut small = [9];
    assert_eq!((writer.write(program.into(), &mut small), small), (Err(SendFault::DoesNotFit { needed: 2 }), [9]));
    assert_eq!((writer.write(program.into(), &mut out), &out[..2]), (Ok(2), &[0xC0, 5][..]));
    assert_eq!((writer.write(program.into(), &mut small), small), (Ok(1), [5]));
}

#[test]
fn written_messages_are_read_again() {
    let mut random = Random(3);
    let table: Vec<_> = table().into_iter().filter(|(_, bytes)| bytes[0] != 0xF7).collect();
    for most in [0, 1, 2, 7, u16::MAX] {
        let (mut writer, mut bytes, mut sent) = (ByteWriter::with_running_status(most), Vec::new(), Vec::new());
        let (mut kind, mut expected_bare) = (0, 0);
        for _ in 0..20_000 {
            let mut out = [0; 32];
            if random.below(20) == 0 { writer.refresh(); }
            if random.below(10) == 0 {
                // A System Exclusive message in parts, with real-time messages between them.
                let parts = random.below(4) + 1;
                sent.push(Said::Open);
                for number in 0..parts {
                    let data: Vec<u8> = (0..random.below(9)).map(|_| random.byte(128)).collect();
                    let end = if number + 1 == parts { SysExEnd::Complete } else { SysExEnd::GoesOn };
                    let size = writer.sysex(SysExPart { bytes: &data, first: number == 0, end }, &mut out).unwrap();
                    bytes.extend(&out[..size]);
                    sent.extend(data.into_iter().map(Said::Data));
                    if end == SysExEnd::GoesOn {
                        bytes.extend(writer.system(SystemMessage::Clock).unwrap().as_slice());
                        sent.push(Said::Message(vec![0xF8]));
                    }
                }
                sent.push(Said::Complete);
                continue;
            }
            // The same kind several times, so that running status has something to leave out.
            if random.below(4) == 0 { kind = random.below(table.len() as u64) as usize; }
            let (live, plain) = &table[kind];
            let message = from_bytes(plain).unwrap();
            let size = writer.write(message, &mut out).unwrap();
            if size < plain.len() { expected_bare += 1; }
            bytes.extend(&out[..size]);
            say(*live, &mut sent);
        }
        assert_eq!(hear([bytes.as_slice()]), sent);
        assert_eq!(expected_bare > 0, most > 0);
    }
}

#[test]
fn what_still_sounds() {
    let message = |status: u8, first, second| ChannelMessage::from_parts(status, u7(first), u7(second)).unwrap();
    let (mut sounding, mut only_three, mut other) = (Sounding::new(), Sounding::new(), Sounding::new());
    assert!(sounding.is_silent());
    for (status, first, second) in [
        // Two equal notes, one with a pressure and an end that is a Note On.
        (0x90, 60, 64), (0x90, 60, 1), (0x91, 62, 5), (0xA1, 62, 5), (0x91, 62, 0), (0x91, 64, 5), (0x81, 64, 5),
        // A Note Off without a note is no debt.
        (0x83, 60, 0), (0x93, 60, 7),
        (0xB0, 64, 127), (0xB0, 66, 1), (0xB0, 67, 127), (0xB0, 67, 0), (0xB2, 69, 64), (0xB0, 65, 127), (0xB0, 68, 127), (0xB0, 7, 100),
        // A receiver may ignore it, and the pedal still holds.
        (0xB0, 123, 0), (0xB0, 121, 0),
    ] {
        for each in [&mut sounding, &mut only_three, &mut other] { each.sent(message(status, first, second)); }
    }
    assert_eq!((sounding.notes(channel(0), u7(60)), sounding.notes(channel(1), u7(62)), sounding.notes(channel(3), u7(60))), (2, 0, 1));
    assert!(sounding.is_down(channel(0), u7(64)) && sounding.is_down(channel(0), u7(66)) && !sounding.is_down(channel(0), u7(67)) && !sounding.is_down(channel(0), u7(65)));
    let mut ends = Vec::new();
    only_three.end_channel(channel(3), |still| ends.push(still.message()));
    assert_eq!(ends, [message(0x93, 60, 0)]);
    assert_eq!((only_three.notes(channel(3), u7(60)), only_three.notes(channel(0), u7(60))), (0, 2));
    let mut ends = Vec::new();
    sounding.end_all(|still| ends.push(still));
    let bytes: Vec<_> = ends.iter().map(|still| still.message().to_bytes().as_slice().to_vec()).collect();
    assert_eq!(bytes, [[0x90, 60, 0], [0x90, 60, 0], [0xB0, 64, 0], [0xB0, 66, 0], [0xB2, 69, 0], [0x93, 60, 0]]);
    assert!(sounding.is_silent());
    // The messages do what they are for.
    for still in ends { other.sent(still.message()); }
    assert!(other.is_silent());
    // The bound that is told to the user.
    for _ in 0..70_000 { sounding.sent(message(0x90, 1, 1)); }
    assert_eq!(sounding.notes(channel(0), u7(1)), u16::MAX);
    // What was not counted is not missed at the end.
    for left in (0..u16::MAX).rev() {
        assert!(!sounding.is_silent());
        sounding.sent(message(0x80, 1, 1));
        assert_eq!(sounding.notes(channel(0), u7(1)), left);
    }
    assert!(sounding.is_silent());
}

#[test]
fn what_still_sounds_after_a_panic_of_the_caller() {
    let on = |status, key| ChannelMessage::from_parts(status, u7(key), u7(1)).unwrap();
    let mut sounding = Sounding::new();
    for (status, key) in [(0x90, 60), (0x90, 64), (0x91, 62)] {
        sounding.sent(on(status, key));
    }
    let stopped = catch_unwind(AssertUnwindSafe(|| sounding.end_all(|_| panic!("the caller stops at the first note"))));
    assert!(stopped.is_err());
    // The first note was given, the others were not and can still be ended.
    assert!(!sounding.is_silent());
    let mut ends = Vec::new();
    sounding.end_all(|still| ends.push(still));
    assert_eq!(ends, [Still::Note { channel: channel(0), key: u7(64) }, Still::Note { channel: channel(1), key: u7(62) }]);
    assert!(sounding.is_silent());
}

#[test]
fn what_still_sounds_in_packets() {
    let group = Group::new(3).unwrap();
    let voice = |kind| Voice2 { group, channel: channel(5), kind };
    let mut sounding = Sounding::new();
    // Velocity 0 begins a note in MIDI 2.0 (ump.md).
    sounding.sent_voice2(voice(Voice2Kind::NoteOn { key: u7(60), velocity: 0, attribute: Attribute::None }));
    sounding.sent_voice2(voice(Voice2Kind::NoteOn { key: u7(61), velocity: 9, attribute: Attribute::None }));
    sounding.sent_voice2(voice(Voice2Kind::NoteOff { key: u7(61), velocity: 0, attribute: Attribute::None }));
    sounding.sent_voice2(voice(Voice2Kind::Control { controller: u7(64), value: 1 }));
    let mut ends = Vec::new();
    sounding.end_all(|still| ends.push(still.voice2(group)));
    assert_eq!(ends, [
        voice(Voice2Kind::NoteOff { key: u7(60), velocity: 0x8000, attribute: Attribute::None }),
        voice(Voice2Kind::Control { controller: u7(64), value: 0 }),
    ]);
    assert!(sounding.is_silent());
    // What it gives ends all that sounds, and a pedal comes up again.
    sounding.sent_voice2(voice(Voice2Kind::NoteOn { key: u7(60), velocity: 0, attribute: Attribute::None }));
    sounding.sent_voice2(voice(Voice2Kind::Control { controller: u7(64), value: u32::MAX }));
    for end in ends {
        sounding.sent_voice2(end);
    }
    assert!(sounding.is_silent());
}
