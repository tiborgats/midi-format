//! Type F: UMP Stream, the messages by which two devices agree about their connection, and the start and end of a clip.

use super::{
    Bytes, CutFault, Form, Packet, PacketMessage, U2,
    bits::{Cut, same},
    check_text,
};
use crate::value::{U7, U14};

/// A message of UMP Stream or a part of one. It has no group. The status after each is the number in the packet, in
/// hexadecimal.
///
/// An *endpoint* is one end of a MIDI 2.0 connection. A *function block* is a part of it with groups of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
#[non_exhaustive]
pub enum Stream {
    /// Asks for the information that `filter` names (status `000`). `major` and `minor` are the version of the packet format,
    /// 1.1.
    EndpointDiscovery { major: u8, minor: u8, filter: EndpointFilter },
    /// What the endpoint is and can do (status `001`).
    EndpointInfo(EndpointInfo),
    /// Which device it is (status `002`).
    DeviceIdentity(DeviceIdentity),
    /// The name of the endpoint (status `003`), at most 14 bytes of UTF-8 in a part. A character may be split between two
    /// parts, so join the parts before you decode them.
    EndpointName { form: Form, bytes: Bytes<14> },
    /// A text that identifies this one device, best its serial number (status `004`), at most 14 bytes in a part. Only ASCII
    /// from 32 to 126 is allowed; a packet with other bytes is [`PacketMessage::Damaged`].
    ProductInstanceId { form: Form, bytes: Bytes<14> },
    /// Asks to use this protocol and these settings (status `005`).
    ConfigurationRequest(Configuration),
    /// Says which protocol and settings are in use (status `006`).
    ConfigurationNotification(Configuration),
    /// Asks for the information or the name of a function block, or of all with [`Stream::ALL_BLOCKS`] (status `010`).
    BlockDiscovery { block: u8, info: bool, name: bool },
    /// What a function block is (status `011`).
    BlockInfo(BlockInfo),
    /// The name of a function block (status `012`), at most 13 bytes of UTF-8 in a part. A character may be split between two
    /// parts, so join the parts before you decode them.
    BlockName { block: u8, form: Form, bytes: Bytes<13> },
    /// The start of a clip (status `020`).
    StartOfClip,
    /// The end of a clip (status `021`).
    EndOfClip,
}

/// What [`Stream::EndpointDiscovery`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EndpointFilter {
    /// [`Stream::EndpointInfo`] (bit e in the standard).
    pub info: bool,
    /// [`Stream::DeviceIdentity`] (bit d).
    pub identity: bool,
    /// [`Stream::EndpointName`] (bit n).
    pub name: bool,
    /// [`Stream::ProductInstanceId`] (bit i).
    pub instance: bool,
    /// [`Stream::ConfigurationNotification`] (bit s).
    pub configuration: bool,
}

/// What an endpoint is and can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EndpointInfo {
    /// The version of the packet format, the number before the point: 1 in 1.1.
    pub major: u8,
    /// The number after the point.
    pub minor: u8,
    /// Whether its function blocks never change.
    pub static_blocks: bool,
    /// How many function blocks it has, 0 to 32. Higher numbers are reserved.
    pub blocks: U7,
    /// Whether it supports the MIDI 2.0 protocol.
    pub midi2: bool,
    /// Whether it supports the MIDI 1.0 protocol.
    pub midi1: bool,
    /// Whether it can receive JR Timestamps: see [`Utility::JrTimestamp`](super::Utility::JrTimestamp).
    pub receives_jr: bool,
    /// Whether it can send JR Timestamps.
    pub sends_jr: bool,
}

/// Which device it is, as in the Identity Reply of MIDI 1.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DeviceIdentity {
    /// The manufacturer number. If it has only one byte, that comes first, followed by two zeros.
    pub manufacturer: [U7; 3],
    /// The family of devices, numbered by the manufacturer.
    pub family: U14,
    /// The model within the family.
    pub model: U14,
    /// The version of its software.
    pub revision: [U7; 4],
}

/// The protocol of a connection, and whether it uses JR Timestamps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Configuration {
    /// The protocol.
    pub protocol: Protocol,
    /// The bit "receive JR Timestamps".
    pub receives_jr: bool,
    /// The bit "transmit JR Timestamps".
    pub sends_jr: bool,
}

