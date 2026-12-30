#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]
//! One row for each row of the tables in docs/research/standard/ump.md. The words are worked out by
//! hand from the tables, and from the figures of M2-104 1.1.2 where a table gives no place.

use std::num::{NonZeroU8, NonZeroU16, NonZeroU32};

use midi_format::{
    message::{ChannelKind, ChannelMessage, packet::*, system::{QuarterFrame, SystemMessage}},
    scale::Pitch,
    value::{Channel, Group, U7, U14},
};

fn group(n: u8) -> Group { Group::new(n).unwrap() }
fn channel(n: u8) -> Channel { Channel::new(n).unwrap() }
fn u4(n: u8) -> U4 { U4::new(n).unwrap() }
fn u7(n: u8) -> U7 { U7::new(n).unwrap() }
fn u14(n: u16) -> U14 { U14::new(n).unwrap() }

/// The packet of exactly these words.
fn packet(words: &[u32]) -> Packet {
    let (packet, size) = Packet::from_words(words).unwrap();
    assert_eq!((size, packet.size(), packet.words()), (words.len(), words.len(), words));
    packet
}

/// The words say this, this is written as the words, and no reserved bit is set.
fn both(words: &[u32], message: PacketMessage, name: &str) {
    let packet = packet(words);
    assert_eq!(packet.message(), message, "{packet:?}");
    assert_eq!(message.packet(), packet);
    assert_eq!(packet.reserved_bits(), [0; 4]);
    assert_eq!(message.name(), Some(name));
}

fn reserved(words: &[u32]) {
    let packet = packet(words);
    assert_eq!(packet.message(), PacketMessage::Reserved(packet));
    assert_eq!((packet.message().packet(), packet.message().name()), (packet, None));
}

fn damaged(words: &[u32]) {
    let packet = packet(words);
    assert_eq!(packet.message(), PacketMessage::Damaged(packet));
    assert_eq!((packet.message().packet(), packet.message().name()), (packet, None));
}

/// The words say this although these reserved bits are set, and the packet still holds them.
fn with_reserved_bits(words: &[u32], message: PacketMessage, bits: [u32; 4]) {
    let packet = packet(words);
    assert_eq!((packet.message(), packet.reserved_bits()), (message, bits));
}

// Section 1

#[test]
fn sizes_of_all_types() {
    for (message_type, size) in [(0x0, 1), (0x1, 1), (0x2, 1), (0x3, 2), (0x4, 2), (0x5, 4), (0x6, 1), (0x7, 1), (0x8, 2), (0x9, 2), (0xA, 2), (0xB, 3), (0xC, 3), (0xD, 4), (0xE, 4), (0xF, 4)] {
        let words = [u32::from(message_type) << 28 | 0x0ABC_DEF1, 1, 2, 3, 4];
        for given in 0..5 {
            let read = Packet::from_words(&words[..given]);
            assert_eq!(read.is_some(), given >= size);
            if let Some((packet, taken)) = read {
                assert_eq!((packet.words(), taken, packet.message_type()), (&words[..size], size, u4(message_type)));
                let has_group = matches!(message_type, 1..=5 | 0xD);
                assert_eq!(packet.group(), has_group.then_some(group(0xA)));
            }
        }
    }
    assert!(size_of::<Packet>() <= 16);
}

#[test]
fn reserved_types() {
    for message_type in [0x6_u32, 0x7] { reserved(&[message_type << 28 | 0x0FFF_FFFF]); }
    for message_type in [0x8_u32, 0x9, 0xA] { reserved(&[message_type << 28 | 0x0123_4567, 0x89AB_CDEF]); }
    for message_type in [0xB_u32, 0xC] { reserved(&[message_type << 28, 0xFFFF_FFFF, 1]); }
    reserved(&[0xE000_0000, 0, 0xFFFF_FFFF, 1]);
}

// Section 2

#[test]
fn utility() {
    let row = |word, message, name| both(&[word], PacketMessage::Utility(message), name);
    row(0x0000_0000, Utility::Noop, "NOOP");
    row(0x0010_1234, Utility::JrClock(0x1234), "JR Clock");
    row(0x0020_FFFF, Utility::JrTimestamp(0xFFFF), "JR Timestamp");
    row(0x0030_01E0, Utility::TicksPerQuarter(NonZeroU16::new(480)), "Delta Clockstamp Ticks Per Quarter Note");
    row(0x0030_0000, Utility::TicksPerQuarter(None), "Delta Clockstamp Ticks Per Quarter Note");
    row(0x0040_0060, Utility::DeltaClockstamp(U20::new(96).unwrap()), "Delta Clockstamp");
    row(0x004F_FFFF, Utility::DeltaClockstamp(U20::new(1_048_575).unwrap()), "Delta Clockstamp");
    assert_eq!(U20::new(1_048_576), None);
    for status in 0x5..=0xF { reserved(&[status << 20 | 0x000A_BCDE]); }
    with_reserved_bits(&[0x0F1F_1234], PacketMessage::Utility(Utility::JrClock(0x1234)), [0x0F0F_0000, 0, 0, 0]);
    with_reserved_bits(&[0x0000_0001], PacketMessage::Utility(Utility::Noop), [1, 0, 0, 0]);
}

// Section 3

#[test]
fn system() {
    let row = |word, kind, name| both(&[word], PacketMessage::System(System { group: group(3), message: kind }), name);
    // 0nnndddd = 0 011 0101
    row(0x13F1_3500, SystemMessage::QuarterFrame(QuarterFrame::new(3, 5).unwrap()), "MIDI Time Code");
    // 1000 = 7 * 128 + 104, the low part first
    row(0x13F2_6807, SystemMessage::SongPosition(u14(1000)), "Song Position Pointer");
    row(0x13F3_7F00, SystemMessage::SongSelect(u7(127)), "Song Select");
    row(0x13F6_0000, SystemMessage::TuneRequest, "Tune Request");
    row(0x13F8_0000, SystemMessage::Clock, "Timing Clock");
    row(0x13FA_0000, SystemMessage::Start, "Start");
    row(0x13FB_0000, SystemMessage::Continue, "Continue");
    row(0x13FC_0000, SystemMessage::Stop, "Stop");
    row(0x13FE_0000, SystemMessage::ActiveSensing, "Active Sensing");
    row(0x13FF_0000, SystemMessage::Reset, "Reset");
    for status in (0x00..=0xF0).chain([0xF4, 0xF5, 0xF7, 0xF9, 0xFD]) { reserved(&[0x1300_0000 | status << 16 | 0x1234]); }
    for word in [0x13F1_8000, 0x13F2_8000, 0x13F2_0080, 0x13F3_FF00] { damaged(&[word]); }
    let kind = SystemMessage::Clock;
    with_reserved_bits(&[0x13F8_0102], PacketMessage::System(System { group: group(3), message: kind }), [0x0102, 0, 0, 0]);
}

