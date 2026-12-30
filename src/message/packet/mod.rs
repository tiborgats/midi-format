//! The packets of MIDI 2.0. A packet has one to four words of 32 bits.
//!
//! - **To read:** [`Packet::message`] gives the content of a [`Packet`]. [`PacketStream`](crate::live::PacketStream) splits
//!   received words into packets.
//! - **To write:** fill in the type of the message, such as [`Voice2`] for a note, and call its `packet()`. Reserved bits are
//!   written as 0.
//!
//! Most packets are for one of 16 *groups*, each of which has 16 channels of its own.
//!
//! A long message, such as System Exclusive or a text, is split into several packets. Its [`Form`] says which part a packet
//! has. Functions such as [`SysEx7::cut`] split a message; nothing here joins the parts.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use midi_format::{message::packet::{Attribute, Packet, PacketMessage, Voice2, Voice2Kind}, value::{Channel, Group, U7}};
//!
//! const MIDDLE_C: U7 = U7::new(60).unwrap();
//! let kind = Voice2Kind::NoteOn { key: MIDDLE_C, velocity: 0xC000, attribute: Attribute::None };
//! let note = Voice2 { group: Group::MIN, channel: Channel::MIN, kind };
//! let packet = note.packet();
//! assert_eq!(packet.words(), [0x4090_3C00, 0xC000_0000]);
//! assert_eq!(packet.message().to_string(), "group 1, channel 1: Note On, key 60, velocity 49152");
//!
//! let (same, words) = Packet::from_words(packet.words()).ok_or("too few words")?;
//! assert_eq!((same.message(), words), (PacketMessage::Voice2(note), 2));
//! # Ok(())
//! # }
//! ```
//!
//! The standard is M2-104, UMP Format and MIDI 2.0 Protocol, version 1.1.2. UMP means Universal MIDI Packet.

#[macro_use]
mod bits;
mod flex;
mod stream;
mod sysex7;
mod sysex8;
mod system;
mod utility;
mod voice1;
mod voice2;

pub use bits::{Bytes, Room, U2, U3, U4, U20};
pub use flex::{
    Accidental, Address, Alteration, AlterationKind, BassNote, Chord, ChordKind, Denominator, Flex,
    FlexKeySignature, FlexKind, FlexText, FlexTimeSignature, Metronome, Sharps, Tonic,
};
pub use stream::{
    BlockInfo, Configuration, DeviceIdentity, Direction, EndpointFilter, EndpointInfo,
    InterfaceHint, Midi1Port, Protocol, Stream,
};
pub use sysex7::SysEx7;
pub use sysex8::{
    Manufacturer16, MixedHeader, MixedPackets, MixedPayload, MixedSet, SysEx8, SysEx8Part,
};
pub use system::System;
pub(crate) use system::is_real_time;
pub use utility::Utility;
pub use voice1::Voice1;
pub use voice2::{Attribute, NoteController, PianoControl, Voice2, Voice2Kind};

use crate::value::Group;

/// A packet: one to four words of 32 bits, kept exactly as they came.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Packet {
    // Those behind the size of its type are 0.
    words: [u32; 4],
}

impl Packet {
    /// Reads the packet at the beginning of `words`, and says how many words it has. `None` if words are missing. There is no
    /// other error: words of any value are a packet.
    #[inline]
    #[must_use]
    pub const fn from_words(words: &[u32]) -> Option<(Self, usize)> {
        let [first, ..] = words else { return None };
        let [head, ..] = first.to_be_bytes();
        let size = Self::size_of(U4::low_bits(head >> 4));
        // One way for each size: a loop over the words takes several times as long.
        let own = match (size, words) {
            (1, [a, ..]) => [*a, 0, 0, 0],
            (2, [a, b, ..]) => [*a, *b, 0, 0],
            (3, [a, b, c, ..]) => [*a, *b, *c, 0],
            (4, [a, b, c, d, ..]) => [*a, *b, *c, *d],
            _ => return None,
        };
        Some((Self { words: own }, size))
    }

    /// The words, one to four.
    #[inline]
    #[must_use]
    pub fn words(&self) -> &[u32] {
        // The size is never above 4, so there always is such a part.
        self.words.get(..self.size()).unwrap_or(&self.words)
    }

    /// The Message Type: the first four bits, which decide the size and the kind of the packet.
    #[inline]
    #[must_use]
    pub const fn message_type(self) -> U4 {
        let [first, ..] = self.first();
        U4::low_bits(first >> 4)
    }

    /// How many words the packet has, 1 to 4.
    #[inline]
    #[must_use]
    pub const fn size(self) -> usize {
        Self::size_of(self.message_type())
    }

    /// How many words a packet of this Message Type has, 1 to 4. The standard fixes this for the reserved types too.
    #[inline]
    #[must_use]
    pub const fn size_of(message_type: U4) -> usize {
        match message_type.get() {
            0x0..=0x2 | 0x6 | 0x7 => 1,
            0x3 | 0x4 | 0x8..=0xA => 2,
            0xB | 0xC => 3,
            _ => 4,
        }
    }

