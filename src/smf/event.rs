//! The events of a track, and what one can contain.

use alloc::{string::String, vec::Vec};
use core::{fmt, num::NonZeroU32, ops::Range};

use crate::{
    mem::{self, OutOfMemory},
    message::ChannelMessage,
    report::Level,
    text::{Encoding, Quoted, by_mark},
    value::{Channel, ordered},
};

/// A time in ticks, counted from the start of the track. How long a tick is, [`Division`](super::Division) says; for seconds use
/// [`Music::tempo_map`](crate::music::Music::tempo_map).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tick {
    /// The number of ticks, at most [`Tick::MAX`].
    pub at: u64,
    /// `false` if the time may be wrong, as in every damaged track.
    pub certain: bool,
}

ordered!(Tick, |one| (one.at, one.certain));

impl Tick {
    /// The largest possible number of ticks. No file under 4 GiB can reach it.
    pub const MAX: u64 = (1 << 61) - 1;
}

/// An event: what happens, when, where it is in the file, and how far it can be trusted.
/// Does not implement `Clone` to stay OOM-safe; use [`Event::try_clone`].
///
/// `==` compares all of this, including the place in the file. [`Event::same_content`] compares only time and content.
///
/// ```
/// use midi_format::{report::Level, smf::{Event, Meta, Tempo, Tick, What}};
///
/// // Events mostly come from a reader or from `build`. One can be made by hand too.
/// let tempo = What::Meta(Meta::Tempo(Tempo::DEFAULT));
/// let event = Event::new(Tick { at: 96, certain: true }, 0..0, Level::Exact, tempo);
/// assert_eq!(event.map(|event| event.tick().at), Some(96));
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct Event {
    marks: Marks,
    bytes: Range<u32>,
    /// What happens.
    pub what: What,
}

/// The time and the level of an event in one number.
// Bits 0 to 60: the tick. 61: the time is not certain. 62, 63: the level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Marks(u64);

const UNCERTAIN_TIME: u64 = 1 << 61;

const fn level_bits(level: Level) -> u64 {
    match level {
        Level::Exact => 0,
        Level::Repaired => 1 << 62,
        Level::Uncertain => 2 << 62,
        Level::Lost => 3 << 62,
    }
}

impl Marks {
    /// `None` if the tick is above [`Tick::MAX`].
    pub const fn new(tick: Tick, level: Level) -> Option<Self> {
        if tick.at > Tick::MAX {
            return None;
        }
        let time = if tick.certain { 0 } else { UNCERTAIN_TIME };
        Some(Self(tick.at | time | level_bits(level)))
    }

    pub const fn tick(self) -> Tick {
        Tick {
            at: self.0 & Tick::MAX,
            certain: self.0 & UNCERTAIN_TIME == 0,
        }
    }

    pub const fn level(self) -> Level {
        match self.0 >> 62 {
            0 => Level::Exact,
            1 => Level::Repaired,
            2 => Level::Uncertain,
            _ => Level::Lost,
        }
    }

    /// Makes the level at least as bad as `level`.
    pub fn worsen(&mut self, level: Level) {
        if level > self.level() {
            self.0 = self.0 & (Tick::MAX | UNCERTAIN_TIME) | level_bits(level);
        }
    }

    pub const fn doubt_time(&mut self) {
        self.0 |= UNCERTAIN_TIME;
    }
}

impl Event {
    /// Creates an event. `bytes` is where it is in a file, or `0..0`. `None` if the tick is above [`Tick::MAX`]. To add events to
    /// a track, [`Adding`](super::build::Adding) is easier.
    #[must_use]
    pub fn new(tick: Tick, bytes: Range<u32>, level: Level, what: What) -> Option<Self> {
        Some(Self {
            marks: Marks::new(tick, level)?,
            bytes,
            what,
        })
    }

    /// When it happens, in ticks from the start of the track.
    #[must_use]
    pub const fn tick(&self) -> Tick {
        self.marks.tick()
    }

    /// Which bytes of the file it was read from, including the time that the file stores before each event. Empty if it was not
    /// read from a file.
    #[must_use]
    pub fn bytes(&self) -> Range<u32> {
        self.bytes.start..self.bytes.end
    }

    /// How far its content can be trusted. Whether its time is certain is separate: [`Tick::certain`].
    #[must_use]
    pub const fn level(&self) -> Level {
        self.marks.level()
    }

    /// Sets the level to `level`, if that is worse than the present one.
    pub fn worsen(&mut self, level: Level) {
        self.marks.worsen(level);
    }

