//! What an edit or a writer changed, why something cannot be written, and where.

use core::fmt;

use super::{Ticks, said};
use crate::{
    clip::{ClipPlace, build::MovedBeat},
    music::Spot,
    smf::{
        edit::Difference,
        write::{At, Change, ChangeKind, EventPlace, LeftOut, Refusal, Rounding, Why},
    },
    text::QuotedLetter,
};

impl fmt::Display for EventPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "track {}, event {}", self.track, self.event)
    }
}

impl fmt::Display for Spot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        EventPlace {
            track: self.track,
            event: self.event,
        }
        .fmt(f)
    }
}

impl fmt::Display for ClipPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Profile(event) => write!(f, "profile {event}"),
            Self::Before(event) => write!(f, "event {event} before the start"),
            Self::Start => f.pad("Start of Clip"),
            Self::After(event) => write!(f, "event {event} after the start"),
            Self::End => f.pad("End of Clip"),
            Self::AfterEnd(event) => write!(f, "event {event} after the end"),
        }
    }
}

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File => f.pad("the file"),
            Self::Track(track) => write!(f, "track {track}"),
            Self::Event(place) => place.fmt(f),
            Self::AfterEnd(place) => write!(f, "{place} after End of Track"),
            Self::Chunk(chunk) => write!(f, "chunk {chunk}"),
            Self::RiffBlock(block) => write!(f, "block {block} of the RIFF file"),
            Self::Clip(place) => place.fmt(f),
        }
    }
}

/// The place, and what was done there: `track 0, event 3: left out, since it is damaged and cannot be written as a valid event`.
impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let (At::Clip(_), ChangeKind::Moved { tick, .. }) = (self.at, self.kind) {
            return write!(f, "{}: moved to tick {tick}", self.at);
        }
        write!(f, "{}: {}", self.at, self.kind)
    }
}

impl fmt::Display for ChangeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Moved { track, tick } => return write!(f, "moved to track {track}, tick {tick}"),
            Self::LeftOut(why) => return write!(f, "left out, since {why}"),
            Self::SurplusLeftOut => "extra bytes beyond the specification, or reserved bits, were omitted",
            Self::BecameFormat1 => "changed to format 1 (format 0 allows only one track)",
            Self::EndOfTrackAdded => "missing end marker added (End of Track or End of Clip)",
            Self::StartOfClipAdded => "missing Start of Clip message added",
            Self::SysExClosed => "missing end marker added to close an open System Exclusive or multi-packet message",
            Self::TextComposed => "characters normalized to Unicode NFC as required by the specification",
            Self::GapBridged(1) => "gap before this event exceeded the 28-bit limit; inserted 1 empty event",
            Self::GapBridged(events) => {
                return write!(f, "gap before this event exceeded the 28-bit limit; inserted {events} empty events");
            }
            Self::OrderChanged => "reordered among events or chunks",
            Self::TakenIn => "moved from after the end marker into the track or clip",
            Self::NoteEnded { tick } => return write!(f, "note now ends at tick {tick}"),
            Self::NoteBegunLater => "note start clipped to the beginning of the passage",
            Self::StateWritten => "active state (program, port, tempo, etc.) written explicitly",
            Self::StateStays => "note inherits channel settings left by earlier music",
            Self::BehindPrefix => "now follows a MIDI Channel Prefix meant for other events",
            Self::Rounded(rounding) if rounding.above == 0 => "time is exact (not rounded)",
            Self::Rounded(rounding) => return write!(f, "time rounded {rounding}"),
            Self::KeySignatureKept => "key signature kept unchanged despite transposition",
            Self::HeldAtStart => "clamped to tick 0 (would have moved before the start)",
            Self::Encoded(encoding) => return write!(f, "text encoded as {encoding}"),
            Self::CodeSetStated(encoding) => return write!(f, "lyric now declares {encoding} for all following lyrics"),
            Self::CodeSetNotStated(encoding) => return write!(f, "all lyrics encoded as {encoding} (not declarable in SMF)"),
            Self::EncodingConfirmed(encoding) => return write!(f, "text encoding confirmed as {encoding}"),
            Self::NotCarried => "left out (not representable in the target format)",
            Self::Translated(loss) => return write!(f, "lost or altered in conversion: {loss}"),
            Self::Stepped => "resulting value written explicitly after Data Increment/Decrement (ignored by clips)",
            Self::OffClock => "tempo is not aligned to a MIDI clock (1/24 quarter note) as clips require",
            Self::OffBar => "time signature is not aligned to a bar boundary as clips require",
            Self::OtherInGroup(group) => {
                let number = group.number();
                return write!(f, "group {number} had its own tempo, time signature, or metronome here; target format has only one");
            }
            Self::ClickAdded => "metronome set to click every quarter note (unspecified in the clip)",
            Self::ClickOnly => "only the primary metronome click was kept; bar accents and subdivisions were omitted",
            Self::ChannelParted(group) => {
                let number = group.number();
                return write!(f, "events on this channel also go to group {number} from here, without earlier channel settings");
            }
            Self::ChannelJoined(group) => {
                return write!(f, "multiple ports share this channel on group {} from here, merging their settings", group.number());
            }
            Self::KeySignatureForAll => "key signature now applies to a track that previously had a different one",
            Self::RubyParted => "part of a ruby annotation (pronunciation guide above text) split into its own ruby",
            Self::EncodingGuessed(encoding) => return write!(f, "text decoded as {encoding} (guessed encoding)"),
            Self::LettersLost => "invalid bytes in the text encoding replaced with U+FFFD",
            Self::KeptAsCharacters(encoding) => {
                return write!(f, "lyric decoded from {encoding} and held as Unicode until written");
            }
        })
    }
}

