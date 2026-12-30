//! Type 2: the channel messages of MIDI 1.0.

use super::{Packet, PacketMessage};
use crate::{
    message::channel::{ChannelKind, ChannelMessage},
    value::{Group, U7},
};

/// A channel message of MIDI 1.0 in a packet. As in MIDI 1.0, a Note On with velocity 0 ends a note.
///
/// The top bit of a data byte is reserved here. So if a byte is above 127, its low seven bits are used, and
/// [`Packet::reserved_bits`] shows that the top bit was set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Voice1 {
    /// The group that the message is for.
    pub group: Group,
    /// The message.
    pub message: ChannelMessage,
}

#[inline]
pub(super) fn read(packet: Packet) -> PacketMessage {
    let [head, status, first, second] = packet.first();
    // The top bit of the data bytes is a reserved bit here (M2-104 table 28), no fault.
    match ChannelMessage::from_parts(status, U7::low_bits(first), U7::low_bits(second)) {
        Some(message) => PacketMessage::Voice1(Voice1 { group: Group::low_bits(head), message }),
        None => PacketMessage::Reserved(packet),
    }
}

impl Voice1 {
    /// The packet with this message.
    #[inline]
    #[must_use]
    pub fn packet(self) -> Packet {
        let (first, second) = self.message.data();
        Packet::one([0x20 | self.group.get(), self.message.status(), first.get(), second.map_or(0, U7::get)])
    }

    /// The name in the standard.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self.message.kind {
            ChannelKind::NoteOff { .. } => "Note Off",
            ChannelKind::NoteOn { .. } => "Note On",
            ChannelKind::KeyPressure { .. } => "Poly Pressure",
            ChannelKind::Control { .. } => "Control Change",
            ChannelKind::Program { .. } => "Program Change",
            ChannelKind::ChannelPressure { .. } => "Channel Pressure",
            ChannelKind::PitchBend { .. } => "Pitch Bend",
        }
    }
}

shown!(Voice1);