// Section 4

#[test]
fn channel_messages_of_midi_1() {
    let message = |kind| PacketMessage::Voice1(Voice1 { group: group(15), message: ChannelMessage { channel: channel(9), kind } });
    let row = |word, kind, name| both(&[word], message(kind), name);
    row(0x2F89_3C40, ChannelKind::NoteOff { key: u7(60), velocity: u7(64) }, "Note Off");
    row(0x2F99_3C00, ChannelKind::NoteOn { key: u7(60), velocity: u7(0) }, "Note On");
    row(0x2FA9_3C01, ChannelKind::KeyPressure { key: u7(60), pressure: u7(1) }, "Poly Pressure");
    row(0x2FB9_407F, ChannelKind::Control { controller: u7(64), value: u7(127) }, "Control Change");
    row(0x2FC9_0500, ChannelKind::Program { program: u7(5) }, "Program Change");
    row(0x2FD9_6400, ChannelKind::ChannelPressure { pressure: u7(100) }, "Channel Pressure");
    row(0x2FE9_0040, ChannelKind::PitchBend { bend: u14(8192) }, "Pitch Bend");
    for opcode in [0, 1, 2, 3, 4, 5, 6, 7, 0xF] { reserved(&[0x2F09_FFFF | opcode << 20]); }
    with_reserved_bits(&[0x2F99_BCC0], message(ChannelKind::NoteOn { key: u7(60), velocity: u7(64) }), [0x8080, 0, 0, 0]);
    with_reserved_bits(&[0x2FC9_0507], message(ChannelKind::Program { program: u7(5) }), [0x0007, 0, 0, 0]);
}

// Section 5

#[test]
fn channel_messages_of_midi_2() {
    let message = |kind| PacketMessage::Voice2(Voice2 { group: group(1), channel: channel(2), kind });
    let row = |words: [u32; 2], kind, name| both(&words, message(kind), name);
    let (key, value) = (u7(0x3C), 0x1234_5678);
    row([0x4102_3C03, value], Voice2Kind::RegisteredNoteControl { key, controller: NoteController::Pitch, value }, "Registered Per-Note Controller");
    row([0x4112_3CFF, value], Voice2Kind::AssignableNoteControl { key, controller: 0xFF, value }, "Assignable Per-Note Controller");
    row([0x4122_0007, value], Voice2Kind::RegisteredControl { bank: u7(0), index: u7(7), value }, "Registered Controller (RPN)");
    row([0x4132_7F7E, value], Voice2Kind::AssignableControl { bank: u7(0x7F), index: u7(0x7E), value }, "Assignable Controller (NRPN)");
    row([0x4142_0001, 0xFFFF_FFFF], Voice2Kind::RelativeRegisteredControl { bank: u7(0), index: u7(1), change: -1 }, "Relative Registered Controller (RPN)");
    row([0x4152_0102, 0x8000_0000], Voice2Kind::RelativeAssignableControl { bank: u7(1), index: u7(2), change: i32::MIN }, "Relative Assignable Controller (NRPN)");
    row([0x4162_3C00, 0x8000_0000], Voice2Kind::NotePitchBend { key, bend: 0x8000_0000 }, "Per-Note Pitch Bend");
    row([0x4182_3C00, 0x8000_0000], Voice2Kind::NoteOff { key, velocity: 0x8000, attribute: Attribute::None }, "Note Off");
    row([0x4192_3C00, 0x0000_0000], Voice2Kind::NoteOn { key, velocity: 0, attribute: Attribute::None }, "Note On");
    row([0x41A2_3C00, value], Voice2Kind::KeyPressure { key, pressure: value }, "Poly Pressure");
    row([0x41B2_4000, value], Voice2Kind::Control { controller: u7(64), value }, "Control Change");
    row([0x41C2_0000, 0x0500_0000], Voice2Kind::Program { program: u7(5), bank: None }, "Program Change");
    // The bank: high part 1, low part 2
    row([0x41C2_0001, 0x0500_0102], Voice2Kind::Program { program: u7(5), bank: Some(u14(130)) }, "Program Change");
    row([0x41D2_0000, value], Voice2Kind::ChannelPressure { pressure: value }, "Channel Pressure");
    row([0x41E2_0000, value], Voice2Kind::PitchBend { bend: value }, "Pitch Bend");
    for (flags, detach, reset) in [(0, false, false), (1, false, true), (2, true, false), (3, true, true)] {
        row([0x41F2_3C00 | flags, 0], Voice2Kind::NoteManagement { key, detach, reset }, "Per-Note Management");
    }
    reserved(&[0x4172_FFFF, 0xFFFF_FFFF]);

    with_reserved_bits(&[0x4192_BC00, 0xFFFF_0001], message(Voice2Kind::NoteOn { key, velocity: 0xFFFF, attribute: Attribute::None }), [0x8000, 1, 0, 0]);
    with_reserved_bits(&[0x41C2_0100, 0x85FF_0102], message(Voice2Kind::Program { program: u7(5), bank: None }), [0x0100, 0x80FF_0102, 0, 0]);
    with_reserved_bits(&[0x41F2_3C80, 7], message(Voice2Kind::NoteManagement { key, detach: false, reset: false }), [0x80, 7, 0, 0]);
    with_reserved_bits(&[0x41B2_C0FF, value], message(Voice2Kind::Control { controller: u7(64), value }), [0x80FF, 0, 0, 0]);
}