/// What a function block is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockInfo {
    /// Whether it is in use.
    pub active: bool,
    /// Its number, 0 to 31.
    pub block: U7,
    /// Whether it mainly receives or sends, for display to the user.
    pub hint: InterfaceHint,
    /// Whether it represents a MIDI 1.0 port.
    pub midi1: Midi1Port,
    /// The direction of its messages.
    pub direction: Direction,
    /// Its first group, 0 to 15.
    pub first_group: u8,
    /// How many groups it has, 1 to 16.
    pub groups: u8,
    /// The version of the MIDI-CI messages that it supports; 0 for none or unknown.
    pub ci_version: u8,
    /// How many System Exclusive 8 messages it can receive at the same time.
    pub sysex8_streams: u8,
}

names!(
    /// The protocol of the channel messages.
    Protocol, u8, same, same, {
        Midi1 = 1 "MIDI 1.0 Protocol",
        Midi2 = 2 "MIDI 2.0 Protocol",
    }
);

names!(
    /// The direction of the messages of a function block.
    Direction, U2, U2::get, U2::low_bits, {
        Input = 1 "Input",
        Output = 2 "Output",
        Both = 3 "Bidirectional",
    }
);

names!(
    /// Whether a function block represents a MIDI 1.0 port.
    Midi1Port, U2, U2::get, U2::low_bits, {
        No = 0 "Not MIDI 1.0",
        Unrestricted = 1 "MIDI 1.0, bandwidth not restricted",
        Restricted = 2 "MIDI 1.0, bandwidth restricted to 31.25 kbps",
    }
);

/// Whether a function block mainly receives or sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InterfaceHint {
    /// Not known or not stated.
    Unknown,
    /// Mainly a receiver.
    Receiver,
    /// Mainly a sender.
    Sender,
    /// Both.
    Both,
}

impl InterfaceHint {
    /// The hint that this number in a packet means.
    #[must_use]
    pub const fn from_bits(bits: U2) -> Self {
        match bits.get() {
            0 => Self::Unknown,
            1 => Self::Receiver,
            2 => Self::Sender,
            _ => Self::Both,
        }
    }

    /// The number in the packet.
    #[must_use]
    pub const fn bits(self) -> U2 {
        U2::low_bits(match self {
            Self::Unknown => 0,
            Self::Receiver => 1,
            Self::Sender => 2,
            Self::Both => 3,
        })
    }

    /// The name in the standard.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Unknown => "Unknown or undeclared",
            Self::Receiver => "Receiver",
            Self::Sender => "Sender",
            Self::Both => "Sender and Receiver",
        }
    }
}

