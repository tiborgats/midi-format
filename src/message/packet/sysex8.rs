//! Type 5: System Exclusive 8 and Mixed Data Set, and the manufacturer number in 16 bits.

use crate::numbered::count_of;
use core::num::NonZeroU16;

use super::{Bytes, CutFault, Form, Packet, PacketMessage, U2, U4, bits::Cut};
use crate::value::{Group, U7};

/// A System Exclusive 8 message or a part of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SysEx8 {
    /// The group that the message is for.
    pub group: Group,
    /// A number that distinguishes messages sent at the same time; 0 if there is only one.
    pub stream: u8,
    /// The content of this packet.
    pub part: SysEx8Part,
}

/// The content of a packet of System Exclusive 8.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SysEx8Part {
    /// At most 13 bytes of the message. The first part begins with a [`Manufacturer16`]. A last part may be empty: it only says
    /// that the message is complete.
    Data(Form, Bytes<13>),
    /// The sender has broken off the message. Discard the parts that came before.
    BrokenOff,
}

/// The first packet of a chunk of a Mixed Data Set. Such a set is a large amount of data that is sent in chunks: a header, then
/// packets of 14 bytes ([`MixedPayload`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MixedHeader {
    /// The group that the set is for.
    pub group: Group,
    /// A number that distinguishes sets sent at the same time.
    pub set: U4,
    /// The size of the chunk in bytes, as the packet states it; it is not tested. Every packet of the chunk counts as 16 bytes,
    /// this header too, so the right value is never below 16.
    pub valid: u16,
    /// How many chunks the set has. `None` (0 in the packet): not known yet.
    pub chunks: Option<NonZeroU16>,
    /// Which chunk this is, counted from 1. `None` (0 in the packet): the sender has broken off the set. Discard the chunks
    /// that came before.
    pub chunk: Option<NonZeroU16>,
    /// The manufacturer.
    pub manufacturer: Manufacturer16,
    /// The device that the set is for; `FFFF` means all.
    pub device: u16,
    /// The first number that says what the data are (sub-ID 1).
    pub sub1: u16,
    /// The second number that says what the data are (sub-ID 2).
    pub sub2: u16,
}

/// A packet of a chunk of a Mixed Data Set that is not its header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MixedPayload {
    /// The group that the set is for.
    pub group: Group,
    /// The number of the set, as in [`MixedHeader::set`].
    pub set: U4,
    /// The data. In the last packet of a chunk some of the bytes may only be filling: how many count follows from
    /// [`MixedHeader::valid`]. The filling should be 0, which is not tested.
    pub bytes: [u8; 14],
}

pub(super) fn read(packet: Packet) -> PacketMessage {
    let [head, status, a, b, c, d, e, f, g, h, i, j, k, l, m, n] = packet.bytes();
    let (group, low) = (Group::low_bits(head), U4::low_bits(status));
    match status >> 4 {
        8 => PacketMessage::MixedHeader(MixedHeader {
            group,
            set: low,
            valid: u16::from_be_bytes([a, b]),
            chunks: NonZeroU16::new(u16::from_be_bytes([c, d])),
            chunk: NonZeroU16::new(u16::from_be_bytes([e, f])),
            manufacturer: Manufacturer16::from_bits(u16::from_be_bytes([g, h])),
            device: u16::from_be_bytes([i, j]),
            sub1: u16::from_be_bytes([k, l]),
            sub2: u16::from_be_bytes([m, n]),
        }),
        9 => PacketMessage::MixedPayload(MixedPayload { group, set: low, bytes: [a, b, c, d, e, f, g, h, i, j, k, l, m, n] }),
        form => {
            let Some(form) = U2::new(form).map(Form::from_bits) else { return PacketMessage::Reserved(packet) };
            // The number of bytes counts the stream id too, so it is never 0.
            let part = match (form, low.get().checked_sub(1)) {
                (Form::End, Some(14)) => Some(SysEx8Part::BrokenOff),
                (_, Some(count)) => [b, c, d, e, f, g, h, i, j, k, l, m, n]
                    .get(..usize::from(count))
                    .and_then(Bytes::new)
                    .map(|bytes| SysEx8Part::Data(form, bytes)),
                (_, None) => None,
            };
            match part {
                Some(part) => PacketMessage::SysEx8(SysEx8 { group, stream: a, part }),
                None => PacketMessage::Damaged(packet),
            }
        }
    }
}