said!(/// The reason, as it follows the words "left out, since".
    LeftOut, {
    Self::Overridden => "a later event at the same tick overrides it",
    Self::SecondEndOfTrack => "it may occur only once in a track or clip",
    Self::Damaged => "it is damaged and cannot be written as a valid event",
    Self::BehindEndOfTrack => "it appears after the end marker",
    Self::EndWithoutNote => "it ends a note that is not sounding (or is a CC 88 High Resolution Velocity Prefix for one)",
    Self::Repeated => "it repeats a value that is already active",
    Self::EmptyTrack => "track is empty",
    Self::OverEdge => "it falls outside the passage, or occurred before it and cannot be restated",
    Self::NothingToName => "the track or file it names or numbers no longer exists separately",
    Self::OldCodeSet => "it declared an encoding that the following lyrics no longer use",
    Self::Misplaced => "it is only allowed at the start of a track, and one of its kind already exists there",
    Self::StatusInSysEx => "its System Exclusive message contains a byte above 127 (0x7F)",
    Self::Impossible => "it has a value the format cannot store",
    Self::TooLong => "it, or part of its message, exceeds the format length limit",
});

/// `up by 1/3`, `down by 1/3`, or `exact (0)`.
impl fmt::Display for Rounding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let way = match self.above {
            0 => return f.pad("exact (0)"),
            1.. => "up",
            _ => "down",
        };
        write!(f, "{way} by {}/{}", self.above.unsigned_abs(), self.parts)
    }
}

