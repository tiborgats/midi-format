//! What the messages of MIDI 1.0 contain.

use core::fmt;

use super::said;
use crate::{
    message::{ChannelKind, ChannelMessage, system::SystemMessage},
    names::controller_name,
    parameter::Half,
};

/// The channel, counted from 1, and the message.
impl fmt::Display for ChannelMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "channel {}: {}", self.channel.number(), self.kind)
    }
}

/// The name in the standard, and the values. Keys, controllers and programs are printed as numbers from 0.
impl fmt::Display for ChannelKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoteOff { key, velocity } => write!(f, "Note Off, key {}, velocity {}", key.get(), velocity.get()),
            Self::NoteOn { key, velocity } => {
                let ends = if velocity.get() == 0 { " (note end)" } else { "" };
                write!(f, "Note On, key {}, velocity {}{ends}", key.get(), velocity.get())
            }
            Self::KeyPressure { key, pressure } => write!(f, "Poly Pressure, key {}, pressure {}", key.get(), pressure.get()),
            Self::Control { controller, value } => {
                write!(f, "controller {}", controller.get())?;
                if let Some(name) = controller_name(*controller) {
                    write!(f, " ({name})")?;
                }
                write!(f, ", value {}", value.get())
            }
            Self::Program { program } => write!(f, "Program Change, program {}", program.get()),
            Self::ChannelPressure { pressure } => write!(f, "Channel Pressure, pressure {}", pressure.get()),
            Self::PitchBend { bend } => {
                let offset = i32::from(bend.get()).saturating_sub(8192);
                write!(f, "Pitch Bend, {} ({offset:+})", bend.get())
            }
        }
    }
}

/// The name in the standard, and the value where it has one.
impl fmt::Display for SystemMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::QuarterFrame(part) => return write!(f, "MIDI Time Code, piece {}, value {}", part.piece(), part.value()),
            Self::SongPosition(position) => return write!(f, "Song Position Pointer, {} sixteenth notes", position.get()),
            Self::SongSelect(song) => return write!(f, "Song Select, song {}", song.get()),
            Self::TuneRequest => "Tune Request",
            Self::Clock => "Timing Clock",
            Self::Start => "Start",
            Self::Continue => "Continue",
            Self::Stop => "Stop",
            Self::ActiveSensing => "Active Sensing",
            Self::Reset => "Reset",
            Self::Undefined(status) => return write!(f, "undefined status byte 0x{:02X}", status.get()),
        })
    }
}

said!(Half, {
    Self::High => "high",
    Self::Low => "low",
});
