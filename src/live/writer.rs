//! Turns messages into the bytes of MIDI 1.0.

use super::{Message, SysExEnd, SysExPart};
use crate::{
    message::{
        channel::ChannelMessage,
        sysex::is_data,
        system::{ShortBytes, SystemMessage},
    },
    words::Many,
};

/// Why a message was not written. The writer and the buffer are unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SendFault {
    /// The buffer is too small.
    DoesNotFit {
        /// How many bytes the message needs.
        needed: usize,
    },
    /// A System Exclusive message has begun and not ended. Until its end only real-time messages can be sent, because any other
    /// message would end it.
    SysExOpen,
    /// A part was given that is not the first, but no System Exclusive message has begun.
    NoSysEx,
    /// The data of a System Exclusive message contain a byte above 127, which would end the message.
    StatusByte,
}

impl core::fmt::Display for SendFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::DoesNotFit { needed } => write!(f, "buffer too small for message (needs {})", Many(*needed, "byte")),
            Self::SysExOpen => f.write_str("a System Exclusive message is still open"),
            Self::NoSysEx => f.write_str("System Exclusive continuation without a starting part"),
            Self::StatusByte => f.write_str("System Exclusive data contains a byte above 127 (0x7F)"),
        }
    }
}

impl core::error::Error for SendFault {}

/// Turns messages into the bytes of MIDI 1.0, for you to send. Use one for each connection.
///
/// Every message gets its status byte, unless you make the writer with [`Self::with_running_status`].
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use midi_format::{live::ByteWriter, message::{ChannelKind, ChannelMessage}, value::{Channel, U7}};
///
/// let mut writer = ByteWriter::new();
/// const KEY: U7 = U7::new(60).unwrap();
/// const VELOCITY: U7 = U7::new(64).unwrap();
/// let note = ChannelKind::NoteOn { key: KEY, velocity: VELOCITY };
/// let bytes = writer.channel(ChannelMessage { channel: Channel::MIN, kind: note })?;
/// // Send this to the instrument.
/// assert_eq!(bytes.as_slice(), [0x90, 60, 64]);
/// # Ok(())
/// # }
/// ```
///
/// Sending MIDI 1.0 bytes and MIDI 2.0 UMP packets (zero heap allocation):
///
/// ```
/// use midi_format::{
///     live::ByteWriter,
///     message::{
///         ChannelKind, ChannelMessage,
///         packet::{Attribute, Voice2, Voice2Kind},
///     },
///     value::{Channel, Group, U7},
/// };
///
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     const KEY: U7 = U7::new(60).unwrap();
///     const VELOCITY: U7 = U7::new(64).unwrap();
///
///     // MIDI 1.0: encode to 1–3 wire bytes (use `with_running_status` for 5-pin DIN).
///     let mut writer = ByteWriter::new();
///     let msg = ChannelMessage { channel: Channel::MIN, kind: ChannelKind::NoteOn { key: KEY, velocity: VELOCITY } };
///     let bytes = writer.channel(msg)?;
///     assert_eq!(bytes.as_slice(), [0x90, 60, 64]);
///
///     // MIDI 2.0: encode to 1–4 32-bit UMP words.
///     let packet = Voice2 {
///         group: Group::MIN,
///         channel: Channel::MIN,
///         kind: Voice2Kind::NoteOn { key: KEY, velocity: 0xC000, attribute: Attribute::None },
///     }
///     .packet();
///     assert_eq!(packet.words(), [0x4090_3C00, 0xC000_0000]);
///     Ok(())
/// }
/// ```
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ByteWriter {
    /// How many channel messages in a row may lack the status byte.
    most: u16,
    /// How many have been written without it since the last status byte.
    bare: u16,
    /// The status byte that the receiver remembers; 0 for none.
    status: u8,
    is_open: bool,
}

impl ByteWriter {
    /// Writes a status byte with every message.
    #[must_use]
    pub const fn new() -> Self {
        Self::with_running_status(0)
    }

    /// Leaves out the status byte if it is the same as in the message before (*running status*), for at most `most` messages in
    /// a row.
    ///
    /// Use this only for a DIN cable, the round plug with 5 pins: there it saves 320 µs for each message. The drawback is that
    /// a receiver that is plugged in later, or that lost a byte, understands nothing until the next status byte. So keep `most`
    /// small, and call [`Self::refresh`] every few seconds.
    #[must_use]
    pub const fn with_running_status(most: u16) -> Self {
        Self { most, bare: 0, status: 0, is_open: false }
    }