    /// The group that the packet is for. `None` for the types 0 and F, which have no group, and for reserved types, because the
    /// standard does not say whether they will have one.
    #[must_use]
    pub const fn group(self) -> Option<Group> {
        let [first, ..] = self.first();
        match first >> 4 {
            0x1..=0x5 | 0xD => Some(Group::low_bits(first)),
            _ => None,
        }
    }

    /// The content of the packet. It does not show reserved bits that are set: see [`Packet::reserved_bits`].
    #[inline]
    #[must_use]
    pub fn message(self) -> PacketMessage {
        match self.message_type().get() {
            0x0 => utility::read(self),
            0x1 => system::read(self),
            0x2 => voice1::read(self),
            0x3 => sysex7::read(self),
            0x4 => voice2::read(self),
            0x5 => sysex8::read(self),
            0xD => flex::read(self),
            0xF => stream::read(self),
            _ => PacketMessage::Reserved(self),
        }
    }

    /// Bits in this packet that differ from its canonical encoding: reserved bits set to 1 (which a sender must leave 0) or
    /// non-canonical encodings (such as `0x00` for [`BassNote::SameAsTonic`]).
    /// Usually all are 0. [`PacketMessage::packet`] writes the canonical form.
    ///
    /// Always 0 for [`PacketMessage::Reserved`] and [`PacketMessage::Damaged`], which contain the whole packet.
    #[must_use]
    pub fn reserved_bits(self) -> [u32; 4] {
        let ([a, b, c, d], [e, f, g, h]) = (self.words, self.message().packet().words);
        [a ^ e, b ^ f, c ^ g, d ^ h]
    }

    /// The first word as bytes.
    const fn first(self) -> [u8; 4] {
        let [first, ..] = self.words;
        first.to_be_bytes()
    }

    const fn second(self) -> [u8; 4] {
        let [_, second, ..] = self.words;
        second.to_be_bytes()
    }

    /// From the bytes of one word. This and [`Self::two`] take half the time of [`Self::from_bytes`].
    const fn one(first: [u8; 4]) -> Self {
        Self {
            words: [u32::from_be_bytes(first), 0, 0, 0],
        }
    }

    const fn two(first: [u8; 4], second: [u8; 4]) -> Self {
        Self {
            words: [u32::from_be_bytes(first), u32::from_be_bytes(second), 0, 0],
        }
    }

    /// From the bytes of all four words.
    const fn four(bytes: [u8; 16]) -> Self {
        let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = bytes;
        let (first, second) = (
            u32::from_be_bytes([a, b, c, d]),
            u32::from_be_bytes([e, f, g, h]),
        );
        let (third, fourth) = (
            u32::from_be_bytes([i, j, k, l]),
            u32::from_be_bytes([m, n, o, p]),
        );
        Self {
            words: [first, second, third, fourth],
        }
    }

    /// All words as bytes; those after the size of the packet are 0.
    pub(crate) fn bytes(self) -> [u8; 16] {
        let [[a, b, c, d], [e, f, g, h], [i, j, k, l], [m, n, o, p]] =
            self.words.map(u32::to_be_bytes);
        [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p]
    }

    /// The packet with these bytes, `data` after `head`; what is missing is 0. The callers give no more bytes than the type in
    /// the first of them has room for.
    fn from_bytes(head: &[u8], data: &[u8]) -> Self {
        let mut bytes = [0; 16];
        for (to, from) in bytes.iter_mut().zip(head.iter().chain(data)) {
            *to = *from;
        }
        Self::four(bytes)
    }
}

impl AsRef<[u32]> for Packet {
    fn as_ref(&self) -> &[u32] {
        self.words()
    }
}

impl core::fmt::Debug for Packet {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Packet({:08X?})", self.words())
    }
}

/// The content of a packet. The type in each description is the Message Type, in hexadecimal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PacketMessage {
    /// Type 0: times, or nothing.
    Utility(Utility),
    /// Type 1: a system message such as clock, start or stop.
    System(System),
    /// Type 2: a channel message of MIDI 1.0. Data bytes above 127 are cut to seven bits: see [`Voice1`].
    Voice1(Voice1),
    /// Type 3: a System Exclusive message with 7-bit data, as in MIDI 1.0, or a part of one.
    SysEx7(SysEx7),
    /// Type 4: a channel message of MIDI 2.0.
    Voice2(Voice2),
    /// Type 5: a System Exclusive 8 message, which has 8-bit data, or a part of one.
    SysEx8(SysEx8),
    /// Type 5: the first packet of a chunk of a Mixed Data Set, which is a large amount of data sent in chunks.
    MixedHeader(MixedHeader),
    /// Type 5: 14 bytes from a chunk of a Mixed Data Set.
    MixedPayload(MixedPayload),
    /// Type D: tempo, time signature, metronome, key signature, chord or text.
    Flex(Flex),
    /// Type F: messages by which two devices agree about their connection, and the start and end of a clip.
    Stream(Stream),
    /// A type or a status that the standard reserves. This is the whole packet.
    Reserved(Packet),
    /// A packet of a known kind with a value that is not allowed in it: a data byte above 127, an impossible number of bytes,
    /// or a "part" of a message that always has only one packet. This is the whole packet.
    Damaged(Packet),
}