#[test]
fn attributes() {
    for (kind, attribute, name) in [
        (0x01, Attribute::Manufacturer(0x7900), Some("Manufacturer Specific")),
        (0x02, Attribute::Profile(0x7900), Some("Profile Specific")),
        (0x03, Attribute::Pitch(Pitch::from_7_9(0x7900)), Some("Pitch 7.9")),
        (0x04, Attribute::KeyVelocity(0x7900), Some("Key Velocity")),
        (0x05, Attribute::Reserved { kind: 0x05, value: 0x7900 }, None),
        (0x10, Attribute::Reserved { kind: 0x10, value: 0x7900 }, None),
        (0xFF, Attribute::Reserved { kind: 0xFF, value: 0x7900 }, None),
    ] {
        let message = |kind| PacketMessage::Voice2(Voice2 { group: group(0), channel: channel(0), kind });
        both(&[0x4090_3C00 | kind, 0xFFFF_7900], message(Voice2Kind::NoteOn { key: u7(60), velocity: 0xFFFF, attribute }), "Note On");
        // M2-126 8.1 defines type 4 for a Note On only.
        let at_the_end = if kind == 4 { Attribute::Reserved { kind: 4, value: 0x7900 } } else { attribute };
        both(&[0x4080_3C00 | kind, 0x0001_7900], message(Voice2Kind::NoteOff { key: u7(60), velocity: 1, attribute: at_the_end }), "Note Off");
        assert_eq!(attribute.name(), name);
    }
}

#[test]
fn note_controllers() {
    let named = [
        (1, NoteController::Modulation), (2, NoteController::Breath), (3, NoteController::Pitch), (7, NoteController::Volume), (8, NoteController::Balance),
        (10, NoteController::Pan), (11, NoteController::Expression), (0x0D, NoteController::KeyPosition), (0x0E, NoteController::HammerPosition),
        (0x0F, NoteController::DamperPosition), (70, NoteController::SoundVariation), (71, NoteController::Timbre), (72, NoteController::ReleaseTime),
        (73, NoteController::AttackTime), (74, NoteController::Brightness), (75, NoteController::DecayTime), (76, NoteController::VibratoRate),
        (77, NoteController::VibratoDepth), (78, NoteController::VibratoDelay), (79, NoteController::SoundController10), (91, NoteController::ReverbSend),
        (92, NoteController::Effects2), (93, NoteController::ChorusSend), (94, NoteController::Effects4), (95, NoteController::Effects5),
    ];
    for number in 0..=255 {
        let expected = named.iter().find(|(n, _)| *n == number).map_or(NoteController::Reserved(number), |(_, controller)| *controller);
        assert_eq!((NoteController::from_bits(number), expected.bits()), (expected, number));
        assert_eq!(expected.name().is_none(), matches!(number, 0 | 4..=6 | 9 | 12 | 16..=69 | 80..=90 | 96..=255));
    }
    assert_eq!((NoteController::DecayTime.to_string(), NoteController::Reserved(12).to_string()), ("Decay Time".into(), "reserved (0C)".into()));
}

#[test]
fn piano_controllers() {
    use PianoControl::*;
    assert_eq!(PianoControl::BANK, u7(0x41));
    let low = [Size, Type, ScaleTuning, ScaleTonic, MinimumVelocity, DynamicRange, ReverbType, LidPosition, RenderingDelay, SoundGenerator, HighestDamper];
    let high = [
        Mute, StretchTuning, UnisonWidth, PedalNoise, DamperNoise, HammerThump, KeyReleaseNoise, KeyDownNoise, HammerHardness, SoundBoardResonance,
        StringResonance, VelocityCurveOffset, FixedVelocity, ReverbSend,
    ];
    for index in 0..=127 {
        let expected = match index {
            0x00..=0x0A => low[usize::from(index)],
            0x20..=0x2D => high[usize::from(index - 0x20)],
            _ => Reserved(u7(index)),
        };
        assert_eq!((PianoControl::from_bits(u7(index)), expected.bits()), (expected, u7(index)));
    }
    let kind = Voice2Kind::RegisteredControl { bank: PianoControl::BANK, index: FixedVelocity.bits(), value: 0x8000_0000 };
    both(&[0x4020_412C, 0x8000_0000], PacketMessage::Voice2(Voice2 { group: group(0), channel: channel(0), kind }), "Registered Controller (RPN)");
}

// Section 6

#[test]
fn system_exclusive_7() {
    let message = |form, bytes: &[u8]| PacketMessage::SysEx7(SysEx7::new(group(2), form, bytes).unwrap());
    let row = |words: [u32; 2], form, bytes: &[u8]| both(&words, message(form, bytes), "System Exclusive (7-Bit)");
    row([0x3204_7E7F, 0x0901_0000], Form::Complete, &[0x7E, 0x7F, 9, 1]);
    row([0x3216_0102, 0x0304_0506], Form::Start, &[1, 2, 3, 4, 5, 6]);
    row([0x3222_0708, 0x0000_0000], Form::Continue, &[7, 8]);
    row([0x3230_0000, 0x0000_0000], Form::End, &[]);
    row([0x3231_7F00, 0x0000_0000], Form::End, &[0x7F]);
    for status in 0x4..=0xF { reserved(&[0x3206_0102 | status << 20, 0x0304_0506]); }
    for count in 0x7..=0xF { damaged(&[0x3200_0102 | count << 16, 0x0304_0506]); }
    damaged(&[0x3201_8000, 0]);
    damaged(&[0x3216_0102, 0x0304_05FF]);
    with_reserved_bits(&[0x3201_7DFF, 1], message(Form::Complete, &[0x7D]), [0xFF, 1, 0, 0]);
    assert_eq!((SysEx7::new(group(0), Form::End, &[0; 7]), SysEx7::new(group(0), Form::End, &[128])), (None, None));
}

#[test]
fn cutting_system_exclusive_7() {
    let cut = |bytes: &[u8]| SysEx7::cut(group(0), bytes).unwrap().map(|packet| [packet.words()[0], packet.words()[1]]).collect::<Vec<_>>();
    assert_eq!(cut(&[1]), [[0x3001_0100, 0]]);
    assert_eq!(cut(&[1, 2, 3, 4, 5, 6]), [[0x3006_0102, 0x0304_0506]]);
    assert_eq!(cut(&[1, 2, 3, 4, 5, 6, 7]), [[0x3016_0102, 0x0304_0506], [0x3031_0700, 0]]);
    assert_eq!(cut(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]), [[0x3016_0102, 0x0304_0506], [0x3026_0708, 0x090A_0B0C], [0x3031_0D00, 0]]);
    assert_eq!(SysEx7::cut(group(0), &[]).err(), Some(CutFault::NoManufacturer));
    assert_eq!(SysEx7::cut(group(0), &[0x7E, 0xF7]).err(), Some(CutFault::Byte));
}