impl SysEx8 {
    /// The packet with this part.
    #[must_use]
    pub fn packet(self) -> Packet {
        let head = 0x50 | self.group.get();
        match &self.part {
            SysEx8Part::Data(form, bytes) => {
                // At most 13 bytes, so nothing is cut off.
                let count = bytes.count().saturating_add(1);
                Packet::from_bytes(&[head, form.bits().get() << 4 | count, self.stream], bytes.as_slice())
            }
            SysEx8Part::BrokenOff => Packet::from_bytes(&[head, 0x3F, self.stream], &[]),
        }
    }

    /// The manufacturer number, if this packet is the beginning of a message and has the whole number.
    #[must_use]
    pub fn manufacturer(&self) -> Option<Manufacturer16> {
        match &self.part {
            SysEx8Part::Data(Form::Complete | Form::Start, bytes) => {
                bytes.as_slice().first_chunk().map(|number| Manufacturer16::from_bits(u16::from_be_bytes(*number)))
            }
            _ => None,
        }
    }

    /// Splits a whole message into packets. The message begins with the two bytes of a [`Manufacturer16`].
    pub fn cut(group: Group, stream: u8, message: &[u8]) -> Result<impl Iterator<Item = Packet>, CutFault> {
        if message.len() < 2 {
            return Err(CutFault::NoManufacturer);
        }
        Ok(Cut::new(message).map(move |(form, bytes)| Self { group, stream, part: SysEx8Part::Data(form, bytes) }.packet()))
    }
}

impl MixedHeader {
    /// The packet with this header.
    #[must_use]
    pub fn packet(self) -> Packet {
        let number = |number: Option<NonZeroU16>| number.map_or(0, NonZeroU16::get);
        let fields = [self.valid, number(self.chunks), number(self.chunk), self.manufacturer.bits(), self.device, self.sub1, self.sub2];
        let [[a, b], [c, d], [e, f], [g, h], [i, j], [k, l], [m, n]] = fields.map(u16::to_be_bytes);
        Packet::four([0x50 | self.group.get(), 0x80 | self.set.get(), a, b, c, d, e, f, g, h, i, j, k, l, m, n])
    }
}

impl MixedPayload {
    /// The packet with these data.
    #[must_use]
    pub fn packet(self) -> Packet {
        let [a, b, c, d, e, f, g, h, i, j, k, l, m, n] = self.bytes;
        Packet::four([0x50 | self.group.get(), 0x90 | self.set.get(), a, b, c, d, e, f, g, h, i, j, k, l, m, n])
    }
}

/// What is the same in all chunks of a Mixed Data Set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MixedSet {
    /// The group that the set is for.
    pub group: Group,
    /// A number that distinguishes sets sent at the same time.
    pub set: U4,
    /// The manufacturer.
    pub manufacturer: Manufacturer16,
    /// The device that the set is for; `FFFF` means all.
    pub device: u16,
    /// The first number that says what the data are (sub-ID 1).
    pub sub1: u16,
    /// The second number that says what the data are (sub-ID 2).
    pub sub2: u16,
}

/// The most data in a chunk that [`MixedSet::cut`] makes: 4,094 full packets of 14 bytes, which with
/// the header are 65,520 bytes, the largest multiple of 16 that the header can state.
const LARGEST_CHUNK: usize = 57_316;

impl MixedSet {
    /// Splits the data of a whole set into chunks, and these into packets. The error is [`CutFault::TooLong`] if this needs
    /// more than 65,535 chunks.
    pub fn cut(self, data: &[u8]) -> Result<MixedPackets<'_>, CutFault> {
        // A set without data still has one chunk, its header.
        let chunks = data
            .len()
            .saturating_sub(1)
            .checked_div(LARGEST_CHUNK)
            .and_then(|before| u16::try_from(before).ok())
            .and_then(|before| before.checked_add(1))
            .ok_or(CutFault::TooLong)?;
        Ok(MixedPackets { set: self, chunks, chunk: 0, left: data, open: &[] })
    }
}

