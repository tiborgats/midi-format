//! Writes System Exclusive messages into a list of bytes.

use alloc::vec::Vec;

use super::SysEx;
use crate::mem::{self, OutOfMemory};

/// Which of the bytes at the two ends of a System Exclusive message to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Frame {
    /// Neither `F0` nor `F7`, as in packets of MIDI 2.0.
    Bare,
    /// Only `F7`, as in the event [`What::SysEx`](crate::smf::What::SysEx) of a file.
    Event,
    /// `F0` and `F7`, as in live MIDI 1.0.
    Cable,
}

impl SysEx<'_> {
    /// Appends the message to `out`. After an error `out` is unchanged.
    pub fn write(&self, frame: Frame, out: &mut Vec<u8>) -> Result<(), SysExFault> {
        if !self.is_sound() {
            return Err(SysExFault::StatusByte);
        }
        let before = out.len();
        let result = self.append(frame, out);
        if result.is_err() {
            out.truncate(before);
        }
        Ok(result?)
    }

    fn append(&self, frame: Frame, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
        open(frame, out)?;
        mem::extend(out, self.manufacturer.to_bytes().as_slice())?;
        if let Some(device) = self.device {
            mem::push(out, device.get())?;
        }
        mem::extend(out, self.data)?;
        close(frame, out)
    }
}

pub(crate) fn open(frame: Frame, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
    match frame {
        Frame::Cable => mem::push(out, 0xF0),
        Frame::Bare | Frame::Event => Ok(()),
    }
}

pub(crate) fn close(frame: Frame, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
    match frame {
        Frame::Cable | Frame::Event => mem::push(out, 0xF7),
        Frame::Bare => Ok(()),
    }
}

/// Why a System Exclusive message cannot be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SysExFault {
    /// Memory ran out.
    Memory,
    /// The data contain a byte above 127, which would end the message.
    StatusByte,
    /// A list is longer than its message can state, or does not have the exact length that the message needs.
    Count,
    /// The standard has no such message, or does not allow a value in it, such as the number of a controller.
    NotDefined,
}

impl core::fmt::Display for SysExFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Memory => "out of memory",
            Self::StatusByte => "System Exclusive data contains a byte above 127 (0x7F)",
            Self::Count => "wrong list length for this System Exclusive message",
            Self::NotDefined => "System Exclusive message or one of its field values is not defined by the MIDI specification",
        })
    }
}

impl core::error::Error for SysExFault {}

impl From<OutOfMemory> for SysExFault {
    fn from(_: OutOfMemory) -> Self {
        Self::Memory
    }
}
