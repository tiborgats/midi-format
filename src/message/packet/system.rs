//! Type 1: System Common and System Real Time.

use super::{Packet, PacketMessage};
use crate::{
    message::system::{QuarterFrame, SystemMessage},
    value::{Group, U7, U14},
};

/// A system message in a packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct System {
    /// The group that the message is for.
    pub group: Group,
    /// The message. A packet with an undefined status is not read as this, but as [`PacketMessage::Reserved`].
    pub message: SystemMessage,
}

pub(super) fn read(packet: Packet) -> PacketMessage {
    let [head, status, first, second] = packet.first();
    // The bytes behind the message are reserved, so only those that belong to it are judged.
    let message = match status {
        0xF1 => U7::new(first).map(|data| SystemMessage::QuarterFrame(QuarterFrame::from_data(data))),
        0xF2 => U7::new(first).zip(U7::new(second)).map(|(low, high)| SystemMessage::SongPosition(U14::from_parts(high, low))),
        0xF3 => U7::new(first).map(SystemMessage::SongSelect),
        _ => match SystemMessage::from_parts(status, U7::MIN, U7::MIN) {
            None | Some(SystemMessage::Undefined(_)) => return PacketMessage::Reserved(packet),
            known => known,
        },
    };
    match message {
        Some(message) => PacketMessage::System(System { group: Group::low_bits(head), message }),
        None => PacketMessage::Damaged(packet),
    }
}

impl System {
    /// The packet with this message.
    #[inline]
    #[must_use]
    pub fn packet(self) -> Packet {
        let mut bytes = [0; 4];
        let said = self.message.to_bytes();
        for (to, from) in bytes.iter_mut().zip([0x10 | self.group.get()].iter().chain(said.as_slice())) {
            *to = *from;
        }
        Packet::one(bytes)
    }

    /// The name in the standard. `None` for an undefined status.
    #[must_use]
    pub const fn name(&self) -> Option<&'static str> {
        Some(match self.message {
            SystemMessage::QuarterFrame(_) => "MIDI Time Code",
            SystemMessage::SongPosition(_) => "Song Position Pointer",
            SystemMessage::SongSelect(_) => "Song Select",
            SystemMessage::TuneRequest => "Tune Request",
            SystemMessage::Clock => "Timing Clock",
            SystemMessage::Start => "Start",
            SystemMessage::Continue => "Continue",
            SystemMessage::Stop => "Stop",
            SystemMessage::ActiveSensing => "Active Sensing",
            SystemMessage::Reset => "Reset",
            SystemMessage::Undefined(_) => return None,
        })
    }
}

/// Whether it is a packet of System Real Time: a status of `F8` to `FF`. `F9` and `FD` have no meaning, but the standard counts them
/// among these too (MIDI 1.0, table 7; M2-104, table 17), so they interrupt nothing either.
pub(crate) fn is_real_time(packet: Packet) -> bool {
    let [head, status, _, _] = packet.first();
    head >> 4 == 1 && status >= 0xF8
}
