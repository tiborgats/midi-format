//! The part of the crate that needs no allocator, used as a program without one uses it: these tests take no memory either.
//! `cargo test --lib --no-default-features` runs them against the crate without the rest.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
#![allow(clippy::arithmetic_side_effects)]

use core::fmt::{self, Display, Write as _};

use crate::{
    live::{ByteStream, ByteWriter, Live, Message, PacketStream, Sounding, Still, SysExEnd, from_bytes},
    message::{
        ChannelKind, ChannelMessage,
        packet::Packet,
        sysex::{Manufacturer, SysEx},
        system::SystemMessage,
    },
    names::{Spelling, controller_name, general_midi_program_name, key_of_note, key_signature_name, note_name, registered_parameter_name},
    scale::{down_16_to_7, down_32_to_14, up_7_to_16, up_14_to_32},
    translate::{AsMidi1, AsMidi2, Loss, ToMidi1, ToMidi2},
    value::{Channel, Group, U7, U14},
};

/// A few values in their order, or a text, in a place of a fixed size.
struct Few<T, const N: usize> {
    all: [Option<T>; N],
    len: usize,
}

impl<T: Copy, const N: usize> Few<T, N> {
    fn new() -> Self {
        Self { all: [None; N], len: 0 }
    }

    fn push(&mut self, value: T) {
        self.all[self.len] = Some(value);
        self.len += 1;
    }

    fn iter(&self) -> impl Iterator<Item = T> {
        self.all.iter().map_while(|value| *value)
    }
}

impl<const N: usize> fmt::Write for Few<u8, N> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        text.bytes().for_each(|byte| self.push(byte));
        Ok(())
    }
}

#[track_caller]
fn says(value: impl Display, text: &str) {
    let mut said = Few::<u8, 200>::new();
    write!(said, "{value}").unwrap();
    assert!(said.iter().eq(text.bytes()), "{value} is not {text}");
}

fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

/// The note C4 on channel 1.
const ON: [u8; 3] = [0x90, 60, 64];
/// General MIDI 1 on, for all devices, without `F0` and `F7`.
const GENERAL_MIDI: [u8; 4] = [0x7E, 0x7F, 9, 1];

fn note_on() -> ChannelMessage {
    ChannelMessage { channel: Channel::MIN, kind: ChannelKind::NoteOn { key: u7(60), velocity: u7(64) } }
}

#[test]
fn bytes_come_and_go() {
    let (mut stream, mut writer) = (ByteStream::new(), ByteWriter::new());
    let mut sent = Few::<u8, 16>::new();
    // A note in two pieces, and a System Exclusive message in two pieces with a clock inside.
    for piece in [&ON[..2], &ON[2..], &[0xF0, 0x7E, 0x7F], &[0xF8, 9, 1, 0xF7]] {
        stream.read(piece, |live| {
            let mut room = [0; 8];
            let len = match live {
                Live::Channel(message) => {
                    assert_eq!(message, note_on());
                    writer.write(Message::Channel(message), &mut room).unwrap()
                }
                Live::System(message) => {
                    assert_eq!(message, SystemMessage::Clock);
                    writer.write(Message::System(message), &mut room).unwrap()
                }
                Live::SysEx(part) => writer.sysex(part, &mut room).unwrap(),
                Live::Raw(_) | Live::Fault(_) => panic!("nothing here is damaged"),
            };
            room[..len].iter().for_each(|byte| sent.push(*byte));
        });
    }
    assert!(sent.iter().eq([0x90, 60, 64, 0xF0, 0x7E, 0x7F, 0xF8, 9, 1, 0xF7]));
    assert_eq!(from_bytes(&ON), Ok(Message::Channel(note_on())));
}

#[test]
fn a_system_exclusive_message_is_split() {
    let sysex = SysEx::split(&GENERAL_MIDI).unwrap();
    assert_eq!((sysex.manufacturer, sysex.device), (Manufacturer::UNIVERSAL_NON_REAL_TIME, Some(U7::MAX)));
    assert!(sysex.is_sound() && sysex.manufacturer.is_universal());
    assert_eq!(sysex.data, [9, 1]);
}