// Section 7

#[test]
fn system_exclusive_8() {
    let message = |stream, part| PacketMessage::SysEx8(SysEx8 { group: group(0), stream, part });
    let row = |words: [u32; 4], stream, form, bytes: &[u8]| {
        both(&words, message(stream, SysEx8Part::Data(form, Bytes::new(bytes).unwrap())), "System Exclusive 8");
    };
    let all = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];
    // The number of bytes counts the stream id.
    row([0x5004_0500, 0x7E7F_0000, 0, 0], 5, Form::Complete, &[0x00, 0x7E, 0x7F]);
    row([0x501E_0001, 0x0203_0405, 0x0607_0809, 0x0A0B_0C0D], 0, Form::Start, &all);
    row([0x5022_07AA, 0, 0, 0], 7, Form::Continue, &[0xAA]);
    row([0x5031_0700, 0, 0, 0], 7, Form::End, &[]);
    row([0x503E_FF01, 0x0203_0405, 0x0607_0809, 0x0A0B_0C0D], 255, Form::End, &all);
    both(&[0x503F_0700, 0, 0, 0], message(7, SysEx8Part::BrokenOff), "System Exclusive 8");
    for word in [0x5000_0000, 0x5010_0000, 0x5020_0000, 0x5030_0000, 0x500F_0000, 0x501F_0000, 0x502F_0000] { damaged(&[word, 1, 2, 3]); }
    for status in [4, 5, 6, 7, 0xA, 0xB, 0xC, 0xD, 0xE, 0xF] { reserved(&[0x5001_0000 | status << 20, 1, 2, 3]); }
    with_reserved_bits(&[0x5031_0700, 0, 0, 9], message(7, SysEx8Part::Data(Form::End, Bytes::new(&[]).unwrap())), [0, 0, 0, 9]);

    let sysex8 = |form, bytes: &[u8]| SysEx8 { group: group(0), stream: 0, part: SysEx8Part::Data(form, Bytes::new(bytes).unwrap()) };
    assert_eq!(sysex8(Form::Start, &[0x80, 0x3B, 1]).manufacturer(), Some(Manufacturer16::Three(u7(0), u7(0x3B))));
    assert_eq!((sysex8(Form::Start, &[0x80]).manufacturer(), sysex8(Form::End, &[0x80, 0x3B]).manufacturer()), (None, None));
}

#[test]
fn cutting_system_exclusive_8() {
    let bytes: Vec<u8> = (1..=27).collect();
    let cut: Vec<_> = SysEx8::cut(group(0), 9, &bytes).unwrap().map(|packet| packet.words().to_vec()).collect();
    assert_eq!(cut, [
        [0x501E_0901, 0x0203_0405, 0x0607_0809, 0x0A0B_0C0D],
        [0x502E_090E, 0x0F10_1112, 0x1314_1516, 0x1718_191A],
        [0x5032_091B, 0, 0, 0],
    ]);
    assert_eq!(SysEx8::cut(group(0), 0, &bytes[..13]).unwrap().count(), 1);
    assert_eq!(SysEx8::cut(group(0), 0, &[0]).err(), Some(CutFault::NoManufacturer));
}

#[test]
fn mixed_data_set() {
    let header = MixedHeader {
        group: group(1), set: u4(3), valid: 0x24, chunks: NonZeroU16::new(2), chunk: NonZeroU16::new(1),
        manufacturer: Manufacturer16::Three(u7(0), u7(0x3B)), device: 0xFFFF, sub1: 1, sub2: 2,
    };
    both(&[0x5183_0024, 0x0002_0001, 0x803B_FFFF, 0x0001_0002], PacketMessage::MixedHeader(header), "Mixed Data Set Header");
    let unknown = MixedHeader { chunks: None, chunk: None, ..header };
    both(&[0x5183_0024, 0x0000_0000, 0x803B_FFFF, 0x0001_0002], PacketMessage::MixedHeader(unknown), "Mixed Data Set Header");
    let payload = MixedPayload { group: group(1), set: u4(3), bytes: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14] };
    both(&[0x5193_0102, 0x0304_0506, 0x0708_090A, 0x0B0C_0D0E], PacketMessage::MixedPayload(payload), "Mixed Data Set Payload");
}

#[test]
fn cutting_a_mixed_data_set() {
    let set = MixedSet { group: group(1), set: u4(3), manufacturer: Manufacturer16::One(u7(0x7D)), device: 5, sub1: 6, sub2: 7 };
    let cut = |bytes: &[u8]| set.cut(bytes).unwrap().map(|packet| packet.words().to_vec()).collect::<Vec<_>>();
    assert_eq!(cut(&[]), [[0x5183_0010, 0x0001_0001, 0x007D_0005, 0x0006_0007]]);
    // 16 for the header, 16 for the full packet, 2 + 1 for the last
    let bytes: Vec<u8> = (1..=15).collect();
    assert_eq!(cut(&bytes), [
        [0x5183_0023, 0x0001_0001, 0x007D_0005, 0x0006_0007],
        [0x5193_0102, 0x0304_0506, 0x0708_090A, 0x0B0C_0D0E],
        [0x5193_0F00, 0, 0, 0],
    ]);
    // One byte more than 4,094 full packets: two chunks.
    let packets = cut(&[0xAA; 4_094 * 14 + 1]);
    assert_eq!(packets.len(), 1 + 4_094 + 1 + 1);
    assert_eq!((packets[0][0], packets[0][1]), (0x5183_FFF0, 0x0002_0001));
    assert_eq!((packets[4_095][0], packets[4_095][1]), (0x5183_0013, 0x0002_0002));
    assert_eq!(packets[4_096], [0x5193_AA00, 0, 0, 0]);
}

