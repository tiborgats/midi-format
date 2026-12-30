//! System messages of MIDI 1.0 other than System Exclusive: clock, start, stop and the like, for the whole device instead of a
//! channel.
//!
//! ```
//! use midi_format::message::system::SystemMessage;
//!
//! assert_eq!(SystemMessage::Clock.to_bytes().as_slice(), [0xF8]);
//! assert!(SystemMessage::Clock.is_real_time());
//! ```

use super::channel::ChannelMessage;
use crate::value::{U7, U14};

/// A system message other than System Exclusive. It is `Copy` and has at most three bytes. The code after each is its status
/// byte in hexadecimal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemMessage {
    /// A part of a time in MIDI Time Code (`F1`). Eight of these messages together give the whole time.
    QuarterFrame(QuarterFrame),
    /// The position in the song (`F2`), in units of 6 MIDI clocks, which is a sixteenth note.
    SongPosition(U14),
    /// Chooses a song (`F3`).
    SongSelect(U7),
    /// Asks the device to tune itself (`F6`).
    TuneRequest,
    /// The clock that keeps devices together (`F8`): 24 in a quarter note.
    Clock,
    /// Play from the beginning, starting with the next clock (`FA`).
    Start,
    /// Go on playing from the current position (`FB`).
    Continue,
    /// Stop playing (`FC`).
    Stop,
    /// Says only that the connection still works (`FE`).
    ActiveSensing,
    /// Go back to the state after switching on (`FF`). In a `.mid` file the byte `FF` begins a meta event instead.
    Reset,
    /// A status byte to which the standard gives no meaning. Receivers ignore it.
    Undefined(UndefinedStatus),
}

/// The status bytes to which no document of the standard gives a meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UndefinedStatus {
    /// `F4`
    F4,
    /// `F5`
    F5,
    /// `F9`
    F9,
    /// `FD`
    FD,
}

impl UndefinedStatus {
    /// The byte.
    #[must_use]
    pub const fn get(self) -> u8 {
        match self {
            Self::F4 => 0xF4,
            Self::F5 => 0xF5,
            Self::F9 => 0xF9,
            Self::FD => 0xFD,
        }
    }
}

/// The data byte of [`SystemMessage::QuarterFrame`]. In bits it is `0nnndddd`: `nnn` is the piece, `dddd` the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QuarterFrame(U7);

impl QuarterFrame {
    /// `piece` says which eighth of the time this is: 0 and 1 are the frames, 2 and 3 the seconds, 4 and 5 the minutes, 6 and 7
    /// the hours, each with the low half first. `value` holds the four bits of that half. In piece 7 its bits 1 and 2 (bit 0 is
    /// the lowest) are the frame rate.
    ///
    /// `None` if `piece` is above 7 or `value` above 15.
    #[must_use]
    pub const fn new(piece: u8, value: u8) -> Option<Self> {
        if piece > 7 || value > 15 { None } else { Some(Self(U7::low_bits((piece << 4) | value))) }
    }

    /// From the data byte.
    #[must_use]
    pub const fn from_data(data: U7) -> Self {
        Self(data)
    }

    /// The data byte.
    #[must_use]
    pub const fn data(self) -> U7 {
        self.0
    }

    /// Which eighth of the time it is, 0 to 7.
    #[must_use]
    pub const fn piece(self) -> u8 {
        self.0.get() >> 4
    }

    /// The four bits of the time in it, 0 to 15.
    #[must_use]
    pub const fn value(self) -> u8 {
        self.0.get() & 0x0F
    }
}

impl SystemMessage {
    /// How many data bytes follow this status byte: 0 to 2. `None` for `F0` and `F7`, because a System Exclusive message can
    /// have any length, and for everything below `F0`. The undefined ones have no data bytes.
    #[must_use]
    pub const fn data_len(status: u8) -> Option<usize> {
        match status {
            0xF1 | 0xF3 => Some(1),
            0xF2 => Some(2),
            0xF4..=0xF6 | 0xF8..=0xFF => Some(0),
            _ => None,
        }
    }