/// An iterator over the packets of a Mixed Data Set, made by [`MixedSet::cut`].
#[derive(Debug)]
pub struct MixedPackets<'a> {
    set: MixedSet,
    chunks: u16,
    // The chunk whose packets are being given out, 0 before the first.
    chunk: u16,
    left: &'a [u8],
    open: &'a [u8],
}

impl Iterator for MixedPackets<'_> {
    type Item = Packet;

    // Ends: each call takes bytes from `open`, or goes on to the next of `chunks`.
    fn next(&mut self) -> Option<Packet> {
        let MixedSet { group, set, manufacturer, device, sub1, sub2 } = self.set;
        if !self.open.is_empty() {
            let (part, open) = self.open.split_at_checked(self.open.len().min(14))?;
            self.open = open;
            let mut bytes = [0; 14];
            for (to, from) in bytes.iter_mut().zip(part) {
                *to = *from;
            }
            return Some(MixedPayload { group, set, bytes }.packet());
        }
        if self.chunk >= self.chunks {
            return None;
        }
        self.chunk = self.chunk.checked_add(1)?;
        let (open, left) = self.left.split_at_checked(self.left.len().min(LARGEST_CHUNK))?;
        (self.open, self.left) = (open, left);
        // The standard counts whole packets: "not an integer multiple of 16" means that the last one
        // is filled up. So each packet counts its first two bytes too.
        let packets = open.len().checked_add(13)?.checked_div(14)?;
        let valid = packets.checked_mul(2)?.checked_add(open.len())?.checked_add(16)?;
        let header = MixedHeader {
            group,
            set,
            valid: u16::try_from(valid).ok()?,
            chunks: NonZeroU16::new(self.chunks),
            chunk: NonZeroU16::new(self.chunk),
            manufacturer,
            device,
            sub1,
            sub2,
        };
        Some(header.packet())
    }

    fn count(self) -> usize {
        count_of(self)
    }
}

/// A manufacturer number in the 16-bit form that System Exclusive 8 and Mixed Data Sets use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Manufacturer16 {
    /// A number of one byte, 1 to 127. `7D`, `7E` and `7F` have special meanings: see
    /// [`Region`](crate::message::sysex::Region).
    One(U7),
    /// The second and the third byte of a number of three bytes; the first is always 0.
    Three(U7, U7),
    /// Any other value. The standard does not define it.
    Reserved(u16),
}

impl Manufacturer16 {
    /// The number that these 16 bits mean.
    #[must_use]
    pub const fn from_bits(bits: u16) -> Self {
        match bits.to_be_bytes() {
            [0, low @ 1..=0x7F] => Self::One(U7::low_bits(low)),
            [high @ 0x80..=0xFF, low @ 0..=0x7F] => Self::Three(U7::low_bits(high), U7::low_bits(low)),
            _ => Self::Reserved(bits),
        }
    }

    /// The 16 bits in the packet.
    #[must_use]
    pub const fn bits(self) -> u16 {
        match self {
            Self::One(number) => u16::from_be_bytes([0, number.get()]),
            Self::Three(second, third) => u16::from_be_bytes([0x80 | second.get(), third.get()]),
            Self::Reserved(bits) => bits,
        }
    }

    /// Reads the number at the beginning of a System Exclusive message with 7-bit data, given without `F0`, and says how many
    /// bytes it has. `None` if there is no whole number.
    #[must_use]
    pub fn from_bytes(message: &[u8]) -> Option<(Self, usize)> {
        match message {
            [0, second, third, ..] => Some((Self::Three(U7::new(*second)?, U7::new(*third)?), 3)),
            [0, ..] | [] => None,
            [number, ..] => Some((Self::One(U7::new(*number)?), 1)),
        }
    }

    /// The one or three bytes of the number in a System Exclusive message with 7-bit data. `None` if the number has no such
    /// form.
    #[must_use]
    pub fn bytes(self) -> Option<Bytes<3>> {
        match self {
            Self::One(U7::MIN) | Self::Reserved(_) => None,
            Self::One(number) => Bytes::new(&[number.get()]),
            Self::Three(second, third) => Bytes::new(&[0, second.get(), third.get()]),
        }
    }
}