#[test]
fn manufacturer_numbers() {
    // M2-104 tables 20 and 21, the slip in the row of "imitone" left out
    for (bytes, bits) in [
        (&[0x04][..], 0x0004), (&[0x43], 0x0043), (&[0x7D], 0x007D), (&[0x7E], 0x007E), (&[0x7F], 0x007F), (&[0, 0, 0x3B], 0x803B),
        (&[0, 2, 0x1D], 0x821D), (&[0, 0x20, 0x25], 0xA025), (&[0, 0x21, 0x09], 0xA109), (&[0, 0x21, 0x32], 0xA132), (&[0, 0x7F, 0x7F], 0xFF7F),
    ] {
        let number = Manufacturer16::from_bits(bits);
        assert_eq!((number.bits(), number.bytes().unwrap().as_slice()), (bits, bytes));
        let message = [bytes, &[1, 2, 3]].concat();
        assert_eq!(Manufacturer16::from_bytes(&message), Some((number, bytes.len())));
    }
    for bits in 0..=0xFFFF { assert_eq!(Manufacturer16::from_bits(bits).bits(), bits); }
    for bits in [0x0000, 0x0080, 0x0100, 0x7FFF, 0x8080, 0xFFFF] {
        assert_eq!((Manufacturer16::from_bits(bits), Manufacturer16::Reserved(bits).bytes()), (Manufacturer16::Reserved(bits), None));
    }
    for bytes in [&[0_u8; 0][..], &[0], &[0, 1], &[0x80], &[0, 0x80, 0], &[0, 0, 0x80]] { assert_eq!(Manufacturer16::from_bytes(bytes), None); }
}

// Section 8

fn flex(address: Address, kind: FlexKind) -> PacketMessage {
    PacketMessage::Flex(Flex { group: group(4), address, kind })
}

#[test]
fn flex_setup() {
    let row = |words: [u32; 4], kind, name| both(&words, flex(Address::Group, kind), name);
    // 120 a minute: 500,000 µs = 50,000,000 * 10 ns = 0x02FAF080
    row([0xD410_0000, 0x02FA_F080, 0, 0], FlexKind::Tempo(NonZeroU32::new(50_000_000)), "Set Tempo");
    row([0xD410_0000, 0, 0, 0], FlexKind::Tempo(None), "Set Tempo");

    let meter = |numerator, denominator| FlexKind::TimeSignature(FlexTimeSignature { numerator: NonZeroU8::new(numerator), denominator, thirty_seconds: 8 });
    let eighth = Denominator::Power(NonZeroU8::new(3).unwrap());
    row([0xD410_0001, 0x0603_0800, 0, 0], meter(6, eighth), "Set Time Signature");
    row([0xD410_0001, 0x0000_0800, 0, 0], meter(0, Denominator::NotStandard), "Set Time Signature");
    assert_eq!((eighth.number(), Denominator::NotStandard.number(), Denominator::Power(NonZeroU8::new(32).unwrap()).number()), (Some(8), None, None));

    // Figure 73: 4/4; 6/8 with triplets; 5/4 as 3 + 2; 3/4 with two rows
    let click = |clocks_in_click, accents, subdivisions| FlexKind::Metronome(Metronome { clocks_in_click, accents, subdivisions });
    row([0xD410_0002, 0x1804_0000, 0, 0], click(24, [4, 0, 0], [0, 0]), "Set Metronome");
    row([0xD410_0002, 0x2402_0000, 0x0300_0000, 0], click(36, [2, 0, 0], [3, 0]), "Set Metronome");
    row([0xD410_0002, 0x1803_0200, 0x0200_0000, 0], click(24, [3, 2, 0], [2, 0]), "Set Metronome");
    row([0xD410_0002, 0x1803_0000, 0x0203_0000, 0], click(24, [3, 0, 0], [2, 3]), "Set Metronome");

    for status in [3, 4].into_iter().chain(7..=0xFF) { reserved(&[0xD410_0000 | status, 1, 2, 3]); }
    // Only texts have several parts.
    for status in [0, 1, 2, 5, 6] { for form in 1..4 { damaged(&[0xD410_0000 | form << 22 | status, 1, 2, 3]); } }
    with_reserved_bits(&[0xD410_0001, 0x0603_0801, 2, 3], flex(Address::Group, meter(6, eighth)), [0, 1, 2, 3]);
}

#[test]
fn flex_addresses() {
    let tempo = FlexKind::Tempo(None);
    for n in 0..16 { both(&[0xD400_0000 | u32::from(n) << 16, 0, 0, 0], flex(Address::Channel(channel(n)), tempo), "Set Tempo"); }
    both(&[0xD420_0000, 0, 0, 0], flex(Address::Reserved(U2::new(2).unwrap()), tempo), "Set Tempo");
    both(&[0xD430_0000, 0, 0, 0], flex(Address::Reserved(U2::new(3).unwrap()), tempo), "Set Tempo");
    with_reserved_bits(&[0xD415_0000, 0, 0, 0], flex(Address::Group, tempo), [0x0005_0000, 0, 0, 0]);
}

#[test]
fn flex_keys() {
    let key = |sharps, tonic| FlexKeySignature { sharps, tonic };
    let row = |bits: u32, key| both(&[0xD405_0005, bits << 24, 0, 0], flex(Address::Channel(channel(5)), FlexKind::KeySignature(key)), "Set Key Signature");
    let sharps = |n| Sharps::new(n).unwrap();
    // -3 = 1101
    row(0xD3, key(sharps(-3), Tonic::C));
    row(0x70, key(sharps(7), Tonic::Unknown));
    row(0x97, key(sharps(-7), Tonic::G));
    row(0x01, key(sharps(0), Tonic::A));
    row(0x88, key(Sharps::UNKNOWN, Tonic::Reserved(u4(8))));
    assert_eq!((Sharps::new(-8), Sharps::new(8), Sharps::UNKNOWN.get(), sharps(-7).get()), (None, None, None, Some(-7)));
    for (n, tonic) in [Tonic::Unknown, Tonic::A, Tonic::B, Tonic::C, Tonic::D, Tonic::E, Tonic::F, Tonic::G].into_iter().enumerate() {
        assert_eq!((tonic, tonic.bits()), (Tonic::from_bits(u4(n as u8)), u4(n as u8)));
    }
    for n in 8..16 { assert_eq!((Tonic::from_bits(u4(n)), Tonic::from_bits(u4(n)).bits()), (Tonic::Reserved(u4(n)), u4(n))); }

    // Table 12, and the major keys with the most signs: C sharp and C flat
    for (n, tonic, accidental) in [
        (1, Tonic::D, Accidental::Natural), (5, Tonic::D, Accidental::Sharp), (-4, Tonic::D, Accidental::Flat),
        (7, Tonic::C, Accidental::Sharp), (-7, Tonic::C, Accidental::Flat), (-1, Tonic::F, Accidental::Natural), (-1, Tonic::B, Accidental::Flat),
        (-7, Tonic::F, Accidental::Flat), (-6, Tonic::F, Accidental::Natural), (6, Tonic::F, Accidental::Sharp), (6, Tonic::B, Accidental::Natural),
        (0, Tonic::B, Accidental::Natural),
    ] {
        assert_eq!(key(sharps(n), tonic).accidental(), Some(accidental), "{n} {tonic}");
    }
    assert_eq!((key(Sharps::UNKNOWN, Tonic::C).accidental(), key(sharps(0), Tonic::Unknown).accidental()), (None, None));
}