impl PacketMessage {
    /// The packet with this content. All reserved bits are 0.
    #[must_use]
    pub fn packet(self) -> Packet {
        match self {
            Self::Utility(message) => message.packet(),
            Self::System(message) => message.packet(),
            Self::Voice1(message) => message.packet(),
            Self::SysEx7(message) => message.packet(),
            Self::Voice2(message) => message.packet(),
            Self::SysEx8(message) => message.packet(),
            Self::MixedHeader(message) => message.packet(),
            Self::MixedPayload(message) => message.packet(),
            Self::Flex(message) => message.packet(),
            Self::Stream(message) => message.packet(),
            Self::Reserved(packet) | Self::Damaged(packet) => packet,
        }
    }

    /// Whether reserved bits are set in `packet`, whose content this is: what [`Packet::reserved_bits`] tells, for those who have
    /// read the content already.
    pub(crate) fn lacks_bits_of(&self, packet: Packet) -> bool {
        self.packet() != packet
    }

    /// The name of the message in the standard. `None` for a reserved or damaged packet.
    #[must_use]
    pub const fn name(&self) -> Option<&'static str> {
        Some(match self {
            Self::Utility(message) => message.name(),
            Self::System(message) => return message.name(),
            Self::Voice1(message) => message.name(),
            Self::SysEx7(_) => "System Exclusive (7-Bit)",
            Self::Voice2(message) => message.kind.name(),
            Self::SysEx8(_) => "System Exclusive 8",
            Self::MixedHeader(_) => "Mixed Data Set Header",
            Self::MixedPayload(_) => "Mixed Data Set Payload",
            Self::Flex(message) => message.kind.name(),
            Self::Stream(message) => message.name(),
            Self::Reserved(_) | Self::Damaged(_) => return None,
        })
    }
}

/// Which part of a message a packet has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Form {
    /// The whole message.
    Complete,
    /// The first part.
    Start,
    /// A part in the middle.
    Continue,
    /// The last part.
    End,
}

impl Form {
    /// The part that this number in a packet means.
    #[must_use]
    pub const fn from_bits(bits: U2) -> Self {
        match bits.get() {
            0 => Self::Complete,
            1 => Self::Start,
            2 => Self::Continue,
            _ => Self::End,
        }
    }

    /// The part that holds the beginning of the message, its end, both or neither.
    pub(crate) const fn from_ends(first: bool, last: bool) -> Self {
        match (first, last) {
            (true, true) => Self::Complete,
            (true, false) => Self::Start,
            (false, false) => Self::Continue,
            (false, true) => Self::End,
        }
    }

    /// Whether the message begins with it.
    pub(crate) const fn is_first(self) -> bool {
        matches!(self, Self::Complete | Self::Start)
    }

    /// Whether the message ends with it.
    pub(crate) const fn is_last(self) -> bool {
        matches!(self, Self::Complete | Self::End)
    }

    /// The number in the packet.
    #[must_use]
    pub const fn bits(self) -> U2 {
        U2::low_bits(match self {
            Self::Complete => 0,
            Self::Start => 1,
            Self::Continue => 2,
            Self::End => 3,
        })
    }

    /// The name in the standard.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Complete => "Complete",
            Self::Start => "Start",
            Self::Continue => "Continue",
            Self::End => "End",
        }
    }
}

shown!(Form);

/// Why bytes or a text cannot be split into packets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CutFault {
    /// The bytes do not begin with a whole manufacturer number, as every message must.
    NoManufacturer,
    /// A byte is not allowed: above 127 in a System Exclusive message with 7-bit data, or outside 32 to 126 in a Product
    /// Instance Id.
    Byte,
    /// It is longer than the standard allows.
    TooLong,
    /// The text contains a zero, which would mean its end.
    Zero,
    /// The text begins with a byte order mark (U+FEFF).
    ByteOrderMark,
}

impl core::fmt::Display for CutFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.pad(match self {
            Self::NoManufacturer => "missing manufacturer ID",
            Self::Byte => "invalid byte for this packet message",
            Self::TooLong => "message exceeds the UMP length limit",
            Self::Zero => "text contains a 0x00 byte",
            Self::ByteOrderMark => "text starts with a UTF-8 byte order mark (U+FEFF)",
        })
    }
}

impl core::error::Error for CutFault {}

/// Whether a text of at most `largest` bytes may be split into packets.
fn check_text(text: &str, largest: usize) -> Result<(), CutFault> {
    if text.len() > largest {
        Err(CutFault::TooLong)
    } else if text.starts_with('\u{FEFF}') {
        Err(CutFault::ByteOrderMark)
    } else if text.bytes().any(|byte| byte == 0) {
        Err(CutFault::Zero)
    } else {
        Ok(())
    }
}