    /// Marks its time as uncertain: see [`Tick::certain`].
    pub const fn doubt_time(&mut self) {
        self.marks.doubt_time();
    }

    /// Whether the other event has the same content at the same tick.
    ///
    /// A lyric that was added as characters ([`What::NewLyric`]) can equal one that was read as bytes only if the bytes alone
    /// show the characters: in ASCII, and in UTF-16 with a byte order mark. For other encodings compare
    /// [`Music::texts`](crate::music::Music::texts). If an earlier lyric of the file states an encoding in which ASCII bytes are
    /// other characters, only [`Smf::same_content`](super::Smf::same_content) notices it.
    #[must_use]
    pub fn same_content(&self, other: &Self) -> bool {
        let same = match (&self.what, &other.what) {
            (What::NewLyric(new), What::Text(TextKind::Lyric, bytes))
            | (What::Text(TextKind::Lyric, bytes), What::NewLyric(new)) => is_written(new, bytes),
            (one, two) => one == two,
        };
        self.tick().at == other.tick().at && same
    }

    /// A copy, including its level and its place in the file.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(Self {
            marks: self.marks,
            bytes: self.bytes(),
            what: self.what.try_clone()?,
        })
    }
}

/// Whether these bytes are those of a new lyric, judged without the other lyrics of the file.
fn is_written(new: &str, bytes: &[u8]) -> bool {
    let unit = match by_mark(bytes) {
        Some(Encoding::Utf16Be) => u16::from_be_bytes,
        Some(Encoding::Utf16Le) => u16::from_le_bytes,
        _ => {
            let trimmed = bytes.strip_suffix(&[0]).unwrap_or(bytes);
            return new.is_ascii() && new.as_bytes() == trimmed;
        }
    };
    let (mark_and_units, odd) = bytes.as_chunks::<2>();
    if !odd.is_empty() {
        return false;
    }
    let units = mark_and_units.get(1..).unwrap_or_default();
    let trimmed = units.strip_suffix(&[[0, 0]]).unwrap_or(units);
    trimmed
        .iter()
        .map(|pair| unit(*pair))
        .eq(new.encode_utf16())
}

/// What an event contains. Codes such as `FF 05` are the first bytes of the event in the file, in hexadecimal.
/// Does not implement `Clone` to stay OOM-safe; use [`What::try_clone`].
///
/// **Lyrics appear in two variants:** [`What::Text`]`(`[`TextKind::Lyric`]`, bytes)` holds raw file bytes as read, while
/// [`What::NewLyric`]`(String)` holds decoded Unicode text with RP-026 markup created by building, editing, or confirming an
/// encoding. Both converge in [`Music::lyrics`](crate::music::Music::lyrics) and [`Smf::write`](super::Smf::write).
#[derive(PartialEq, Eq)]
#[non_exhaustive]
pub enum What {
    /// A message for one of the 16 channels, such as the start or the end of a note, a controller or a program change.
    Channel(ChannelMessage),
    /// `F0`: a System Exclusive message (SysEx), which only certain devices understand. These are the bytes after `F0` (for
    /// example `[0x43, 0x10, 0x4C, 0xF7]`). If the last byte is not `0xF7`, the message continues in the next [`What::Escape`].
    SysEx(Vec<u8>),
    /// `F7`: either a continuation of an open [`What::SysEx`] (for example `[0x10, 0x4C, 0xF7]`), or raw escape bytes to send
    /// verbatim when no SysEx is open (for example `[0xF8]` for a live Timing Clock). Holds the payload bytes after `F7`.
    Escape(Vec<u8>),
    /// A meta event (information about the music, which is not sent to a device) that consists of numbers: tempo, time signature
    /// and so on.
    Meta(Meta),
    /// The same with extra bytes after those that the standard defines. [`Smf::write`](super::Smf::write) leaves the extra bytes
    /// out.
    MetaLonger(Meta, Vec<u8>),
    /// `FF 01` to `FF 0F`: a text, as the bytes in the file. For the characters use [`Music::texts`](crate::music::Music::texts),
    /// which finds out the encoding.
    Text(TextKind, Vec<u8>),
    /// `FF 05`: a lyric as characters, with marks for the end of a line and the like as [`crate::text::escaped`] writes them.
    /// Reading never gives this; it comes from adding lyrics, from [`Smf::confirm_encoding`](super::Smf::confirm_encoding), from
    /// some edits and from converting a clip. [`Smf::write`](super::Smf::write) turns it into bytes, because all lyrics of a file
    /// should have the same encoding.
    NewLyric(String),
    /// `FF 7F`: private data of a program or device. It begins with the number of the manufacturer: one byte, or three if the
    /// first is 0.
    Sequencer(Vec<u8>),
    /// A meta event of a type that this crate does not know: its type, 10 to 7E in hexadecimal, and its bytes. It is written
    /// again as it is.
    UnknownMeta(u8, Vec<u8>),
    /// An event that cannot be right, such as a tempo of 0: the reason, and its bytes without the time before them. If the file
    /// left out the status byte (because it is the same as in an earlier event), it is put back in front.
    /// [`Smf::write`](super::Smf::write) refuses it; use [`Smf::replace`](super::Smf::replace) or
    /// [`Smf::leave_out_damaged`](super::Smf::leave_out_damaged).
    Damaged(DamageReason, Vec<u8>),
}

