//! Type 0: utility messages, which have no group.

use core::num::NonZeroU16;

use super::{Packet, PacketMessage, U20};

/// A utility message. JR means Jitter Reduction: the sender adds its time, so that the receiver can even out delays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Utility {
    /// Status 0: does nothing.
    Noop,
    /// Status 1: the current time of the sender in units of 32 µs. It begins again at 0 after 2.09712 s.
    JrClock(u16),
    /// Status 2: the time of the messages after this one, in units of 32 µs like [`Utility::JrClock`].
    JrTimestamp(u16),
    /// Status 3: how many ticks a quarter note has, for [`Utility::DeltaClockstamp`]. `None` is 0, which is reserved.
    TicksPerQuarter(Option<NonZeroU16>),
    /// Status 4: the ticks since the last event. Used in `.midi2` files.
    DeltaClockstamp(U20),
}

pub(super) fn read(packet: Packet) -> PacketMessage {
    let [_, status, high, low] = packet.first();
    let short = u16::from_be_bytes([high, low]);
    PacketMessage::Utility(match status >> 4 {
        0 => Utility::Noop,
        1 => Utility::JrClock(short),
        2 => Utility::JrTimestamp(short),
        3 => Utility::TicksPerQuarter(NonZeroU16::new(short)),
        4 => Utility::DeltaClockstamp(U20::low_bits(u32::from_be_bytes([0, status, high, low]))),
        _ => return PacketMessage::Reserved(packet),
    })
}

impl Utility {
    /// The packet with this message.
    #[inline]
    #[must_use]
    pub fn packet(self) -> Packet {
        let short = |status, value: u16| {
            let [high, low] = value.to_be_bytes();
            [0, status, high, low]
        };
        let bytes = match self {
            Self::Noop => [0; 4],
            Self::JrClock(time) => short(0x10, time),
            Self::JrTimestamp(time) => short(0x20, time),
            Self::TicksPerQuarter(ticks) => short(0x30, ticks.map_or(0, NonZeroU16::get)),
            Self::DeltaClockstamp(ticks) => {
                let [_, top, high, low] = ticks.get().to_be_bytes();
                [0, 0x40 | top, high, low]
            }
        };
        Packet::one(bytes)
    }

    /// The name in the standard.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Noop => "NOOP",
            Self::JrClock(_) => "JR Clock",
            Self::JrTimestamp(_) => "JR Timestamp",
            Self::TicksPerQuarter(_) => "Delta Clockstamp Ticks Per Quarter Note",
            Self::DeltaClockstamp(_) => "Delta Clockstamp",
        }
    }
}

shown!(Utility);