#[test]
fn flex_chords() {
    let row = |words: [u32; 3], chord| both(&[0xD410_0006, words[0], words[1], words[2]], flex(Address::Group, FlexKind::Chord(chord)), "Set Chord Name");
    let change = |kind, degree| Alteration { kind, degree: u4(degree) };
    let plain = Chord {
        accidental: Accidental::Natural, tonic: Tonic::C, kind: ChordKind::Major, alterations: [Alteration::NONE; 4],
        bass: BassNote::SameAsTonic, bass_kind: ChordKind::None, bass_alterations: [Alteration::NONE; 2],
    };
    // Figure 76: B flat minor, D over F sharp, C major 7 with a raised 11th
    row([0xF207_0000, 0, 0x8000_0000], Chord { accidental: Accidental::Flat, tonic: Tonic::B, kind: ChordKind::Minor, ..plain });
    let bass = BassNote::Note { accidental: Accidental::Sharp, tonic: Tonic::F };
    row([0x0401_0000, 0, 0x1600_0000], Chord { tonic: Tonic::D, bass, ..plain });
    let alterations = [change(AlterationKind::Raise, 11), Alteration::NONE, Alteration::NONE, Alteration::NONE];
    row([0x0303_3B00, 0, 0x8000_0000], Chord { kind: ChordKind::Major7, alterations, ..plain });
    // Every field
    let full = Chord {
        accidental: Accidental::DoubleSharp, tonic: Tonic::A, kind: ChordKind::Dominant,
        alterations: [change(AlterationKind::Add, 4), change(AlterationKind::Subtract, 5), change(AlterationKind::Raise, 9), change(AlterationKind::Lower, 11)],
        bass: BassNote::Note { accidental: Accidental::DoubleFlat, tonic: Tonic::G }, bass_kind: ChordKind::Diminished,
        bass_alterations: [change(AlterationKind::Raise, 1), change(AlterationKind::Reserved(u4(15)), 15)],
    };
    row([0x210D_1425, 0x394B_0000, 0xE713_31FF], full);
    // Reserved values in every field that can have one
    let odd = Chord {
        accidental: Accidental::Reserved(u4(8)), tonic: Tonic::Reserved(u4(15)), kind: ChordKind::Reserved(0x1C),
        alterations: [change(AlterationKind::Reserved(u4(5)), 0); 4],
        bass: BassNote::Note { accidental: Accidental::Reserved(u4(3)), tonic: Tonic::Reserved(u4(9)) }, bass_kind: ChordKind::Reserved(0xFF),
        bass_alterations: [Alteration::NONE; 2],
    };
    row([0x8F1C_5050, 0x5050_0000, 0x39FF_0000], odd);
    with_reserved_bits(&[0xD410_0006, 0x0301_0000, 1, 0x8300_0000], flex(Address::Group, FlexKind::Chord(plain)), [0, 0, 1, 0x0300_0000]);
}

#[test]
fn chord_types() {
    use ChordKind::*;
    let all = [
        None, Major, Major6, Major7, Major9, Major11, Major13, Minor, Minor6, Minor7, Minor9, Minor11, Minor13, Dominant, Dominant9, Dominant11, Dominant13,
        Augmented, Augmented7, Diminished, Diminished7, HalfDiminished, MinorMajor7, Pedal, Power, Suspended2, Suspended4, Seventh4,
    ];
    assert_eq!(all.len(), 0x1C);
    for number in 0..=255 {
        let expected = all.get(usize::from(number)).copied().unwrap_or(Reserved(number));
        assert_eq!((ChordKind::from_bits(number), expected.bits()), (expected, number));
    }
}

#[test]
fn flex_texts() {
    let rows = [
        (1, 0x00, FlexText::UnknownMetadata), (1, 0x01, FlexText::ProjectName), (1, 0x02, FlexText::CompositionName), (1, 0x03, FlexText::ClipName),
        (1, 0x04, FlexText::Copyright), (1, 0x05, FlexText::Composer), (1, 0x06, FlexText::Lyricist), (1, 0x07, FlexText::Arranger),
        (1, 0x08, FlexText::Publisher), (1, 0x09, FlexText::PrimaryPerformer), (1, 0x0A, FlexText::AccompanyingPerformer),
        (1, 0x0B, FlexText::RecordingDate), (1, 0x0C, FlexText::RecordingLocation), (1, 0x0D, FlexText::PianoDescription),
        (2, 0x00, FlexText::UnknownPerformance), (2, 0x01, FlexText::Lyrics), (2, 0x02, FlexText::LyricsLanguage), (2, 0x03, FlexText::Ruby),
        (2, 0x04, FlexText::RubyLanguage),
    ];
    for bank in 1..=255_u8 { for status in 0..=255_u8 {
        let first = 0xD410_0000 | u32::from(bank) << 8 | u32::from(status);
        match rows.iter().find(|row| (row.0, row.1) == (bank, status)) {
            Some((_, _, text)) => {
                let kind = |form, bytes: &[u8]| FlexKind::Text { text: *text, form, bytes: Bytes::new(bytes).unwrap() };
                let name = text.name();
                both(&[first, 0x4142_0000, 0, 0], flex(Address::Group, kind(Form::Complete, b"AB")), name);
                both(&[first | 1 << 22, 0x4142_4344, 0x4546_4748, 0x494A_4B4C], flex(Address::Group, kind(Form::Start, b"ABCDEFGHIJKL")), name);
                both(&[first | 2 << 22, 0x4142_4344, 0x4546_4748, 0x494A_4B4C], flex(Address::Group, kind(Form::Continue, b"ABCDEFGHIJKL")), name);
                both(&[first | 3 << 22, 0x4100_0000, 0, 0], flex(Address::Group, kind(Form::End, b"A")), name);
                // A melisma
                both(&[first, 0, 0, 0], flex(Address::Group, kind(Form::Complete, b"")), name);
                // Zeros where none may be are given out.
                both(&[first | 1 << 22, 0x4100_0000, 0, 0], flex(Address::Group, kind(Form::Start, b"A\0\0\0\0\0\0\0\0\0\0\0")), name);
                both(&[first, 0x4100_4200, 0, 0], flex(Address::Group, kind(Form::Complete, b"A\0B")), name);
            }
            None => reserved(&[first, 0x4142_0000, 0, 0]),
        }
    } }
}