impl What {
    /// The value of a meta event that consists of numbers, whether it has extra bytes ([`What::MetaLonger`]) or not
    /// ([`What::Meta`]). `None` for every other event.
    #[must_use]
    pub const fn meta(&self) -> Option<Meta> {
        match self {
            Self::Meta(meta) | Self::MetaLonger(meta, _) => Some(*meta),
            _ => None,
        }
    }

    /// A copy, including its bytes.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(match self {
            Self::Channel(message) => Self::Channel(*message),
            Self::SysEx(bytes) => Self::SysEx(mem::copy(bytes)?),
            Self::Escape(bytes) => Self::Escape(mem::copy(bytes)?),
            Self::Meta(meta) => Self::Meta(*meta),
            Self::MetaLonger(meta, surplus) => Self::MetaLonger(*meta, mem::copy(surplus)?),
            Self::Text(kind, bytes) => Self::Text(*kind, mem::copy(bytes)?),
            Self::NewLyric(text) => Self::NewLyric(mem::text(text)?),
            Self::Sequencer(bytes) => Self::Sequencer(mem::copy(bytes)?),
            Self::UnknownMeta(kind, bytes) => Self::UnknownMeta(*kind, mem::copy(bytes)?),
            Self::Damaged(reason, bytes) => Self::Damaged(*reason, mem::copy(bytes)?),
        })
    }
}

/// Whether the bytes of a System Exclusive event or an escape end the message.
pub(super) fn is_closed(bytes: &[u8]) -> bool {
    bytes.last() == Some(&0xF7)
}

/// Whether a part of a System Exclusive message contains a byte above 127 before its closing `F7`.
pub(super) fn has_status_inside(bytes: &[u8]) -> bool {
    let inner = match bytes.split_last() {
        Some((0xF7, inner)) => inner,
        _ => bytes,
    };
    inner.iter().any(|byte| *byte > 0x7F)
}

impl fmt::Debug for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Channel(message) => write!(f, "Channel({message:?})"),
            Self::SysEx(bytes) => write!(f, "SysEx({bytes:?})"),
            Self::Escape(bytes) => write!(f, "Escape({bytes:?})"),
            Self::Meta(meta) => write!(f, "Meta({meta:?})"),
            Self::MetaLonger(meta, surplus) => write!(f, "MetaLonger({meta:?}, {surplus:?})"),
            Self::Text(kind, bytes) => write!(f, "Text({kind:?}, {bytes:?})"),
            Self::NewLyric(text) => write!(f, "NewLyric({:?})", Quoted(text)),
            Self::Sequencer(bytes) => write!(f, "Sequencer({bytes:?})"),
            Self::UnknownMeta(kind, bytes) => write!(f, "UnknownMeta({kind:?}, {bytes:?})"),
            Self::Damaged(reason, bytes) => write!(f, "Damaged({reason:?}, {bytes:?})"),
        }
    }
}

/// Why an event cannot be right.
///
/// `docs/research/faults.md` in the repository documents which real-world programs produce these faults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DamageReason {
    /// A data byte of a channel message is above 127 (`0x7F`).
    DataByteAbove127,
    /// A live system message stored directly as a track event (only valid inside a [`What::Escape`]).
    SystemMessage,
    /// A known meta event has fewer bytes than the MIDI specification requires.
    MetaTooShort,
    /// A tempo event has value 0 (division by zero).
    TempoZero,
    /// A key signature has more than 7 sharps/flats or an invalid mode byte.
    KeySignature,
    /// A time signature has numerator 0 or an impossible denominator.
    TimeSignature,
    /// An [`SmpteOffset`] has an out-of-range hour, minute, second, frame, or subframe field.
    SmpteOffset,
    /// A [`Meta::ChannelPrefix`] names a channel above 16 (raw byte above 15).
    ChannelPrefix,
    /// A meta event has a type byte above `0x7F`.
    MetaType,
}