pub(super) fn read(packet: Packet) -> PacketMessage {
    let [head, low, a, b, c, d, e, f, g, h, i, j, k, l, m, n] = packet.bytes();
    let form = Form::from_bits(U2::low_bits(head >> 2));
    let short = |low, high| U14::from_parts(U7::low_bits(high), U7::low_bits(low));
    let configuration = Configuration { protocol: Protocol::from_bits(a), receives_jr: b & 2 != 0, sends_jr: b & 1 != 0 };
    let message = match u16::from_be_bytes([head & 0x03, low]) {
        0x000 => Some(Stream::EndpointDiscovery {
            major: a,
            minor: b,
            filter: EndpointFilter {
                info: f & 0x01 != 0,
                identity: f & 0x02 != 0,
                name: f & 0x04 != 0,
                instance: f & 0x08 != 0,
                configuration: f & 0x10 != 0,
            },
        }),
        0x001 => Some(Stream::EndpointInfo(EndpointInfo {
            major: a,
            minor: b,
            static_blocks: c & 0x80 != 0,
            blocks: U7::low_bits(c),
            midi2: e & 2 != 0,
            midi1: e & 1 != 0,
            receives_jr: f & 2 != 0,
            sends_jr: f & 1 != 0,
        })),
        0x002 => Some(Stream::DeviceIdentity(DeviceIdentity {
            manufacturer: [d, e, f].map(U7::low_bits),
            family: short(g, h),
            model: short(i, j),
            revision: [k, l, m, n].map(U7::low_bits),
        })),
        0x003 => Bytes::text(&[a, b, c, d, e, f, g, h, i, j, k, l, m, n], form).map(|bytes| Stream::EndpointName { form, bytes }),
        0x004 => Bytes::text(&[a, b, c, d, e, f, g, h, i, j, k, l, m, n], form)
            .filter(|bytes| bytes.as_slice().iter().all(|byte| (32..=126).contains(byte)))
            .map(|bytes| Stream::ProductInstanceId { form, bytes }),
        0x005 => Some(Stream::ConfigurationRequest(configuration)),
        0x006 => Some(Stream::ConfigurationNotification(configuration)),
        0x010 => Some(Stream::BlockDiscovery { block: a, info: b & 1 != 0, name: b & 2 != 0 }),
        0x011 => Some(Stream::BlockInfo(BlockInfo {
            active: a & 0x80 != 0,
            block: U7::low_bits(a),
            hint: InterfaceHint::from_bits(U2::low_bits(b >> 4)),
            midi1: Midi1Port::from_bits(U2::low_bits(b >> 2)),
            direction: Direction::from_bits(U2::low_bits(b)),
            first_group: c,
            groups: d,
            ci_version: e,
            sysex8_streams: f,
        })),
        0x012 => Bytes::text(&[b, c, d, e, f, g, h, i, j, k, l, m, n], form).map(|bytes| Stream::BlockName { block: a, form, bytes }),
        0x020 => Some(Stream::StartOfClip),
        0x021 => Some(Stream::EndOfClip),
        _ => return PacketMessage::Reserved(packet),
    };
    match message {
        // Only names may have several parts.
        Some(message) if message.form() == form => PacketMessage::Stream(message),
        _ => PacketMessage::Damaged(packet),
    }
}

impl Stream {
    /// The number that asks for all function blocks.
    pub const ALL_BLOCKS: u8 = 0xFF;
    /// The largest size of the name of an endpoint in bytes: 7 packets.
    pub const LARGEST_ENDPOINT_NAME: usize = 98;
    /// The largest size of a Product Instance Id in bytes: 3 packets.
    pub const LARGEST_INSTANCE_ID: usize = 42;
    /// The largest size of the name of a function block in bytes: 7 packets.
    pub const LARGEST_BLOCK_NAME: usize = 91;

    /// Which part of a message this is. Only names and ids can have several parts; all others are [`Form::Complete`].
    #[must_use]
    pub const fn form(&self) -> Form {
        match self {
            Self::EndpointName { form, .. } | Self::ProductInstanceId { form, .. } | Self::BlockName { form, .. } => *form,
            _ => Form::Complete,
        }
    }

    /// The packet with this message.
    #[must_use]
    pub fn packet(self) -> Packet {
        let head = 0xF0 | self.form().bits().get() << 2;
        let set = |on, bit: u8| if on { bit } else { 0 };
        match self {
            Self::EndpointDiscovery { major, minor, filter } => {
                let filter = set(filter.info, 0x01)
                    | set(filter.identity, 0x02)
                    | set(filter.name, 0x04)
                    | set(filter.instance, 0x08)
                    | set(filter.configuration, 0x10);
                Packet::from_bytes(&[head, 0x00], &[major, minor, 0, 0, 0, filter])
            }
            Self::EndpointInfo(info) => {
                let blocks = set(info.static_blocks, 0x80) | info.blocks.get();
                let protocols = set(info.midi2, 2) | set(info.midi1, 1);
                let times = set(info.receives_jr, 2) | set(info.sends_jr, 1);
                Packet::from_bytes(&[head, 0x01], &[info.major, info.minor, blocks, 0, protocols, times])
            }
            Self::DeviceIdentity(DeviceIdentity { manufacturer, family, model, revision }) => {
                let ([a, b, c], [d, e, f, g]) = (manufacturer.map(U7::get), revision.map(U7::get));
                let numbers = [family.low(), family.high(), model.low(), model.high()].map(U7::get);
                let [h, i, j, k] = numbers;
                Packet::from_bytes(&[head, 0x02], &[0, 0, 0, a, b, c, h, i, j, k, d, e, f, g])
            }
            Self::EndpointName { bytes, .. } => Packet::from_bytes(&[head, 0x03], bytes.as_slice()),
            Self::ProductInstanceId { bytes, .. } => Packet::from_bytes(&[head, 0x04], bytes.as_slice()),
            Self::ConfigurationRequest(wanted) => Packet::from_bytes(&[head, 0x05], &wanted.bytes()),
            Self::ConfigurationNotification(present) => Packet::from_bytes(&[head, 0x06], &present.bytes()),
            Self::BlockDiscovery { block, info, name } => Packet::from_bytes(&[head, 0x10], &[block, set(info, 1) | set(name, 2)]),
            Self::BlockInfo(info) => {
                let block = set(info.active, 0x80) | info.block.get();
                let marks = info.hint.bits().get() << 4 | info.midi1.bits().get() << 2 | info.direction.bits().get();
                Packet::from_bytes(&[head, 0x11], &[block, marks, info.first_group, info.groups, info.ci_version, info.sysex8_streams])
            }
            Self::BlockName { block, bytes, .. } => Packet::from_bytes(&[head, 0x12, block], bytes.as_slice()),
            Self::StartOfClip => Packet::from_bytes(&[head, 0x20], &[]),
            Self::EndOfClip => Packet::from_bytes(&[head, 0x21], &[]),
        }
    }