    /// The message with this status byte and these data bytes. Data bytes that the message does not have are ignored. `None` if
    /// `status` is `F0`, `F7` or below `F0`.
    #[must_use]
    #[inline]
    pub const fn from_parts(status: u8, first: U7, second: U7) -> Option<Self> {
        Some(match status {
            0xF1 => Self::QuarterFrame(QuarterFrame(first)),
            0xF2 => Self::SongPosition(U14::from_parts(second, first)),
            0xF3 => Self::SongSelect(first),
            0xF4 => Self::Undefined(UndefinedStatus::F4),
            0xF5 => Self::Undefined(UndefinedStatus::F5),
            0xF6 => Self::TuneRequest,
            0xF8 => Self::Clock,
            0xF9 => Self::Undefined(UndefinedStatus::F9),
            0xFA => Self::Start,
            0xFB => Self::Continue,
            0xFC => Self::Stop,
            0xFD => Self::Undefined(UndefinedStatus::FD),
            0xFE => Self::ActiveSensing,
            0xFF => Self::Reset,
            _ => return None,
        })
    }

    /// The status byte.
    #[must_use]
    #[inline]
    pub const fn status(self) -> u8 {
        match self {
            Self::QuarterFrame(_) => 0xF1,
            Self::SongPosition(_) => 0xF2,
            Self::SongSelect(_) => 0xF3,
            Self::TuneRequest => 0xF6,
            Self::Clock => 0xF8,
            Self::Start => 0xFA,
            Self::Continue => 0xFB,
            Self::Stop => 0xFC,
            Self::ActiveSensing => 0xFE,
            Self::Reset => 0xFF,
            Self::Undefined(status) => status.get(),
        }
    }

    /// Whether it is a real-time message, `F8` to `FF`. Such a message may come between any two bytes of another one.
    ///
    /// Real-time messages leave running status as it is (a sender may leave out a status byte that is the same as the one
    /// before). All other system messages end it.
    #[must_use]
    #[inline]
    pub const fn is_real_time(self) -> bool {
        self.status() >= 0xF8
    }

    /// The bytes of the message in live MIDI 1.0.
    #[must_use]
    #[inline]
    pub const fn to_bytes(self) -> ShortBytes {
        let status = self.status();
        match self {
            Self::QuarterFrame(QuarterFrame(data)) | Self::SongSelect(data) => ShortBytes::two(status, data),
            Self::SongPosition(position) => ShortBytes::three(status, position.low(), position.high()),
            _ => ShortBytes::one(status),
        }
    }
}

impl ChannelMessage {
    /// The bytes of the message in live MIDI 1.0, always with the status byte.
    #[must_use]
    #[inline]
    pub const fn to_bytes(self) -> ShortBytes {
        match self.data() {
            (first, Some(second)) => ShortBytes::three(self.status(), first, second),
            (first, None) => ShortBytes::two(self.status(), first),
        }
    }
}

/// The one to three bytes of a channel or system message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShortBytes {
    // The bytes behind the length are 0, so that `==` compares what is there.
    bytes: [u8; 3],
    len: u8,
}

impl ShortBytes {
    pub(crate) const fn one(first: u8) -> Self {
        Self { bytes: [first, 0, 0], len: 1 }
    }

    pub(crate) const fn two(first: u8, second: U7) -> Self {
        Self { bytes: [first, second.get(), 0], len: 2 }
    }

    pub(crate) const fn three(first: u8, second: U7, third: U7) -> Self {
        Self { bytes: [first, second.get(), third.get()], len: 3 }
    }

    /// The bytes.
    #[must_use]
    #[inline]
    pub const fn as_slice(&self) -> &[u8] {
        match self {
            Self { bytes: [one, _, _], len: 1 } => core::slice::from_ref(one),
            Self { bytes: [two @ .., _], len: 2 } => two,
            _ => &self.bytes,
        }
    }
}

impl AsRef<[u8]> for ShortBytes {
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}
