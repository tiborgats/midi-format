//! Reads a single message that is given whole.

use crate::{
    message::{channel::ChannelMessage, system::SystemMessage},
    numbered::Numbering,
    value::U7,
};

/// A whole message of MIDI 1.0: [`from_bytes`] gives it, and [`ByteWriter::write`](super::ByteWriter::write) takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Message<'a> {
    /// A channel message.
    Channel(ChannelMessage),
    /// A system message, which may be [`SystemMessage::Undefined`].
    System(SystemMessage),
    /// A System Exclusive message: the bytes between `F0` and `F7`.
    SysEx(&'a [u8]),
}

impl From<ChannelMessage> for Message<'_> {
    fn from(message: ChannelMessage) -> Self {
        Self::Channel(message)
    }
}

impl From<SystemMessage> for Message<'_> {
    fn from(message: SystemMessage) -> Self {
        Self::System(message)
    }
}

/// Why [`from_bytes`] refused the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NotOneMessage {
    /// There are no bytes.
    Empty,
    /// The first byte cannot begin a message: it is a data byte (below 128) or `F7`.
    NoStatus,
    /// Data bytes are missing, or the `F7` at the end of a System Exclusive message.
    TooShort,
    /// There is a status byte (128 or above) in the middle of the message.
    StatusInside,
    /// There are more bytes after the message, and not all of them are 0.
    TooLong,
}

impl core::fmt::Display for NotOneMessage {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Empty => "empty buffer",
            Self::NoStatus => "first byte is not a valid status byte",
            Self::TooShort => "truncated message (missing bytes)",
            Self::StatusInside => "unexpected status byte inside message",
            Self::TooLong => "non-zero trailing bytes follow the message",
        })
    }
}

impl core::error::Error for NotOneMessage {}

/// Reads a single message that your system, or the host of a plug-in, passes whole.
///
/// It must begin with its status byte. Zeros after the message are ignored, because many systems pass a field of a fixed size.
pub fn from_bytes(bytes: &[u8]) -> Result<Message<'_>, NotOneMessage> {
    let (status, behind) = bytes.split_first().ok_or(NotOneMessage::Empty)?;
    let is_sysex = *status == 0xF0;
    let size = match ChannelMessage::data_len(*status).or(SystemMessage::data_len(*status)) {
        Some(size) => size,
        None if is_sysex => behind.iter().place_of(|byte| *byte >= 0x80).ok_or(NotOneMessage::TooShort)?,
        None => return Err(NotOneMessage::NoStatus),
    };
    let (data, mut behind) = behind.split_at_checked(size).ok_or(NotOneMessage::TooShort)?;
    if is_sysex {
        behind = behind.strip_prefix(&[0xF7]).ok_or(NotOneMessage::StatusInside)?;
    }
    // A System Exclusive message was cut at its first status byte.
    if !is_sysex && data.iter().any(|byte| *byte >= 0x80) {
        return Err(NotOneMessage::StatusInside);
    }
    if behind.iter().any(|byte| *byte != 0) {
        return Err(NotOneMessage::TooLong);
    }
    if is_sysex {
        return Ok(Message::SysEx(data));
    }
    let mut data = data.iter().map(|byte| U7::low_bits(*byte));
    let (first, second) = (data.next().unwrap_or(U7::MIN), data.next().unwrap_or(U7::MIN));
    let channel = ChannelMessage::from_parts(*status, first, second).map(Message::Channel);
    channel.or(SystemMessage::from_parts(*status, first, second).map(Message::System)).ok_or(NotOneMessage::NoStatus)
}
