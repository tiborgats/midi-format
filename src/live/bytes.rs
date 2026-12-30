//! Splits a stream of MIDI 1.0 bytes into messages.

use crate::{
    message::{channel::ChannelMessage, packet::SysEx7, system::SystemMessage},
    numbered::Numbering,
    value::U7,
};

/// What [`ByteStream::read`] gives: a message, a part of a message, or a fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Live<'a> {
    /// A channel message, such as a note, a controller or a program change. A Note On with velocity 0, which ends a note, is
    /// not turned into a Note Off: test with [`ChannelMessage::is_note_end`].
    Channel(ChannelMessage),
    /// A system message, such as clock, start or stop.
    System(SystemMessage),
    /// A part of a System Exclusive message. `SysExBuffer` joins the parts.
    SysEx(SysExPart<'a>),
    /// A byte to ignore: one to which the standard gives no meaning (`F4`, `F5`, `F9` or `FD`), or an `F7` while no System
    /// Exclusive message is open.
    ///
    /// If you pass on what you receive, send the first four as [`SystemMessage::Undefined`], and leave out an `F7` alone.
    Raw(u8),
    /// Something was wrong in the bytes.
    Fault(StreamFault),
}

/// A part of a System Exclusive message.
///
/// A message comes in several parts if its bytes are passed in several calls of [`ByteStream::read`], or if a real-time message
/// such as the clock comes in the middle of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SysExPart<'a> {
    /// The data bytes, without `F0` and `F7`: a slice of the bytes that you passed. It may be empty.
    pub bytes: &'a [u8],
    /// Whether this is the first part of the message.
    pub first: bool,
    /// Whether this is the last part of the message.
    pub end: SysExEnd,
}

/// Whether a part is the last one of its System Exclusive message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SysExEnd {
    /// More parts follow.
    GoesOn,
    /// The last part: the message ended with `F7`.
    Complete,
    /// The last part, but the message ended without `F7`, so data may be missing.
    Cut,
}

/// Turns a packet that [`ToMidi1`](crate::translate::ToMidi1) gives into a part that
/// [`ByteWriter::sysex`](super::ByteWriter::sysex) can write.
impl<'a> From<&'a SysEx7> for SysExPart<'a> {
    fn from(packet: &'a SysEx7) -> Self {
        let end = if packet.form.is_last() {
            SysExEnd::Complete
        } else {
            SysExEnd::GoesOn
        };
        Self {
            bytes: packet.bytes(),
            first: packet.form.is_first(),
            end,
        }
    }
}

/// What was wrong in a stream of bytes. Missing bytes are not made up, and reading goes on with the next message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StreamFault {
    /// Data bytes came without a status byte before them, so it is not known which message they belong to. They are dropped.
    /// Reported once, at the first of them, for all up to the next status byte.
    NoStatus,
    /// A message without all its data bytes was dropped. Reported when the next status byte comes too early, or by
    /// [`ByteStream::end_of_message`].
    Unfinished,
    /// A System Exclusive message ended without `F7`. Reported after its last part.
    SysExCut,
}

impl core::fmt::Display for StreamFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::NoStatus => "data bytes without a preceding status byte",
            Self::Unfinished => "truncated message (missing data bytes)",
            Self::SysExCut => "System Exclusive message ended without 0xF7",
        })
    }
}

impl core::error::Error for StreamFault {}

/// Where in a message the stream is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// Between two messages. A running status may be in force.
    Between,
    /// After a status byte that needs data.
    Begun,
    /// After the first of two data bytes.
    Half,
    SysEx,
    /// Among data bytes without a status byte; the fault was reported.
    Lost,
}

