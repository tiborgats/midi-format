//! Reads and writes `.syx` files, which usually hold settings and sounds of a synthesizer. Such a file is a row of System
//! Exclusive messages, each from `F0` to `F7`, with nothing between them.
//!
//! The format has no header, so [`crate::read::read`] cannot recognise it. Use [`read()`] and [`write()`] of this module.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use midi_format::live::syx;
//!
//! let file = syx::write([&[0x43, 0x10, 0x4C][..]])?;
//! assert_eq!(file, [0xF0, 0x43, 0x10, 0x4C, 0xF7]);
//!
//! let read = syx::read(&file)?;
//! for (place, fault) in read.faults() {
//!     println!("{place:x?}: {fault}");
//! }
//! assert_eq!(read.messages().next(), Some(&[0x43, 0x10, 0x4C][..]));
//! # Ok(())
//! # }
//! ```

use alloc::vec::Vec;
use core::ops::Range;

use super::{ByteStream, Live, StreamFault, SysExEnd};
use crate::{
    mem::{self, OutOfMemory},
    message::{
        channel::ChannelMessage,
        sysex::{Frame, SysExFault, close, content, is_data, open},
        system::SystemMessage,
    },
    numbered::Numbering,
};

/// The content of a `.syx` file. [`Syx::messages`] gives its messages, [`Syx::faults`] what is wrong.
#[derive(Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Syx {
    /// The whole file, split into pieces: in order, without gaps and without overlaps.
    pub pieces: Vec<Piece>,
    /// Real-time messages, such as the clock, in the middle of a piece. They do not belong in such a file. The number is the
    /// position of the byte in the file, counted from 0.
    pub inside: Vec<(usize, Short)>,
}

/// A piece of the file.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Piece {
    /// Its bytes in the file, counted from 0, `F0` and `F7` included.
    pub bytes: Range<usize>,
    /// What it is.
    pub kind: PieceKind,
}

/// What a piece of the file is.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PieceKind {
    /// A whole System Exclusive message: its data without `F0` and `F7`.
    SysEx(Vec<u8>),
    /// A System Exclusive message that ended without `F7`: the data that are there. The fault is [`StreamFault::SysExCut`].
    Cut(Vec<u8>),
    /// A message of another kind, which does not belong in such a file.
    Other(Short),
    /// A message without all its data bytes. The fault is [`StreamFault::Unfinished`].
    Unfinished,
    /// Data bytes without a status byte before them. The fault is [`StreamFault::NoStatus`].
    NoStatus,
}

/// A message in a `.syx` file that is not System Exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Short {
    /// A channel message.
    Channel(ChannelMessage),
    /// A system message.
    System(SystemMessage),
    /// A byte without a meaning: see [`Live::Raw`].
    Raw(u8),
}

