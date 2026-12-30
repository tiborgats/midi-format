//! `.syx` files: specification, section 6.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

use midi_format::{
    live::{ByteStream, Live, StreamFault, SysExEnd, syx::{self, Piece, PieceKind, Short, Syx, WriteFault}},
    message::{ChannelMessage, system::SystemMessage},
    value::U7,
};

/// The pieces as pairs of their bytes and what they are.
fn pieces(syx: &Syx) -> Vec<(std::ops::Range<usize>, &PieceKind)> {
    syx.pieces.iter().map(|piece| (piece.bytes.clone(), &piece.kind)).collect()
}

/// Every byte lies in exactly one piece.
fn check_account(syx: &Syx, size: usize) {
    let mut end = 0;
    for piece in &syx.pieces {
        assert!(piece.bytes.start == end && piece.bytes.end > end, "{syx:?}");
        end = piece.bytes.end;
    }
    assert_eq!(end, size, "{syx:?}");
}

#[test]
fn whole_messages() {
    let file = [0xF0, 0x7D, 1, 0xF7, 0xF0, 0xF7, 0xF0, 0x7E, 0x7F, 9, 1, 0xF7];
    let syx = syx::read(&file).unwrap();
    assert_eq!(syx.messages().collect::<Vec<_>>(), [&[0x7D, 1][..], &[], &[0x7E, 0x7F, 9, 1]]);
    assert_eq!(pieces(&syx)[1], (4..6, &PieceKind::SysEx(vec![])));
    assert!(syx.is_exact() && syx.faults().next().is_none());
    check_account(&syx, file.len());
    assert_eq!(syx::write(syx.messages()).unwrap(), file);
    // A clock inside does not belong into a file, though the message is whole.
    let clock = syx::read(&[0xF0, 1, 0xF8, 0xF7]).unwrap();
    assert!(!clock.is_exact() && clock.faults().next().is_none());
    let empty = syx::read(&[]).unwrap();
    assert!(empty.is_exact() && empty.pieces.is_empty());
}

#[test]
fn everything_that_does_not_belong_there() {
    let note = ChannelMessage::from_parts(0x90, U7::new(60).unwrap(), U7::new(64).unwrap()).unwrap();
    let clock = Short::System(SystemMessage::Clock);
    let file = [
        1, 0xF8, 2, // data without a status, a clock among them
        0xF0, 3, 0xF8, 4, 0xF7, // whole, with a clock inside
        0xF8, // a clock between
        0x90, 60, 0xF8, 64, 60, 64, // two notes, the second by running status, a clock in the first
        0xF0, 5, // without its end
        0x90, 60, // without its velocity
        0xF6, 0xF7, 0xF9, 7, // a tune request, an end of nothing, a byte without a meaning, data
        0xF0, 6, 0xF8, // the file ends inside
    ];
    let syx = syx::read(&file).unwrap();
    assert_eq!(pieces(&syx), [
        (0..3, &PieceKind::NoStatus),
        (3..8, &PieceKind::SysEx(vec![3, 4])),
        (8..9, &PieceKind::Other(clock)),
        (9..13, &PieceKind::Other(Short::Channel(note))),
        (13..15, &PieceKind::Other(Short::Channel(note))),
        (15..17, &PieceKind::Cut(vec![5])),
        (17..19, &PieceKind::Unfinished),
        (19..20, &PieceKind::Other(Short::System(SystemMessage::TuneRequest))),
        (20..21, &PieceKind::Other(Short::Raw(0xF7))),
        (21..22, &PieceKind::Other(Short::Raw(0xF9))),
        (22..23, &PieceKind::NoStatus),
        (23..26, &PieceKind::Cut(vec![6])),
    ]);
    assert_eq!(syx.inside, [(1, clock), (5, clock), (11, clock), (25, clock)]);
    let faults: Vec<_> = syx.faults().collect();
    use StreamFault::{NoStatus, SysExCut, Unfinished};
    assert_eq!(faults, [(0..3, NoStatus), (15..17, SysExCut), (17..19, Unfinished), (22..23, NoStatus), (23..26, SysExCut)]);
    assert!(!syx.is_exact());
    assert_eq!(syx.messages().collect::<Vec<_>>(), [[3, 4]]);
}

