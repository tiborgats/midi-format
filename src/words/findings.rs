//! What a reader found and did.

use core::fmt;

use super::{Many, places::Bytes, said};
use crate::report::{
    ClipFault, Done, Finding, FindingKind, Level, Place, Stretch, StretchKind, TrackPlace,
};

said!(Level, {
    Self::Exact => "exact",
    Self::Repaired => "repaired",
    Self::Uncertain => "uncertain",
    Self::Lost => "lost",
});

impl fmt::Display for FindingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::BytesBeforeHeader => "extra bytes before the MIDI file header",
            Self::Wrapped => "MIDI file is wrapped inside a RIFF container",
            Self::RiffSizeWrong => "wrong size stated in the RIFF container",
            Self::RiffDataMissing => "missing or damaged 'data' block header before the MIDI data in the RIFF container",
            Self::RiffDataNotFirst => "RIFF container has another block before the MIDI 'data' block",
            Self::RiffSecondData => "RIFF container has a second 'data' block",
            Self::RiffPaddingWrong => "padding byte after an odd-sized RIFF block is not 0x00",
            Self::LineEndsChanged => "line endings were converted as in a text file, corrupting the MIDI data",
            Self::LineEndsSuspected => "line endings may have been converted as in a text file, corrupting the MIDI data",
            Self::Zeros => "several consecutive events consist only of 0x00 bytes",
            Self::FileCut => "file ends unexpectedly (truncated)",
            Self::SecondHeader => "a second MIDI file follows this one",
            Self::HeaderLonger => "header is longer than 6 bytes",
            Self::HeaderLengthWrong => "stated header length is wrong",
            Self::MoreTracks => "more tracks than the header states",
            Self::FewerTracks => "fewer tracks than the header states",
            Self::FormatZeroManyTracks => "header states format 0 (single track), but multiple tracks were found",
            Self::FormatUnknown => "header states a format not defined by the MIDI specification",
            Self::TrackLengthMiscounted =>
                "track states length 0 or 0xFFFFFFFF, or all tracks are off by the same number of bytes",
            Self::TrackNameWrong => "track does not begin with the ASCII tag 'MTrk'",
            Self::UnknownChunk => "file contains a non-track chunk",
            Self::Padding => "0x00 padding bytes outside chunks",
            Self::EndOfTrackIncomplete => "End of Track is incomplete (missing its trailing 0x00 length byte)",
            Self::EndOfTrackLonger => "End of Track has unexpected payload bytes (possibly events)",
            Self::PaddingAfterEndOfTrack => "a trailing byte, 0x00 padding bytes, or a second End of Track follows End of Track",
            Self::BytesAfterEndOfTrack => "unreadable bytes follow End of Track",
            Self::NoStatus => "data bytes without a preceding status byte",
            Self::Unreadable => "byte cannot start an event",
            Self::EventOverEnd => "event extends past the end of its track",
            Self::MetaLonger => "meta event has more bytes than the MIDI specification defines",
            Self::MetaTooShort => "meta event has fewer bytes than the MIDI specification requires",
            Self::KeySignatureImpossible => "invalid key signature",
            Self::TimeSignatureImpossible => "invalid time signature",
            Self::SmpteOffsetImpossible => "invalid start time (SMPTE offset)",
            Self::ChannelPrefixImpossible => "MIDI Channel Prefix names an invalid channel",
            Self::MetaTypeImpossible => "meta event type is above 0x7F (invalid)",
            Self::MetaMisplaced => "meta event is at a position forbidden by the MIDI specification",
            Self::SysExOpen => "System Exclusive message has no terminating 0xF7",
            Self::SysExInterrupted => "another event appears between parts of a System Exclusive message",
            Self::NumberPadded => "variable-length quantity uses more than the 4 bytes allowed",
            Self::DivisionImpossible => "header states an invalid tick division, so timing in seconds is unknown",
            Self::TempoZero => "tempo is 0 (invalid)",
            Self::NoTempo => "file specifies no tempo",
            Self::TempoOutsideFirstTrack => "tempo or time signature is outside track 0",
            Self::TempoTwice => "conflicting tempos or time signatures at the same tick",
            Self::NotesInFirstTrack => "track 0 contains notes, though format 1 reserves it for tempo and time signatures",
            Self::Clip(fault) => return fault.fmt(f),
            Self::Habit(habit) => return habit.fmt(f),
        })
    }
}