impl Syx {
    /// The data of all whole System Exclusive messages, in order, without `F0` and `F7`.
    pub fn messages(&self) -> impl Iterator<Item = &[u8]> {
        self.pieces.iter().filter_map(|piece| match &piece.kind {
            PieceKind::SysEx(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
    }

    /// All faults, in the order of the file, each with the positions of its bytes, counted from 0. Whole messages of another
    /// kind are not in this list: [`Syx::is_exact`] tells whether there are any.
    pub fn faults(&self) -> impl Iterator<Item = (Range<usize>, StreamFault)> {
        self.pieces.iter().filter_map(|piece| {
            let fault = match piece.kind {
                PieceKind::SysEx(_) | PieceKind::Other(_) => return None,
                PieceKind::Cut(_) => StreamFault::SysExCut,
                PieceKind::Unfinished => StreamFault::Unfinished,
                PieceKind::NoStatus => StreamFault::NoStatus,
            };
            Some((piece.bytes.start..piece.bytes.end, fault))
        })
    }

    /// Whether the file contains whole System Exclusive messages and nothing else.
    #[must_use]
    pub fn is_exact(&self) -> bool {
        self.inside.is_empty() && self.pieces.iter().all(|piece| matches!(piece.kind, PieceKind::SysEx(_)))
    }
}

/// Reads a `.syx` file. Nothing in it is skipped: what does not belong there is in [`Syx::pieces`] or [`Syx::inside`].
///
/// A good file needs little more memory than its size. A malicious one, of nothing but `F0`, needs up to 150 times its size: if
/// you do not know where a file comes from, check its size first.
pub fn read(bytes: &[u8]) -> Result<Syx, OutOfMemory> {
    let (mut stream, mut reader) = (ByteStream::new(), Reader::default());
    let (mut rest, mut at) = (bytes, 0_usize);
    // Ends: `size` is at least 1: the first byte is none that ends the data.
    while let Some(byte) = rest.first() {
        // Byte by byte, so that the place of each result is known; only inside a message up to the next status byte.
        let size = if *byte < 0x80 && stream.is_in_sysex() {
            rest.iter().place_of(|byte| *byte >= 0x80).unwrap_or(rest.len())
        } else {
            1
        };
        let Some((piece, behind)) = rest.split_at_checked(size) else { break };
        if matches!(byte, 0x80..=0xF7) {
            reader.end_lost(at)?;
        }
        // Never above the size of the file.
        let end = at.saturating_add(size);
        let mut result = Ok(());
        stream.read(piece, |live| {
            if result.is_ok() {
                result = reader.take(live, at, end);
            }
        });
        result?;
        (rest, at) = (behind, end);
    }
    reader.end_lost(at)?;
    let mut result = Ok(());
    stream.end_of_message(|live| {
        if result.is_ok() {
            result = reader.take(live, at, at);
        }
    });
    result?;
    Ok(reader.syx)
}

#[derive(Default)]
struct Reader {
    syx: Syx,
    /// Where the next piece begins: at the end of the last.
    start: usize,
    /// The data of the open System Exclusive message.
    sysex: Vec<u8>,
    /// Whether the bytes from `start` on have no status.
    is_lost: bool,
}

impl Reader {
    /// Takes what the stream gives for the bytes from `at` to `end`.
    fn take(&mut self, live: Live<'_>, at: usize, end: usize) -> Result<(), OutOfMemory> {
        let short = match live {
            Live::Channel(message) => Short::Channel(message),
            Live::System(message) => Short::System(message),
            Live::Raw(byte) => Short::Raw(byte),
            Live::SysEx(part) => {
                mem::extend(&mut self.sysex, part.bytes)?;
                return match part.end {
                    SysExEnd::GoesOn => Ok(()),
                    SysExEnd::Complete => {
                        let bytes = core::mem::take(&mut self.sysex);
                        self.piece(end, PieceKind::SysEx(bytes))
                    }
                    SysExEnd::Cut => {
                        let bytes = core::mem::take(&mut self.sysex);
                        self.piece(at, PieceKind::Cut(bytes))
                    }
                };
            }
            Live::Fault(StreamFault::Unfinished) => return self.piece(at, PieceKind::Unfinished),
            Live::Fault(StreamFault::NoStatus) => {
                self.is_lost = true;
                return Ok(());
            }
            // Told by the piece before.
            Live::Fault(StreamFault::SysExCut) => return Ok(()),
        };
        let is_real_time = match short {
            Short::Channel(_) => false,
            Short::System(message) => message.is_real_time(),
            Short::Raw(byte) => byte >= 0xF8,
        };
        if is_real_time && self.start < at {
            return mem::push(&mut self.syx.inside, (at, short));
        }
        self.piece(end, PieceKind::Other(short))
    }

    /// Ends a run of data bytes without a status byte, if there is one.
    fn end_lost(&mut self, at: usize) -> Result<(), OutOfMemory> {
        if core::mem::take(&mut self.is_lost) { self.piece(at, PieceKind::NoStatus) } else { Ok(()) }
    }

    fn piece(&mut self, end: usize, kind: PieceKind) -> Result<(), OutOfMemory> {
        let start = core::mem::replace(&mut self.start, end);
        mem::push(&mut self.syx.pieces, Piece { bytes: start..end, kind })
    }
}

/// Why [`write()`] failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WriteFault {
    /// Memory ran out.
    Memory,
    /// The data of a message contain a byte above 127, which would end the message.
    StatusByte {
        /// Which message, counted from 0.
        message: usize,
    },
}

impl core::fmt::Display for WriteFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Memory => core::fmt::Display::fmt(&SysExFault::Memory, f),
            Self::StatusByte { message } => write!(f, "message {message}: {}", SysExFault::StatusByte),
        }
    }
}

impl core::error::Error for WriteFault {}

impl From<OutOfMemory> for WriteFault {
    fn from(_: OutOfMemory) -> Self {
        Self::Memory
    }
}

/// Writes a `.syx` file with these messages. Each may be given with or without its `F0` and `F7`.
pub fn write<'a>(messages: impl IntoIterator<Item = &'a [u8]>) -> Result<Vec<u8>, WriteFault> {
    let (mut out, mut number) = (Vec::new(), 0_usize);
    for message in messages {
        let data = content(message);
        if !is_data(data) {
            return Err(WriteFault::StatusByte { message: number });
        }
        open(Frame::Cable, &mut out)?;
        mem::extend(&mut out, data)?;
        close(Frame::Cable, &mut out)?;
        // Each message takes two bytes at least, so their number is far from the largest.
        number = number.saturating_add(1);
    }
    Ok(out)
}