#[test]
fn packets_are_cut_and_translated_both_ways() {
    // To MIDI 2.0: the velocity 40 becomes 8000.
    let mut to = ToMidi2::new(Group::MIN);
    let mut words = Few::<u32, 8>::new();
    let mut take = |result| match result {
        AsMidi2::Packet(packet) => packet.words().iter().for_each(|word| words.push(*word)),
        other => panic!("{other:?}"),
    };
    to.channel(note_on(), &mut take);
    to.system(SystemMessage::Start, &mut take);
    ByteStream::new().read(&[0xF0, 0x7E, 0x7F, 9, 1, 0xF7], |live| match live {
        Live::SysEx(part) if part.end == SysExEnd::Complete => to.sysex(part, &mut take),
        other => panic!("{other:?}"),
    });
    assert!(words.iter().eq([0x4090_3C00, 0x8000_0000, 0x10FA_0000, 0x3004_7E7F, 0x0901_0000]));

    // And back, word by word.
    let (mut stream, mut back) = (PacketStream::new(), ToMidi1::new());
    let (mut packets, mut messages) = (Few::<Packet, 4>::new(), Few::<AsMidi1, 4>::new());
    for word in words.iter() {
        stream.read(&[word], |packet| {
            packets.push(packet);
            back.packet(packet, |message| messages.push(message));
        });
    }
    stream.end_of_transfer().unwrap();
    assert_eq!(packets.len, 3);
    let mut messages = messages.iter();
    assert!(matches!(messages.next(), Some(AsMidi1::Channel(message)) if message == note_on()));
    assert!(matches!(messages.next(), Some(AsMidi1::System(SystemMessage::Start))));
    assert!(matches!(messages.next(), Some(AsMidi1::SysEx(_))) && messages.next().is_none());
}

#[test]
fn what_sounds_is_ended() {
    let mut sounding = Sounding::new();
    sounding.sent(note_on());
    assert_eq!(sounding.notes(Channel::MIN, u7(60)), 1);
    let mut ends = Few::<Still, 4>::new();
    sounding.end_all(|still| ends.push(still));
    assert_eq!(ends.len, 1);
    assert_eq!(ends.iter().next().unwrap().message().kind, ChannelKind::NoteOn { key: u7(60), velocity: U7::MIN });
    assert!(sounding.is_silent());
}

#[test]
fn values_are_scaled_and_named() {
    assert_eq!((up_7_to_16(u7(64)), down_16_to_7(0x8000)), (0x8000, u7(64)));
    assert_eq!((up_14_to_32(U14::MAX), down_32_to_14(u32::MAX)), (u32::MAX, U14::MAX));
    says(note_name(u7(61), 4, Spelling::Sharps), "C#4");
    assert_eq!(key_of_note("C4", 4), Some(u7(60)));
    assert_eq!(controller_name(u7(64)), Some("Damper pedal"));
    assert_eq!(registered_parameter_name(U7::MIN, U7::MIN), Some("Pitch bend sensitivity"));
    assert_eq!((general_midi_program_name(U7::MIN), key_signature_name(0, true)), ("Acoustic Grand Piano", Some("A minor")));
}

#[test]
fn messages_say_what_they_are() {
    says(note_on(), "channel 1: Note On, key 60, velocity 64");
    says(note_on().kind, "Note On, key 60, velocity 64");
    let (packet, _) = Packet::from_words(&[0x4190_3C00, 0xC000_0000]).unwrap();
    says(packet, "41903C00 C0000000");
    says(packet.message(), "group 2, channel 1: Note On, key 60, velocity 49152");
    says(SystemMessage::Start, "Start");
    says(Loss::NoParameter, "parameter value or step with no selectable parameter (none selected or 7F/7F null)");
}
