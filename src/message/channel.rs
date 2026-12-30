//! Channel messages of MIDI 1.0: notes, controllers, program changes, pressure and pitch bend.
//!
//! ```
//! use midi_format::{message::{ChannelKind, ChannelMessage}, value::{Channel, U7}};
//!
//! // Fixed numbers are checked when the program is compiled.
//! const KEY: U7 = U7::new(60).unwrap();
//! const VELOCITY: U7 = U7::new(64).unwrap();
//!
//! let note = ChannelKind::NoteOn { key: KEY, velocity: VELOCITY };
//! let message = ChannelMessage { channel: Channel::MIN, kind: note };
//! assert_eq!(message.to_bytes().as_slice(), [0x90, 60, 64]);
//! assert!(message.is_note_start());
//! assert_eq!(message.to_string(), "channel 1: Note On, key 60, velocity 64");
//! ```

use crate::value::{Channel, U7, U14};

/// A channel message of MIDI 1.0. It is `Copy` and takes at most eight bytes in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChannelMessage {
    /// The channel it is for.
    pub channel: Channel,
    /// What it says.
    pub kind: ChannelKind,
}

/// The seven kinds of channel messages. The code after each is its status byte in hexadecimal, `n` being the channel from 0 to
/// 15.
///
/// Messages are kept as they came: a Note On with velocity 0, which ends a note, is not turned into a Note Off.
/// [`ChannelMessage::is_note_start`] and [`ChannelMessage::is_note_end`] take care of this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChannelKind {
    /// Ends a note (`8n`).
    NoteOff {
        /// The key: 60 is middle C.
        key: U7,
        /// How fast the key was released.
        velocity: U7,
    },
    /// Begins a note (`9n`), or ends it if the velocity is 0.
    NoteOn {
        /// The key: 60 is middle C.
        key: U7,
        /// How hard the key was struck, 1 to 127; 0 ends the note.
        velocity: U7,
    },
    /// The pressure on a single key that is held down, also called polyphonic aftertouch (`An`).
    KeyPressure {
        /// The key: 60 is middle C.
        key: U7,
        /// The pressure.
        pressure: U7,
    },
    /// A controller, such as the damper pedal or the volume (`Bn`). The numbers 120 to 127 are commands such as All Notes Off
    /// (channel mode messages).
    Control {
        /// The number of the controller. [`names`](crate::names) has their names.
        controller: U7,
        /// Its value.
        value: U7,
    },
    /// Chooses the instrument, called program (`Cn`).
    Program {
        /// The program, 0 to 127. Lists for users mostly count from 1.
        program: U7,
    },
    /// The pressure on the keys of the whole channel, also called aftertouch (`Dn`).
    ChannelPressure {
        /// The pressure.
        pressure: U7,
    },
    /// Pitch bend: raises or lowers all notes of the channel (`En`).
    PitchBend {
        /// How far, 0 to 16,383. 8192 is the centre: no bend.
        bend: U14,
    },
}

impl ChannelMessage {
    /// How many data bytes follow this status byte: 1 or 2. `None` if it is not the status byte of a channel message.
    #[must_use]
    #[inline]
    pub const fn data_len(status: u8) -> Option<usize> {
        match status {
            0x80..=0xBF | 0xE0..=0xEF => Some(2),
            0xC0..=0xDF => Some(1),
            _ => None,
        }
    }

    /// The message with this status byte and these data bytes. `second` is ignored if the message has only one. `None` if
    /// `status` is not the status byte of a channel message.
    #[must_use]
    #[inline]
    pub const fn from_parts(status: u8, first: U7, second: U7) -> Option<Self> {
        let kind = match status & 0xF0 {
            // Notes apart from the others: so no jump depends on which of the two it is, which cannot be foreseen.
            0x80 | 0x90 if status & 0x10 == 0 => ChannelKind::NoteOff { key: first, velocity: second },
            0x80 | 0x90 => ChannelKind::NoteOn { key: first, velocity: second },
            0xA0 => ChannelKind::KeyPressure { key: first, pressure: second },
            0xB0 => ChannelKind::Control { controller: first, value: second },
            0xC0 => ChannelKind::Program { program: first },
            0xD0 => ChannelKind::ChannelPressure { pressure: first },
            0xE0 => ChannelKind::PitchBend { bend: U14::from_parts(second, first) },
            _ => return None,
        };
        Some(Self { channel: Channel::low_bits(status), kind })
    }

    /// The status byte.
    #[must_use]
    #[inline]
    pub const fn status(self) -> u8 {
        let high = match self.kind {
            ChannelKind::NoteOff { .. } => 0x80,
            ChannelKind::NoteOn { .. } => 0x90,
            ChannelKind::KeyPressure { .. } => 0xA0,
            ChannelKind::Control { .. } => 0xB0,
            ChannelKind::Program { .. } => 0xC0,
            ChannelKind::ChannelPressure { .. } => 0xD0,
            ChannelKind::PitchBend { .. } => 0xE0,
        };
        high | self.channel.get()
    }

    /// The first data byte, and the second if the message has one.
    #[must_use]
    #[inline]
    pub const fn data(self) -> (U7, Option<U7>) {
        match self.kind {
            ChannelKind::NoteOff { key, velocity } | ChannelKind::NoteOn { key, velocity } => (key, Some(velocity)),
            ChannelKind::KeyPressure { key, pressure } => (key, Some(pressure)),
            ChannelKind::Control { controller, value } => (controller, Some(value)),
            ChannelKind::Program { program } => (program, None),
            ChannelKind::ChannelPressure { pressure } => (pressure, None),
            ChannelKind::PitchBend { bend } => (bend.low(), Some(bend.high())),
        }
    }

    /// Whether it ends a note: a Note Off, or a Note On with velocity 0.
    #[must_use]
    #[inline]
    pub const fn is_note_end(self) -> bool {
        match self.kind {
            ChannelKind::NoteOff { .. } => true,
            ChannelKind::NoteOn { velocity, .. } => velocity.get() == 0,
            _ => false,
        }
    }

    /// Whether it begins a note: a Note On with a velocity above 0.
    #[must_use]
    #[inline]
    pub const fn is_note_start(self) -> bool {
        matches!(self.kind, ChannelKind::NoteOn { velocity, .. } if velocity.get() > 0)
    }

    /// The same message on another channel.
    #[must_use]
    pub const fn with_channel(self, channel: Channel) -> Self {
        Self { channel, kind: self.kind }
    }
}
