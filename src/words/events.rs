//! What a Standard MIDI File and its events contain.

use core::fmt;

use super::{
    Many, Ticks,
    places::{Head, Hex},
    said,
};
use crate::{
    names::key_signature_name,
    smf::{
        DamageReason, Division, Event, Format, FrameRate, KeySignature, Meta, SmpteOffset, Tempo, TextKind, Tick, TimeSignature, What,
    },
    text::Quoted,
};

/// `tick 96`, or `tick 96 (not certain)`.
impl fmt::Display for Tick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "tick {}{}", self.at, if self.certain { "" } else { " (not certain)" })
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Single => "format 0",
            Self::Together => "format 1",
            Self::Patterns => "format 2",
            Self::Other(number) => return write!(f, "format {number} (undefined by the MIDI specification)"),
        })
    }
}

/// What a tick is: `480 ticks per quarter note`.
impl fmt::Display for Division {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Quarter(ticks) => write!(f, "{} per quarter note", Ticks(ticks.get().into())),
            Self::Frames(rate, ticks) => write!(f, "{} per frame, {rate}", Ticks(ticks.get().into())),
            Self::Unknown([high, low]) => write!(f, "invalid tick division (0x{high:02X} 0x{low:02X})"),
        }
    }
}

said!(FrameRate, {
    Self::F24 => "24 fps",
    Self::F25 => "25 fps",
    Self::F30Drop => "30 fps (drop frame)",
    Self::F30 => "30 fps",
});

/// The tick; the bytes, if it was read from a file; the level, if that is not `Exact`; and the event: `tick 96, bytes 0x16 to 0x19:
/// channel 1: Note Off, key 60, velocity 64`.
impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", Head { tick: self.tick(), bytes: self.bytes(), level: self.level() }, self.what)
    }
}

/// The event in one line. The letters of a text are printed only if it is plain ASCII: the encoding of others can be told only from
/// the whole file, see [`Music::texts`](crate::music::Music::texts). Keys are printed as numbers;
/// [`note_name`](crate::names::note_name) gives their names.
impl fmt::Display for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = |bytes: &[u8]| Many(bytes.len(), "byte");
        match self {
            Self::Channel(message) => message.fmt(f),
            Self::SysEx(message) => write!(f, "System Exclusive, {}", bytes(message)),
            Self::Escape(part) => write!(f, "SysEx continuation or raw escape bytes (0xF7), {}", bytes(part)),
            Self::Meta(meta) => meta.fmt(f),
            Self::MetaLonger(meta, surplus) => write!(f, "{meta}, with {} extra beyond the specification", bytes(surplus)),
            Self::Text(kind, text) => match core::str::from_utf8(text) {
                Ok(letters) if letters.is_ascii() => write!(f, "{kind} {:?}", Quoted(letters)),
                _ => write!(f, "{kind}, {}", bytes(text)),
            },
            Self::NewLyric(text) => write!(f, "lyric {:?}", Quoted(text)),
            Self::Sequencer(data) => write!(f, "sequencer-specific data, {}", bytes(data)),
            Self::UnknownMeta(kind, data) => write!(f, "unknown meta event 0x{kind:02X}, {}", bytes(data)),
            Self::Damaged(reason, bytes) => write!(f, "damaged, {reason}{}", Hex(bytes)),
        }
    }
}

said!(DamageReason, {
    Self::DataByteAbove127 => "data byte above 127 (0x7F)",
    Self::SystemMessage => "live system message is not allowed in a MIDI file",
    Self::MetaTooShort => "meta event is too short",
    Self::TempoZero => "tempo is 0",
    Self::KeySignature => "invalid key signature",
    Self::TimeSignature => "invalid time signature",
    Self::SmpteOffset => "invalid start time (SMPTE offset)",
    Self::ChannelPrefix => "channel number above 16 (raw byte > 15)",
    Self::MetaType => "meta event type above 0x7F",
});

impl fmt::Display for Meta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SequenceNumber(number) => write!(f, "sequence number {number}"),
            Self::ChannelPrefix(channel) => write!(f, "MIDI Channel Prefix, channel {}", channel.number()),
            Self::Port(port) => write!(f, "port {port}"),
            Self::EndOfTrack => f.pad("End of Track"),
            Self::Tempo(tempo) => write!(f, "tempo, {tempo}"),
            Self::SmpteOffset(offset) => write!(f, "start time {offset}"),
            Self::TimeSignature(meter) => write!(f, "time signature {meter}"),
            Self::KeySignature(key) => write!(f, "key signature {key}"),
            Self::PatchType(kind) => write!(f, "patch type {kind}"),
        }
    }
}

/// `500000 µs per quarter note`.
impl fmt::Display for Tempo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} µs per quarter note", self.micros().get())
    }
}

/// Hours, minutes, seconds, frames and hundredths of a frame: `01:00:00:12.50`. The frame rate is left out.
impl fmt::Display for SmpteOffset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { rate_and_hours, minutes, seconds, frames, hundredths } = *self;
        write!(f, "{:02}:{minutes:02}:{seconds:02}:{frames:02}.{hundredths:02}", rate_and_hours & 0x1F)
    }
}

/// `6/8`.
impl fmt::Display for TimeSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/", self.numerator)?;
        match 1_u64.checked_shl(self.denominator_power.into()) {
            Some(denominator) => write!(f, "{denominator}"),
            None => write!(f, "2^{}", self.denominator_power),
        }
    }
}

/// `E flat major`.
impl fmt::Display for KeySignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match key_signature_name(self.sharps, self.minor) {
            Some(name) => f.pad(name),
            None => write!(f, "invalid key signature (sharps = {}; expected -7..=7)", self.sharps),
        }
    }
}

impl fmt::Display for TextKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Text => "text",
            Self::Copyright => "copyright",
            Self::Name => "name",
            Self::Instrument => "instrument",
            Self::Lyric => "lyric",
            Self::Marker => "marker",
            Self::CuePoint => "cue point",
            Self::Program => "program name",
            Self::Device => "device name",
            Self::Reserved(kind) => return write!(f, "reserved text event 0x{kind:02X}"),
        })
    }
}
