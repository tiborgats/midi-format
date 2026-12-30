//! Joins the parts of System Exclusive messages.

use alloc::vec::Vec;

use super::{SysExEnd, SysExPart};
use crate::mem::{self, OutOfMemory};

/// Joins the parts of System Exclusive messages that [`ByteStream`](super::ByteStream) gives. You need it only if you want each
/// message whole.
///
/// Only [`SysExBuffer::new`] allocates memory.
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use midi_format::live::{ByteStream, Joined, Live, SysExBuffer};
///
/// let mut stream = ByteStream::new();
/// let mut buffer = SysExBuffer::new(1024)?;
/// for piece in [&[0xF0, 0x43][..], &[0x10, 0x4C, 0xF7]] {
///     stream.read(piece, |live| {
///         if let Live::SysEx(part) = live {
///             match buffer.join(part) {
///                 Joined::GoesOn => {}
///                 Joined::Whole(message) => assert_eq!(message, [0x43, 0x10, 0x4C]),
///                 // Its beginning or its end is missing, or it is longer than the 1024 bytes.
///                 Joined::Cut(_) | Joined::NoBeginning | Joined::TooLong => println!("a message that is not whole"),
///             }
///         }
///     });
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct SysExBuffer {
    bytes: Vec<u8>,
    largest: usize,
    state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// No message is open.
    Closed,
    Open,
    /// The rest of the open message is skipped: the message was reported already.
    Passing,
}

/// What [`SysExBuffer::join`] gives for a part. Every message that ends gives exactly one result other than [`Joined::GoesOn`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Joined<'a> {
    /// Nothing to do: more parts follow, or this is the rest of a message that was already reported as [`Joined::TooLong`] or
    /// [`Joined::NoBeginning`].
    GoesOn,
    /// The whole message, without `F0` and `F7`. You can pass it to [`SysEx::split`](crate::message::sysex::SysEx::split) or
    /// [`Universal::read`](crate::message::universal::Universal::read).
    Whole(&'a [u8]),
    /// The message ended without `F7`. These are the bytes that came; some may be missing.
    Cut(&'a [u8]),
    /// The message is longer than the buffer and was dropped. Reported at the first part that does not fit.
    TooLong,
    /// The first part of the message was never given, so the message was dropped.
    NoBeginning,
}

impl SysExBuffer {
    /// Allocates memory for messages of up to `largest` data bytes, not counting `F0` and `F7`. Longer messages are reported as
    /// [`Joined::TooLong`].
    pub fn new(largest: usize) -> Result<Self, OutOfMemory> {
        let mut bytes = Vec::new();
        mem::reserve_exact(&mut bytes, largest)?;
        Ok(Self { bytes, largest, state: State::Closed })
    }

    /// Adds the next part, and gives the message when this was its last part.
    ///
    /// A first part always begins a new message. If the message before it has not ended, which happens only after
    /// [`ByteStream::reset`](super::ByteStream::reset), that message is dropped without a report.
    pub fn join(&mut self, part: SysExPart<'_>) -> Joined<'_> {
        if part.first {
            self.bytes.clear();
            self.state = State::Open;
        }
        let before = self.state;
        self.state = match part.end {
            SysExEnd::GoesOn => State::Passing,
            SysExEnd::Complete | SysExEnd::Cut => State::Closed,
        };
        match before {
            State::Passing => return Joined::GoesOn,
            State::Closed => return Joined::NoBeginning,
            State::Open => {}
        }
        let fits = self.largest.checked_sub(self.bytes.len()).is_some_and(|room| part.bytes.len() <= room);
        // There is room already, so this takes no memory.
        if !fits || mem::extend(&mut self.bytes, part.bytes).is_err() {
            return Joined::TooLong;
        }
        match part.end {
            SysExEnd::GoesOn => {
                self.state = State::Open;
                Joined::GoesOn
            }
            SysExEnd::Complete => Joined::Whole(&self.bytes),
            SysExEnd::Cut => Joined::Cut(&self.bytes),
        }
    }
}