/// The place, and why it cannot be written.
impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.at, self.why)
    }
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::NoTrack => "file has no tracks",
            Self::TooManyTracks => "file has more than 65,535 tracks",
            Self::FormatUnknown => "format is not defined by the MIDI specification",
            Self::DivisionUnknown => "no valid tick division is set (or ticks per quarter note in a clip)",
            Self::Uncertain => "uncertain after reading (must be settled before writing)",
            Self::Damaged(reason) => return write!(f, "damaged: {reason}"),
            Self::Impossible => "value cannot be stored in this format",
            Self::OutOfOrder => "out of order (earlier tick than a preceding event, or on the wrong side of Start/End of Clip)",
            Self::BehindEndOfTrack => "appears after the end marker",
            Self::NoteWithoutEnd => "note has no end, or its end would go to a different group than its start",
            Self::SysExInterrupted => "appears between parts of a System Exclusive message",
            Self::Misplaced => "only allowed at the start of a track, and one of its kind already exists there",
            Self::CopyrightNotAscii => "copyright contains non-ASCII characters (only ASCII is allowed)",
            Self::LyricUndeclared => "file does not declare this lyric's encoding, and it is probably not Windows-1252",
            Self::LyricCodeSetUndefined => "lyric declares an encoding not defined by RP-026",
            Self::LyricMarksChange => {
                "RP-026 lyric markup would change because an encoding declaration that closes an open bracket must be removed"
            }
            Self::TextGuessed => "text encoding was only guessed (must be confirmed before writing)",
            Self::NoLetter(missing) => {
                return write!(f, "encoding cannot represent {:?} (byte {} of text)", QuotedLetter(missing.letter), missing.at);
            }
            Self::LikeCodeSet => "in this encoding, the text would start with an encoding-declaration mark and be misread",
            Self::StatusInSysEx => "System Exclusive message contains a byte above 127 (0x7F)",
            Self::TooLong => "exceeds the format length limit",
            Self::GapTooLong => "gap before this event exceeds the format limit",
            Self::ChunkName => "chunk name is reserved (MThd, MTrk, data) or not 4 printable ASCII characters",
            Self::TempoOffClock => "tempo is not aligned to a MIDI clock (1/24 quarter note) as clips require",
            Self::MeterOffBar => "time signature is not aligned to a bar boundary as clips require",
            Self::PartsBroken => "multi-packet message has missing, out-of-order, or cancelled parts",
            Self::TextWrong => "text is not valid UTF-8, starts with a BOM, or contains a 0x00 byte",
            Self::PropertyExchange => "MIDI-CI Property Exchange message is not allowed in a clip",
            Self::MeterWithoutTempo => "time signature appears before Start of Clip, but its group has no tempo",
            Self::AddressWrong => "tempo, time signature, or metronome is not addressed to its whole group",
            Self::NoSuchPattern => "invalid pattern choice (choose a track number for format 2, or none for formats 0 and 1)",
            Self::NoGroup => "no group is assigned for this port or track",
            Self::TimeNotExact => {
                "target format allows fewer ticks per quarter note than the clip, so this time cannot be represented exactly"
            }
            Self::BothProtocols(group) => {
                return write!(f, "group {} mixes MIDI 1.0 and MIDI 2.0 channel messages", group.number());
            }
        })
    }
}

/// What differs, as the end of a sentence such as "the first difference is: ...".
impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format => f.pad("the format"),
            Self::Division => f.pad("the tick division"),
            Self::HeaderSurplus => f.pad("the extra bytes at the end of the header"),
            Self::Event(place) => place.fmt(f),
            Self::AfterEnd(place) => write!(f, "{place} after End of Track"),
            Self::Track(track) => write!(f, "track {track} (present in only one file)"),
            Self::Chunk(chunk) => write!(f, "chunk {chunk}"),
            Self::Riff => f.pad("only one of the two is wrapped in a RIFF container"),
            Self::RiffBlock(block) => write!(f, "block {block} of the RIFF container"),
            Self::Memory => f.pad("unknown (out of memory while comparing)"),
            Self::Clip(place) => place.fmt(f),
        }
    }
}

/// Its place before the move, and both ticks. How much later everything after it comes, [`MovedBeat::later`], is not printed.
impl fmt::Display for MovedBeat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let earlier = Ticks(self.from.saturating_sub(self.to));
        write!(
            f,
            "{}: moved from tick {} to tick {}, {earlier} earlier",
            self.at, self.from, self.to
        )
    }
}