    /// Splits the name of an endpoint into packets of 14 bytes each. It may have up to [`Stream::LARGEST_ENDPOINT_NAME`] bytes.
    ///
    /// The standard requires composed characters (Unicode form NFC). This is not tested: call `compose`
    /// first if your text may have others.
    pub fn endpoint_name(name: &str) -> Result<impl Iterator<Item = Packet>, CutFault> {
        check_text(name, Self::LARGEST_ENDPOINT_NAME)?;
        Ok(Cut::new(name.as_bytes()).map(|(form, bytes)| Self::EndpointName { form, bytes }.packet()))
    }

    /// Splits a Product Instance Id, best the serial number of the device, into packets of 14 bytes each. It may have up to
    /// [`Stream::LARGEST_INSTANCE_ID`] bytes, all of them ASCII from 32 to 126.
    pub fn product_instance_id(id: &str) -> Result<impl Iterator<Item = Packet>, CutFault> {
        check_text(id, Self::LARGEST_INSTANCE_ID)?;
        if id.bytes().any(|byte| !(32..=126).contains(&byte)) {
            return Err(CutFault::Byte);
        }
        Ok(Cut::new(id.as_bytes()).map(|(form, bytes)| Self::ProductInstanceId { form, bytes }.packet()))
    }

    /// Splits the name of a function block into packets of 13 bytes each. It may have up to [`Stream::LARGEST_BLOCK_NAME`]
    /// bytes. About composed characters see [`Stream::endpoint_name`].
    pub fn block_name(block: u8, name: &str) -> Result<impl Iterator<Item = Packet>, CutFault> {
        check_text(name, Self::LARGEST_BLOCK_NAME)?;
        Ok(Cut::new(name.as_bytes()).map(move |(form, bytes)| Self::BlockName { block, form, bytes }.packet()))
    }

    /// The name in the standard.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::EndpointDiscovery { .. } => "Endpoint Discovery",
            Self::EndpointInfo(_) => "Endpoint Info Notification",
            Self::DeviceIdentity(_) => "Device Identity Notification",
            Self::EndpointName { .. } => "Endpoint Name Notification",
            Self::ProductInstanceId { .. } => "Product Instance Id Notification",
            Self::ConfigurationRequest(_) => "Stream Configuration Request",
            Self::ConfigurationNotification(_) => "Stream Configuration Notification",
            Self::BlockDiscovery { .. } => "Function Block Discovery",
            Self::BlockInfo(_) => "Function Block Info Notification",
            Self::BlockName { .. } => "Function Block Name Notification",
            Self::StartOfClip => "Start of Clip",
            Self::EndOfClip => "End of Clip",
        }
    }
}

impl Configuration {
    const fn bytes(self) -> [u8; 2] {
        let times = match (self.receives_jr, self.sends_jr) {
            (false, false) => 0,
            (false, true) => 1,
            (true, false) => 2,
            (true, true) => 3,
        };
        [self.protocol.bits(), times]
    }
}

shown!(Stream, InterfaceHint);