    /// Makes the next message begin with its status byte in any case. With running status, call this every few seconds and
    /// after an interruption of the connection.
    ///
    /// A System Exclusive message that has begun stays open. If the interruption broke it off, end it: pass an empty last part
    /// with [`SysExEnd::Cut`] to [`Self::sysex`].
    #[inline]
    pub fn refresh(&mut self) {
        self.status = 0;
    }

    /// The bytes of a channel message. The only possible error is [`SendFault::SysExOpen`].
    #[inline]
    pub fn channel(&mut self, message: ChannelMessage) -> Result<ShortBytes, SendFault> {
        if self.is_open {
            return Err(SendFault::SysExOpen);
        }
        let status = message.status();
        if status == self.status && self.bare < self.most {
            // Below `most`, so there is a number above it.
            self.bare = self.bare.saturating_add(1);
            return Ok(match message.data() {
                (first, Some(second)) => ShortBytes::two(first.get(), second),
                (first, None) => ShortBytes::one(first.get()),
            });
        }
        (self.status, self.bare) = (status, 0);
        Ok(message.to_bytes())
    }

    /// The bytes of a system message. The only possible error is [`SendFault::SysExOpen`], and it never occurs for a real-time
    /// message.
    ///
    /// Running status goes on after a real-time message, but not after a Reset, because the receiver then forgets the status
    /// byte.
    #[inline]
    pub fn system(&mut self, message: SystemMessage) -> Result<ShortBytes, SendFault> {
        if !message.is_real_time() {
            if self.is_open {
                return Err(SendFault::SysExOpen);
            }
            self.status = 0;
        } else if message == SystemMessage::Reset {
            self.status = 0;
        }
        Ok(message.to_bytes())
    }

    /// Writes a part of a System Exclusive message to the beginning of `out`, and returns how many bytes it wrote. It adds `F0`
    /// before the first part and `F7` after the last.
    ///
    /// A part with [`SysExEnd::Cut`] ends the message without `F7`. For the receiver it then ends at the next status byte.
    pub fn sysex(&mut self, part: SysExPart<'_>, out: &mut [u8]) -> Result<usize, SendFault> {
        match (part.first, self.is_open) {
            (true, true) => return Err(SendFault::SysExOpen),
            (false, false) => return Err(SendFault::NoSysEx),
            _ => {}
        }
        if !is_data(part.bytes) {
            return Err(SendFault::StatusByte);
        }
        let head: &[u8] = if part.first { &[0xF0] } else { &[] };
        let tail: &[u8] = if part.end == SysExEnd::Complete { &[0xF7] } else { &[] };
        let size = put(&[head, part.bytes, tail], out)?;
        (self.is_open, self.status) = (part.end == SysExEnd::GoesOn, 0);
        Ok(size)
    }

    /// Writes a whole message of any kind to the beginning of `out`, and returns how many bytes it wrote.
    pub fn write(&mut self, message: Message<'_>, out: &mut [u8]) -> Result<usize, SendFault> {
        let mut next = Self { ..*self };
        let bytes = match message {
            Message::Channel(message) => next.channel(message)?,
            Message::System(message) => next.system(message)?,
            Message::SysEx(bytes) => return self.sysex(SysExPart { bytes, first: true, end: SysExEnd::Complete }, out),
        };
        let size = put(&[bytes.as_slice()], out)?;
        *self = next;
        Ok(size)
    }
}

/// Copies the pieces to the beginning of `out`, or changes nothing if they do not fit.
fn put(pieces: &[&[u8]], out: &mut [u8]) -> Result<usize, SendFault> {
    // Pieces in memory are far from the largest number.
    let needed = pieces.iter().fold(0_usize, |size, piece| size.saturating_add(piece.len()));
    if needed > out.len() {
        return Err(SendFault::DoesNotFit { needed });
    }
    let mut places = out.iter_mut();
    for piece in pieces {
        for (from, to) in piece.iter().zip(places.by_ref()) {
            *to = *from;
        }
    }
    Ok(needed)
}