#[test]
fn a_file_that_ends_in_a_message() {
    for (file, kind) in [(&[0x90][..], PieceKind::Unfinished), (&[0xF2, 1], PieceKind::Unfinished), (&[0xF0], PieceKind::Cut(vec![])), (&[9, 9], PieceKind::NoStatus)] {
        assert_eq!(pieces(&syx::read(file).unwrap()), [(0..file.len(), &kind)]);
    }
}

#[test]
fn written_messages() {
    let written = syx::write([&[0xF0, 1, 0xF7][..], &[2, 3], &[4, 0xF7]]).unwrap();
    assert_eq!(written, [0xF0, 1, 0xF7, 0xF0, 2, 3, 0xF7, 0xF0, 4, 0xF7]);
    assert_eq!(syx::write([&[1][..], &[2, 0xF8, 3]]), Err(WriteFault::StatusByte { message: 1 }));
    assert_eq!(syx::write([&[0xF0, 1, 0xF7, 0xF0, 2, 0xF7][..]]), Err(WriteFault::StatusByte { message: 0 }));
    assert_eq!(syx::write([]).unwrap(), []);
    let fault = WriteFault::StatusByte { message: 137 };
    assert_eq!(fault.to_string(), "message 137: System Exclusive data contains a byte above 127 (0x7F)");
}

/// What a stream or a file holds, in the order in which it ends.
#[derive(Debug, PartialEq)]
enum Held {
    Short(Short),
    SysEx(Vec<u8>),
    Fault(StreamFault),
}

fn by_stream(bytes: &[u8]) -> Vec<Held> {
    let (mut held, mut data, mut stream) = (Vec::new(), Vec::new(), ByteStream::new());
    let mut take = |live: Live<'_>| match live {
        Live::Channel(message) => held.push(Held::Short(Short::Channel(message))),
        Live::System(message) => held.push(Held::Short(Short::System(message))),
        Live::Raw(byte) => held.push(Held::Short(Short::Raw(byte))),
        Live::Fault(fault) => held.push(Held::Fault(fault)),
        Live::SysEx(part) => {
            data.extend(part.bytes);
            if part.end != SysExEnd::GoesOn { held.push(Held::SysEx(std::mem::take(&mut data))); }
        }
    };
    for piece in bytes.chunks(5) { stream.read(piece, &mut take); }
    stream.end_of_message(&mut take);
    held
}

fn by_file(syx: Syx) -> Vec<Held> {
    // Each with its place: a fault without a status at the first of its bytes, all else at the last.
    let mut placed: Vec<(usize, Held)> = syx.inside.into_iter().map(|(at, short)| (at, Held::Short(short))).collect();
    for Piece { bytes, kind, .. } in syx.pieces {
        let last = bytes.end - 1;
        match kind {
            PieceKind::SysEx(data) => placed.push((last, Held::SysEx(data))),
            PieceKind::Cut(data) => placed.extend([(last, Held::SysEx(data)), (last, Held::Fault(StreamFault::SysExCut))]),
            PieceKind::Other(short) => placed.push((last, Held::Short(short))),
            PieceKind::Unfinished => placed.push((last, Held::Fault(StreamFault::Unfinished))),
            PieceKind::NoStatus => placed.push((bytes.start, Held::Fault(StreamFault::NoStatus))),
            other => panic!("{other:?}"),
        }
    }
    placed.sort_by_key(|(at, _)| *at);
    placed.into_iter().map(|(_, held)| held).collect()
}

#[test]
fn file_and_stream_say_the_same() {
    let mut seed = 5_u64;
    let mut below = |end: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % end
    };
    for _ in 0..2000 {
        let file: Vec<u8> = (0..below(200)).map(|_| u8::try_from(match below(6) {
            0 => 0x80 + below(128),
            1 => [0xF0, 0xF7][below(2) as usize],
            _ => below(128),
        }).unwrap()).collect();
        let syx = syx::read(&file).unwrap();
        check_account(&syx, file.len());
        assert_eq!(by_file(syx), by_stream(&file), "{file:02X?}");
    }
}