#[test]
fn cutting_flex_texts() {
    let cut = |text: &str| Flex::cut(group(4), Address::Channel(channel(1)), FlexText::Lyrics, text).map(|packets| packets.collect::<Vec<_>>());
    let words = |text: &str| cut(text).unwrap().iter().map(|packet| packet.words().to_vec()).collect::<Vec<_>>();
    assert_eq!(words(""), [[0xD401_0201, 0, 0, 0]]);
    assert_eq!(words("ABCDEFGHIJKL"), [[0xD401_0201, 0x4142_4344, 0x4546_4748, 0x494A_4B4C]]);
    // A letter of two bytes, C3 A1, over the border
    assert_eq!(words("ABCDEFGHIJKá"), [[0xD441_0201, 0x4142_4344, 0x4546_4748, 0x494A_4BC3], [0xD4C1_0201, 0xA100_0000, 0, 0]]);
    let long = "x".repeat(384);
    let packets = cut(&long).unwrap();
    assert_eq!(packets.len(), 32);
    let forms: Vec<u32> = packets.iter().map(|packet| packet.words()[0] >> 22 & 3).collect();
    assert_eq!((forms[0], forms[31], forms[1..31].iter().all(|form| *form == 2)), (1, 3, true));
    assert_eq!(cut(&"x".repeat(385)), Err(CutFault::TooLong));
    assert_eq!(cut("a\0"), Err(CutFault::Zero));
    assert_eq!(cut("\u{FEFF}a"), Err(CutFault::ByteOrderMark));
}

// Section 9

#[test]
fn stream() {
    let row = |words: [u32; 4], message, name| both(&words, PacketMessage::Stream(message), name);
    let filter = |bits: u32| EndpointFilter {
        info: bits & 1 != 0, identity: bits & 2 != 0, name: bits & 4 != 0, instance: bits & 8 != 0, configuration: bits & 16 != 0,
    };
    for bits in 0..32 { row([0xF000_0101, bits, 0, 0], Stream::EndpointDiscovery { major: 1, minor: 1, filter: filter(bits) }, "Endpoint Discovery"); }
    let info = EndpointInfo { major: 1, minor: 1, static_blocks: true, blocks: u7(2), midi2: true, midi1: false, receives_jr: false, sends_jr: true };
    row([0xF001_0101, 0x8200_0201, 0, 0], Stream::EndpointInfo(info), "Endpoint Info Notification");
    let info = EndpointInfo { major: 1, minor: 2, static_blocks: false, blocks: u7(32), midi2: false, midi1: true, receives_jr: true, sends_jr: false };
    row([0xF001_0102, 0x2000_0102, 0, 0], Stream::EndpointInfo(info), "Endpoint Info Notification");
    // Family: low part 1, high part 2; model: low part 3, high part 0
    let identity = DeviceIdentity { manufacturer: [u7(0), u7(0x21), u7(9)], family: u14(257), model: u14(3), revision: [u7(1), u7(0), u7(0), u7(2)] };
    row([0xF002_0000, 0x0000_2109, 0x0102_0300, 0x0100_0002], Stream::DeviceIdentity(identity), "Device Identity Notification");
    let bytes = Bytes::new(b"AB").unwrap();
    row([0xF003_4142, 0, 0, 0], Stream::EndpointName { form: Form::Complete, bytes }, "Endpoint Name Notification");
    let whole = Bytes::new(b"ABCDEFGHIJKLMN").unwrap();
    row([0xF403_4142, 0x4344_4546, 0x4748_494A, 0x4B4C_4D4E], Stream::EndpointName { form: Form::Start, bytes: whole }, "Endpoint Name Notification");
    row([0xFC04_4142, 0, 0, 0], Stream::ProductInstanceId { form: Form::End, bytes }, "Product Instance Id Notification");
    let configuration = |protocol, receives_jr, sends_jr| Configuration { protocol, receives_jr, sends_jr };
    row([0xF005_0203, 0, 0, 0], Stream::ConfigurationRequest(configuration(Protocol::Midi2, true, true)), "Stream Configuration Request");
    row([0xF006_0102, 0, 0, 0], Stream::ConfigurationNotification(configuration(Protocol::Midi1, true, false)), "Stream Configuration Notification");
    row([0xF006_0301, 0, 0, 0], Stream::ConfigurationNotification(configuration(Protocol::Reserved(3), false, true)), "Stream Configuration Notification");
    row([0xF010_FF01, 0, 0, 0], Stream::BlockDiscovery { block: Stream::ALL_BLOCKS, info: true, name: false }, "Function Block Discovery");
    row([0xF010_0302, 0, 0, 0], Stream::BlockDiscovery { block: 3, info: false, name: true }, "Function Block Discovery");
    let bytes = Bytes::new(b"AB").unwrap();
    row([0xF812_0241, 0x4243_4445, 0x4647_4849, 0x4A4B_4C4D], Stream::BlockName { block: 2, form: Form::Continue, bytes: Bytes::new(b"ABCDEFGHIJKLM").unwrap() }, "Function Block Name Notification");
    row([0xF012_0241, 0x4200_0000, 0, 0], Stream::BlockName { block: 2, form: Form::Complete, bytes }, "Function Block Name Notification");
    row([0xF020_0000, 0, 0, 0], Stream::StartOfClip, "Start of Clip");
    row([0xF021_0000, 0, 0, 0], Stream::EndOfClip, "End of Clip");

    let known = [0x000, 0x001, 0x002, 0x003, 0x004, 0x005, 0x006, 0x010, 0x011, 0x012, 0x020, 0x021];
    for status in (0..0x400).filter(|status| !known.contains(status)) { for form in 0..4 { reserved(&[0xF000_1234 | form << 26 | status << 16, 1, 2, 3]); } }
    for status in known {
        if !matches!(status, 0x003 | 0x004 | 0x012) { for form in 1..4 { damaged(&[0xF000_0000 | form << 26 | status << 16, 0, 0, 0]); } }
    }
    with_reserved_bits(&[0xF020_0001, 0, 2, 0], PacketMessage::Stream(Stream::StartOfClip), [1, 0, 2, 0]);
}