said!(ClipFault, {
    Self::SizeOdd => "clip size is not a multiple of 4 bytes",
    Self::TicksMissing => "ticks per quarter note is missing or 0",
    Self::TicksTwice => "ticks per quarter note is stated more than once",
    Self::StartOfClip => "Start of Clip is missing or duplicated",
    Self::EndOfClipMissing => "clip has no End of Clip",
    Self::AfterEndOfClip => "data follows End of Clip",
    Self::ClockstampMissing => "message has no preceding Delta Clockstamp (keeps the previous message's tick)",
    Self::ClockstampInside => "Delta Clockstamp appears inside a multi-packet message",
    Self::PartsBroken => "multi-packet message has missing, out-of-order, or cancelled parts",
    Self::GroupWithoutTempo => "group specifies no tempo",
    Self::TempoTwice => "group has multiple tempos or time signatures before Start of Clip",
    Self::Order => "message is out of the order required by the clip specification",
    Self::PropertyExchange => "MIDI-CI Property Exchange message is not allowed in a clip",
    Self::AddressWrong => "tempo, time signature, or metronome is not addressed to its whole group",
    Self::BothProtocols => "group mixes MIDI 1.0 and MIDI 2.0 channel messages",
    Self::ClockstampRepeated => "Start of Clip's Delta Clockstamp is repeated after it (ambiguous timing)",
    Self::ProfileWrong => "MIDI-CI Set Profile On message does not match the form required in a clip",
    Self::PacketDamaged => "packet contains an invalid value",
    Self::ReservedBits => "reserved bits are non-zero (must be 0)",
});

said!(Done, {
    Self::Kept => "kept as written",
    Self::Skipped => "skipped",
    Self::KeptRaw => "kept as raw bytes",
    Self::Repaired => "corrected while reading",
    Self::ReadOn => "resumed at the next certain position",
    Self::Stopped => "stopped; remaining bytes not read",
    Self::KeptBefore => "previous value kept",
    Self::TookDefault => "specification default applied",
    Self::Guessed => "most likely interpretation chosen (may be wrong)",
    Self::ChangedBack => "conversion undone before reading",
});

/// The number of the track, from 0: `track 1`. The number of its chunk is not printed.
impl fmt::Display for TrackPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "track {}", self.track)
    }
}

/// The first and the last byte in the file, counted from 0, and the tick if it is known: `bytes 0x1e to 0x21, tick 96`. Where
/// something is missing and there are no bytes, `before byte 0x1e`.
impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Bytes(&self.bytes).fmt(f)?;
        match self.tick {
            Some(tick) => write!(f, ", {tick}"),
            None => Ok(()),
        }
    }
}

/// One line: the level, the track, what is wrong, the first place, and what the reader did. Further places are only counted.
/// [`Finding::also`] and [`Finding::damage`] are not printed.
impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.level)?;
        if let Some(track) = self.track {
            write!(f, ", {track}")?;
        }
        write!(f, ": {}", self.kind)?;
        if let [first, more @ ..] = self.places.as_slice() {
            write!(f, ", {first}")?;
            if !more.is_empty() {
                write!(f, " and {}", Many(more.len(), "more place"))?;
            }
        }
        write!(
            f,
            "; {}{}",
            self.done,
            if self.expected { "; accepted" } else { "" }
        )
    }
}

impl fmt::Display for StretchKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Header => "header",
            Self::Frame => {
                "clip framing (ticks per quarter note, Start/End of Clip, and clockstamps)"
            }
            Self::Events(1) => "1 event",
            Self::Events(count) => return write!(f, "{count} events"),
            Self::Parts => "continuation packets of a multi-packet message",
            Self::Chunk => "non-track chunk",
            Self::Skipped => "skipped",
            Self::Lost => "lost",
            Self::RemovedLineEnds => "removed 0x0D bytes from text line-ending conversion",
        })
    }
}

/// The bytes, counted from 0, and what they are.
impl fmt::Display for Stretch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", Bytes(&self.bytes), self.kind)
    }
}