/// A meta event that consists of numbers. The code is its type in the file, in hexadecimal: the byte after `FF`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Meta {
    /// `00`: a number for the piece; in format 2 each track can have one.
    SequenceNumber(u16),
    /// `20`: the channel to which the following SysEx messages and meta events, such as texts, belong. It holds until the next
    /// channel message or the next prefix.
    ChannelPrefix(Channel),
    /// `21`: the port (output) on which the following events of the track are played; 0 if a track states none. It gives a file
    /// more than 16 channels. No official document defines it.
    Port(u8),
    /// `2F`: the end mark of a track.
    EndOfTrack,
    /// `51`: how fast the music is from here on.
    Tempo(Tempo),
    /// `54`: the time on a film or video clock at which the track starts.
    SmpteOffset(SmpteOffset),
    /// `58`: a time signature such as 3/4.
    TimeSignature(TimeSignature),
    /// `59`: a key signature.
    KeySignature(KeySignature),
    /// `60`: meant only for MIDI data inside an XMF file (a container format). It is kept if a file has it, but you cannot add
    /// one.
    PatchType(u8),
}

/// A tempo, as the length of a quarter note: 1 to 16,777,215 microseconds. To make one from beats per minute use
/// [`Tempo::from_beats`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tempo([u8; 3]);

impl Tempo {
    /// 120 quarter notes a minute. This tempo applies where a file states none.
    pub const DEFAULT: Self = Self([0x07, 0xA1, 0x20]);

    /// A tempo from the length of a quarter note in microseconds. `None` for 0 and for more than 16,777,215.
    #[must_use]
    pub const fn new(micros: u32) -> Option<Self> {
        match micros.to_be_bytes() {
            [0, 0, 0, 0] => None,
            [0, bytes @ ..] => Some(Self(bytes)),
            _ => None,
        }
    }

    /// The length of a quarter note in microseconds.
    #[must_use]
    pub const fn micros(self) -> NonZeroU32 {
        let [a, b, c] = self.0;
        // `new` lets no 0 in, so the smallest value is never needed.
        match NonZeroU32::new(u32::from_be_bytes([0, a, b, c])) {
            Some(micros) => micros,
            None => NonZeroU32::MIN,
        }
    }
}

/// The time on a film or video clock (SMPTE time) at which the track is to start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub struct SmpteOffset {
    /// Two values in one byte, as in MIDI Time Code. Bits 0 to 4: the hours, 0 to 23. Bits 5 and 6: the frames in a second, where
    /// 0 means 24, 1 means 25, 2 means 30 drop frame, 3 means 30. Bit 7 is 0.
    pub rate_and_hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
    /// Hundredths of a frame, 0 to 99.
    pub hundredths: u8,
}

/// A time signature such as 3/4, and how the metronome clicks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimeSignature {
    /// The upper number, at least 1.
    pub numerator: u8,
    /// The lower number as a power of two: 2 means 4 (quarter notes), 3 means 8 (eighth notes).
    pub denominator_power: u8,
    /// How many MIDI clocks are between two clicks of the metronome. 24 clocks are a quarter note.
    pub clocks_in_click: u8,
    /// How many written 1/32 notes are in 24 MIDI clocks. Normally 8: a written quarter note then lasts a quarter note.
    pub thirty_seconds: u8,
}

/// A key signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeySignature {
    /// The number of sharps, or below 0 the number of flats: -7 to 7.
    pub sharps: i8,
    /// `true` for a minor key, `false` for a major key.
    pub minor: bool,
}

/// What a text is for. The code is its type in the file, in hexadecimal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
#[non_exhaustive]
pub enum TextKind {
    /// `01`: any text.
    Text,
    /// `02`
    Copyright,
    /// `03`: the name of the track; in the first track of formats 0 and 1 the name of the piece.
    Name,
    /// `04`: the name of the instrument.
    Instrument,
    /// `05`
    Lyric,
    /// `06`
    Marker,
    /// `07`: a cue, such as an event on stage or in a film.
    CuePoint,
    /// `08`: the name of the program (sound).
    Program,
    /// `09`: the name of the device on which the track is to be played.
    Device,
    /// `0A` to `0F`: texts without a defined purpose.
    Reserved(u8),
}