#[test]
fn function_blocks() {
    // Active, block 2 | hint, MIDI 1.0, direction, two bits each | first group 0, 1 group, CI version 2, 8 streams
    let hints = [InterfaceHint::Unknown, InterfaceHint::Receiver, InterfaceHint::Sender, InterfaceHint::Both];
    let ports = [Midi1Port::No, Midi1Port::Unrestricted, Midi1Port::Restricted, Midi1Port::Reserved(U2::MAX)];
    let directions = [Direction::Reserved(U2::MIN), Direction::Input, Direction::Output, Direction::Both];
    for (h, hint) in (0_u32..).zip(hints) { for (m, midi1) in (0_u32..).zip(ports) { for (d, direction) in (0_u32..).zip(directions) { for active in [true, false] {
        let info = BlockInfo { active, block: u7(2), hint, midi1, direction, first_group: 0, groups: 1, ci_version: 2, sysex8_streams: 8 };
        let first = 0xF011_0200 | u32::from(active) << 15 | h << 4 | m << 2 | d;
        both(&[first, 0x0001_0208, 0, 0], PacketMessage::Stream(Stream::BlockInfo(info)), "Function Block Info Notification");
    } } } }
}

#[test]
fn cutting_names() {
    let name = "ABCDEFGHIJKLMNO";
    let words = |packets: Vec<Packet>| packets.iter().map(|packet| packet.words().to_vec()).collect::<Vec<_>>();
    assert_eq!(words(Stream::endpoint_name(name).unwrap().collect()), [[0xF403_4142, 0x4344_4546, 0x4748_494A, 0x4B4C_4D4E], [0xFC03_4F00, 0, 0, 0]]);
    assert_eq!(words(Stream::product_instance_id(name).unwrap().collect()), [[0xF404_4142, 0x4344_4546, 0x4748_494A, 0x4B4C_4D4E], [0xFC04_4F00, 0, 0, 0]]);
    assert_eq!(words(Stream::block_name(2, name).unwrap().collect()), [[0xF412_0241, 0x4243_4445, 0x4647_4849, 0x4A4B_4C4D], [0xFC12_024E, 0x4F00_0000, 0, 0]]);
    let long = |n| "x".repeat(n);
    assert_eq!((Stream::endpoint_name(&long(98)).unwrap().count(), Stream::endpoint_name(&long(99)).err()), (7, Some(CutFault::TooLong)));
    assert_eq!((Stream::product_instance_id(&long(42)).unwrap().count(), Stream::product_instance_id(&long(43)).err()), (3, Some(CutFault::TooLong)));
    assert_eq!((Stream::block_name(0, &long(91)).unwrap().count(), Stream::block_name(0, &long(92)).err()), (7, Some(CutFault::TooLong)));
    for id in ["é", "a\u{7F}", "a\n"] { assert_eq!(Stream::product_instance_id(id).err(), Some(CutFault::Byte)); }
}

// All of them

#[test]
fn random_words_come_back() {
    // xorshift, with a fixed seed
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 32) as u32
    };
    for round in 0..400_000 {
        let mut words = [next(), next(), next(), next()];
        // Small statuses and empty words are rare otherwise, and most messages stand there.
        if round % 2 == 0 { words[0] &= 0xFF33_0F0F; }
        if round % 3 == 0 { words[3] = 0; }
        let (packet, size) = Packet::from_words(&words).unwrap();
        assert_eq!(packet.words(), &words[..size]);
        let message = packet.message();
        let written = message.packet();
        assert_eq!((written.size(), written.message()), (size, message), "{packet:?}");
        // What the view does not say, `reserved_bits` does.
        let bits = packet.reserved_bits();
        for (n, word) in packet.words().iter().enumerate() { assert_eq!(written.words()[n] ^ bits[n], *word); }
        assert_eq!(written.reserved_bits(), [0; 4]);
    }
}

#[test]
fn a_bass_note_of_zero_is_the_tonic() {
    // M2-104 7.5.8: C major, 0 in the field of the bass note.
    let (packet, _) = Packet::from_words(&[0xD010_0006, 0x0301_0000, 0, 0]).unwrap();
    let PacketMessage::Flex(Flex { kind: FlexKind::Chord(chord), .. }) = packet.message() else { panic!() };
    assert_eq!(chord.bass, BassNote::SameAsTonic);
    assert_eq!(packet.reserved_bits(), [0, 0, 0, 0x8000_0000]);
}

#[test]
fn what_cannot_be_right_is_refused() {
    // M2-104 7.10: a manufacturer number that begins with 0 has three bytes.
    for few in [&[][..], &[0], &[0, 0x20]] {
        assert_eq!(SysEx7::cut(group(0), few).err(), Some(CutFault::NoManufacturer));
    }
    assert!(SysEx7::cut(group(0), &[0, 0x20, 0x29]).is_ok());
    // 7.1.5: the id of a product is ASCII.
    let (packet, _) = Packet::from_words(&[0xF004_80FF, 0x0A00_0000, 0, 0]).unwrap();
    assert_eq!(packet.message(), PacketMessage::Damaged(packet));
}