/// Splits the bytes of a MIDI 1.0 connection into messages. Use one for each connection and direction.
///
/// - You can pass the bytes in pieces of any size. Each message is given as soon as its last byte has come.
/// - Real-time messages, such as the clock, are given at once, even if they come in the middle of another message.
/// - Running status is understood: a sender may leave out a status byte that is the same as the one before.
/// - It takes 3 bytes and allocates no memory.
///
/// ```
/// use midi_format::live::{ByteStream, Live, SysExEnd};
///
/// let mut stream = ByteStream::new();
/// let mut data = Vec::new();
/// // A System Exclusive message comes in parts, here two, since a clock byte appears inside it.
/// stream.read(&[0xF0, 0x43, 0x10, 0xF8, 0x4C, 0xF7], |live| {
///     if let Live::SysEx(part) = live {
///         data.extend_from_slice(part.bytes);
///         if part.end == SysExEnd::Complete {
///             println!("a whole message of {} bytes", data.len());
///         }
///     }
/// });
/// assert_eq!(data, [0x43, 0x10, 0x4C]);
/// ```
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ByteStream {
    state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct State {
    /// The status in force, running or of the message that has begun; 0 for none.
    status: u8,
    first: u8,
    place: Place,
}

impl Default for State {
    fn default() -> Self {
        Self::NEW
    }
}

impl ByteStream {
    /// A stream that has received nothing yet.
    #[must_use]
    pub const fn new() -> Self {
        Self { state: State::NEW }
    }

    /// Takes the bytes that have come, and calls `each` for every message as soon as its last byte is read.
    ///
    /// One byte gives at most three results: a status byte that interrupts a System Exclusive message gives the last part of
    /// that message, the fault, and what the byte itself means.
    ///
    /// If `each` panics, the rest of the bytes of this call is lost: then call [`Self::reset`].
    #[inline]
    pub fn read<'b>(&mut self, bytes: &'b [u8], mut each: impl FnMut(Live<'b>)) {
        // Not a copy: writing it back byte by byte and reading it as a whole in the next call would cost some ns for each call.
        let state = &mut self.state;
        let mut rest = bytes;
        // Ends: each round takes a byte, but for a status byte that ends a System Exclusive message; that one is
        // taken in the next round, because the message is closed then.
        while let Some((byte, behind)) = rest.split_first() {
            // Most messages lie whole in one piece: a note is taken in one step, with its own status or a running one.
            let (status, data) = if *byte < 0x80 {
                (state.status, rest)
            } else {
                (*byte, behind)
            };
            if let (0x80..=0xBF | 0xE0..=0xEF, [first @ ..0x80, second @ ..0x80, behind @ ..]) =
                (status, data)
                && state.place == Place::Between
            {
                state.status = status;
                each(state.short(*first, *second));
                rest = behind;
                continue;
            }
            rest = match *byte {
                ..=0xF7 if state.place == Place::SysEx => state.part(rest, false, &mut each),
                byte @ ..0x80 => {
                    if let Some((first, second)) = state.data(byte, &mut each) {
                        each(state.short(first, second));
                    }
                    behind
                }
                byte @ 0xF8.. => {
                    each(alone(byte));
                    behind
                }
                byte => state.status(byte, behind, &mut each),
            };
        }
    }

    /// Tells the stream that a message must end here. Call it after each message if your system hands over whole messages.
    ///
    /// An unfinished message is then reported and dropped, and does not take its missing bytes from the next one. If the rest
    /// of its data bytes come after all, they are reported as [`StreamFault::NoStatus`]. Between two messages this does
    /// nothing, and running status goes on.
    #[inline]
    pub fn end_of_message(&mut self, mut each: impl FnMut(Live<'static>)) {
        let place = self.state.place;
        if place == Place::Between {
            return;
        }
        self.reset();
        match place {
            Place::Between | Place::Lost => {}
            Place::Begun | Place::Half => each(Live::Fault(StreamFault::Unfinished)),
            Place::SysEx => {
                each(Live::SysEx(SysExPart {
                    bytes: &[],
                    first: false,
                    end: SysExEnd::Cut,
                }));
                each(Live::Fault(StreamFault::SysExCut));
            }
        }
    }

    /// Forgets everything received. Call it after an interruption of the connection. An unfinished message is dropped without a
    /// report.
    #[inline]
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

#[cfg(feature = "alloc")]
impl ByteStream {
    /// Whether the next data byte belongs to a System Exclusive message.
    pub(super) fn is_in_sysex(&self) -> bool {
        self.state.place == Place::SysEx
    }
}

impl State {
    const NEW: Self = Self {
        status: 0,
        first: 0,
        place: Place::Between,
    };

    /// Takes a data byte outside System Exclusive messages. Gives the data of a message that is whole with it, 0 for the
    /// second byte where it has only one.
    #[inline]
    fn data<'b>(&mut self, byte: u8, each: &mut impl FnMut(Live<'b>)) -> Option<(u8, u8)> {
        match (self.place, self.status) {
            (Place::Half, _) => return Some((self.first, byte)),
            (Place::Lost, _) => {}
            (_, 0) => {
                self.place = Place::Lost;
                each(Live::Fault(StreamFault::NoStatus));
            }
            (_, 0xC0..=0xDF | 0xF1 | 0xF3) => return Some((byte, 0)),
            _ => (self.first, self.place) = (byte, Place::Half),
        }
        None
    }

    /// The message with the status in force and these data bytes.
    #[inline]
    fn short(&mut self, first: u8, second: u8) -> Live<'static> {
        let (status, first, second) = (self.status, U7::low_bits(first), U7::low_bits(second));
        self.place = Place::Between;
        if let Some(message) = ChannelMessage::from_parts(status, first, second) {
            return Live::Channel(message);
        }
        self.status = 0;
        SystemMessage::from_parts(status, first, second).map_or(Live::Raw(status), Live::System)
    }

    /// Takes a status byte from `80` to `F7` outside System Exclusive messages, and gives what is still to be read.
    #[inline]
    fn status<'b>(
        &mut self,
        byte: u8,
        behind: &'b [u8],
        each: &mut impl FnMut(Live<'b>),
    ) -> &'b [u8] {
        if matches!(self.place, Place::Begun | Place::Half) {
            each(Live::Fault(StreamFault::Unfinished));
        }
        (self.status, self.place) = (byte, Place::Begun);
        if matches!(byte, 0xF0 | 0xF4..) {
            (self.status, self.place) = (0, Place::Between);
            if byte == 0xF0 {
                return self.part(behind, true, each);
            }
            each(alone(byte));
        }
        behind
    }

    /// Gives the part of an open System Exclusive message at the beginning of `bytes`, up to the next status byte. That
    /// is still to be read, unless it is `F7`.
    #[inline]
    fn part<'b>(
        &mut self,
        bytes: &'b [u8],
        first: bool,
        each: &mut impl FnMut(Live<'b>),
    ) -> &'b [u8] {
        let size = bytes
            .iter()
            .place_of(|byte| *byte >= 0x80)
            .unwrap_or(bytes.len());
        let (data, rest) = bytes.split_at_checked(size).unwrap_or((bytes, &[]));
        let (end, place, rest) = match rest {
            [0xF7, behind @ ..] => (SysExEnd::Complete, Place::Between, behind),
            [..=0xF6, ..] => (SysExEnd::Cut, Place::Between, rest),
            _ => (SysExEnd::GoesOn, Place::SysEx, rest),
        };
        self.place = place;
        each(Live::SysEx(SysExPart {
            bytes: data,
            first,
            end,
        }));
        if end == SysExEnd::Cut {
            each(Live::Fault(StreamFault::SysExCut));
        }
        rest
    }
}

/// What a status byte from `F4` on says that is a message by itself.
#[inline]
const fn alone(byte: u8) -> Live<'static> {
    match SystemMessage::from_parts(byte, U7::MIN, U7::MIN) {
        None | Some(SystemMessage::Undefined(_)) => Live::Raw(byte),
        Some(message) => Live::System(message),
    }
}
