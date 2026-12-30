//! Turn an [`Smf`] into the bytes of a file, and the lists that say what was changed or refused.
//!
//! By default (`Texts::ByTheStandard`), [`Smf::write`] gives a file that follows the standard (`Texts::AsTheyAre` and some
//! `Texts::In` choices can relax text encoding rules when requested). Where the standard demands another form than the [`Smf`]
//! has, the list of [`Change`]s says so. What only you can decide on is refused, all of it at once, with the reason for each
//! ([`Why`]). [`build`](crate::smf::build#settle-what-reading-left-uncertain) has the functions to settle it.
//!
//! Building, editing and converting use [`Change`], [`Refusal`] and [`EventPlace`] too.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use midi_format::{read::{ReadOptions, read}, smf::write::{WriteError, WriteOptions}};
//!
//! // The note has no end, since the file was cut off.
//! let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40";
//! let smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
//! match smf.write(&WriteOptions::default()) {
//!     Ok(written) => println!("{} bytes, {} changes", written.bytes.len(), written.changes.len()),
//!     Err(WriteError::Refused(refusals)) => {
//!         for refusal in &refusals {
//!             println!("{refusal}");
//!         }
//! #       assert!(refusals.iter().any(|refusal| refusal.why == midi_format::smf::write::Why::NoteWithoutEnd));
//!     }
//!     Err(error) => return Err(error.into()),
//! }
//! # Ok(())
//! # }
//! ```

use alloc::vec::Vec;

use super::{DamageReason, Division, Event, Format, Meta, Smf, TextKind, What};
use crate::{
    clip::ClipPlace,
    mem::{self, OutOfMemory},
    text::{Encoding, QuotedLetter},
    translate::Loss,
    value::{Group, ordered},
};

mod encode;
mod plan;

pub(super) use plan::{Plan, check, check_new_lyric};

/// The largest number of variable length, and so the longest gap in ticks and the most bytes of an event.
pub(super) const LONGEST: u32 = 0x0FFF_FFFF;

/// The largest number of tracks that the header can state.
pub(super) const MOST_TRACKS: usize = 0xFFFF;

/// The place of an event in an [`Smf`]: the number of its track, and its index in [`Track::events`](super::Track::events), both
/// from 0. It is right only until events are added or removed before it. In [`At::AfterEnd`] the index is that in
/// [`Track::after_end`](super::Track::after_end).
///
/// The [`music`](crate::music) module gives a [`Spot`](crate::music::Spot) instead, which counts the events after End of Track on
/// from the last one before it. [`Smf::event_place`] converts it, and [`Smf::event`] gives the event at a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub struct EventPlace {
    pub track: usize,
    pub event: usize,
}

ordered!(EventPlace, |one| (one.track, one.event));

/// What a [`Change`] or a [`Refusal`] is about. All numbers count from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum At {
    /// The file as a whole, or its header.
    File,
    /// A track.
    Track(usize),
    /// An event of a track.
    Event(EventPlace),
    /// An entry of [`Track::after_end`](super::Track::after_end).
    AfterEnd(EventPlace),
    /// An entry of [`Smf::chunks`].
    Chunk(usize),
    /// An entry of [`Smf::riff`].
    RiffBlock(usize),
    /// Something in a clip.
    Clip(ClipPlace),
}

ordered!(At, |one| one.numbers());

impl At {
    const fn numbers(self) -> (u8, usize, usize) {
        match self {
            Self::File => (0, 0, 0),
            Self::Track(track) => (1, track, 0),
            Self::Event(EventPlace { track, event }) => (2, track, event),
            Self::AfterEnd(EventPlace { track, event }) => (3, track, event),
            Self::Chunk(chunk) => (4, chunk, 0),
            Self::RiffBlock(block) => (5, block, 0),
            Self::Clip(place) => {
                let (part, event) = place.numbers();
                (6, part, event)
            }
        }
    }
}

/// Something that was changed. It prints as one line of English.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    /// Where. The place counts in the file as it was before the call; after converting, in the file that was converted; after
    /// [`Smf::append`], in the file that was appended.
    pub at: At,
    /// What was done.
    pub kind: ChangeKind,
}

/// What was changed. Each function's documentation summarizes its main changes; edits that rebuild tracks or rewrite lyrics may
/// also emit [`ChangeKind::StateWritten`], [`ChangeKind::BehindPrefix`], [`ChangeKind::SysExClosed`], or
/// [`LeftOut::OldCodeSet`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChangeKind {
    /// The event is now in this track at this tick.
    Moved {
        /// The track, from 0; in a clip always 0.
        track: usize,
        /// The time in ticks.
        tick: u64,
    },
    /// It was removed, for this reason.
    LeftOut(LeftOut),
    /// Extra bytes after those that the standard defines for a meta event or for the header were left out. In a clip: reserved
    /// bits were set, and are now 0.
    SurplusLeftOut,
    /// The file stated format 0, but has several tracks; it is now format 1.
    BecameFormat1,
    /// The track had no End of Track, or the clip no End of Clip, and got one.
    EndOfTrackAdded,
    /// The clip had no Start of Clip and got one.
    StartOfClipAdded,
    /// A System Exclusive message had no end and got one: the byte `F7` was added to the event at this place. After an edit the
    /// place is that of an escape instead, which would otherwise have become the next part of the message. In a clip the last
    /// packet was marked as the end, also of a text.
    SysExClosed,
    /// Only in clips: letters and their accents in a text were joined into single characters, as the standard demands:
    /// [`compose`](crate::text::compose).
    TextComposed,
    /// More ticks were before the event than a file can state in one step, so this many empty text events were put in between:
    /// [`WriteOptions::bridge_gaps`].
    GapBridged(u64),
    /// The order changed: the event is now played before one of the same tick that it came after, or the chunk is at another
    /// place among the tracks. For a note at the start of a [passage](Smf::passage): it now comes after something that it came
    /// before.
    OrderChanged,
    /// The event was after End of Track and is now part of the track.
    TakenIn,
    /// The note that starts here now ends at this tick. Before, it had no end or another one. In a clip also if only its release
    /// velocity has changed, because it got the end of another note.
    NoteEnded {
        /// The tick of the end.
        tick: u64,
    },
    /// The note started before the [passage](Smf::passage) and now starts with it.
    NoteBegunLater,
    /// Something that applied here was written again so that it still applies: a port, a device name or a channel prefix. At
    /// [`At::File`] it is the tempo or time signature that applies by default, because the file states none at its start, or an
    /// adjusted bar-bridging time signature added by [`Smf::append`] or [`Clip::to_smf`](crate::clip::Clip::to_smf). At the start
    /// of a [passage](Smf::passage) it is a channel message (or channel prefix for a carried key signature); the place is then the
    /// track that got it, or the note that it is for. At Start of Clip, when a clip is converted, it is the time signature: it is
    /// written so that a bar starts there, with one of another number of beats before it.
    StateWritten,
    /// [`Smf::append`]: this is the first note of the appended file on its channel, and something that the file before has set
    /// there still applies to it, such as a pedal, a pitch bend, the volume or the program.
    StateStays,
    /// The event (a text, key signature, or SysEx message) is now after a channel prefix that does not belong to it, and that
    /// cannot be ended. A program may take it for an event of that channel.
    BehindPrefix,
    /// The time (or, in [`Clip::to_smf`](crate::clip::Clip::to_smf), a tempo) was rounded to the target resolution, by this much.
    Rounded(Rounding),
    /// The notes were transposed, but this key signature was not changed.
    KeySignatureKept,
    /// The event could not be moved so far to the front, and is now at tick 0.
    HeldAtStart,
    /// The text has the same characters as before, but is now stored in this encoding.
    Encoded(Encoding),
    /// A lyric now states that all lyrics have this encoding: the lyric at this place, or, if the place is a track, a new one at
    /// its start.
    CodeSetStated(Encoding),
    /// All lyrics now have this encoding, as you asked with [`Texts::In`], but a file has no way to state it. A program that
    /// follows the standard takes them for Windows-1252 and shows wrong letters, such as "õ" for "ő" in Windows-1250.
    CodeSetNotStated(Encoding),
    /// You have stated with [`Smf::confirm_encoding`] that the text has this encoding.
    EncodingConfirmed(Encoding),
    /// Only when converting: it is not in the new file, because that kind of file has nothing for it, or does not allow so long a
    /// text or such content.
    NotCarried,
    /// Only when converting: this part of a message was lost when it was translated to the other version of MIDI, or was added to
    /// complete it. [`Loss::Precision`] is listed only once for each kind of message, at the first one whose value lost low bits.
    Translated(Loss),
    /// Only when converting to a clip: in a clip a step of a parameter (controllers 96 and 97) has no effect, so the value after
    /// the step was written too (calculated by RP-018).
    Stepped,
    /// Only when converting to a clip: the tempo is at a time where a clip may not have one, because it is not on a MIDI clock
    /// (1/24 of a quarter note). [`Clip::settle_places`](crate::clip::Clip::settle_places) moves it.
    OffClock,
    /// Only when converting to a clip: the time signature is not at the start of a bar, where a clip must have it.
    /// [`Clip::settle_places`](crate::clip::Clip::settle_places) moves it.
    OffBar,
    /// Only when converting a clip: from here on this group has another tempo, time signature or metronome than the new file. A
    /// `.mid` has only one for all, and gets that of the lowest group number that states one.
    OtherInGroup(Group),
    /// Only when converting a clip: the clip does not say how the metronome clicks, but a `.mid` must. It now clicks on each
    /// quarter note, in 6/8 too.
    ClickAdded,
    /// Only when converting a clip: only the main click of the metronome was kept, not the accents inside the bar or the clicks
    /// in between.
    ClickOnly,
    /// Only when converting to a clip: the tracks that use this channel go to several groups, and from here on also to this one.
    /// What was set on the channel in the other groups, such as program, volume, pitch bend or parameters, does not apply here.
    ChannelParted(Group),
    /// Only when converting to a clip: channels of several ports become this one channel of this group, from here on also that of
    /// another port. What is set on one of them now also applies to the notes of the others.
    ChannelJoined(Group),
    /// Only when converting to a clip: this key signature applies to the whole group, or to a channel of it, although another
    /// track that goes there has another one at this time.
    KeySignatureForAll,
    /// Only when converting to a clip: this is a part of a ruby (small letters above the words) that started in a lyric at an
    /// earlier tick. In the clip the two parts are separate.
    RubyParted,
    /// The file does not state the encoding of the text. It was read in this one, the likeliest.
    EncodingGuessed(Encoding),
    /// Some bytes of the text are no character in its encoding. They were replaced by U+FFFD.
    LettersLost,
    /// The lyric had this encoding, but after the edit another one, or none, would apply to it. It is now kept as characters,
    /// [`What::NewLyric`], and gets an encoding when the file is written.
    KeptAsCharacters(Encoding),
}

/// Why something was removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LeftOut {
    /// A later tempo or time signature at the same tick replaces it.
    Overridden,
    /// It is an End of Track after the first one. In a clip: a second Start of Clip, End of Clip or number of ticks in a quarter
    /// note.
    SecondEndOfTrack,
    /// It could not be right: [`What::Damaged`].
    Damaged,
    /// It was after End of Track.
    BehindEndOfTrack,
    /// It ends a note that does not exist, or is controller 88 for such an end.
    EndWithoutNote,
    /// It sets a value that already applies.
    Repeated,
    /// The track had no event.
    EmptyTrack,
    /// It does not fit into the [passage](Smf::passage), or was before its start and cannot be replaced by a message there.
    /// [`Smf::passage`] says which events these are.
    OverEdge,
    /// It is a name, number or start time for a track or file that no longer exists on its own.
    NothingToName,
    /// It stated an encoding that the lyrics after it no longer have.
    OldCodeSet,
    /// It belongs at the start of the track, but another one of its kind is already there.
    Misplaced,
    /// Its System Exclusive message contains a byte above 127, in this part or in another one.
    StatusInSysEx,
    /// It has a value that the format cannot hold.
    Impossible,
    /// It, or another part of its System Exclusive message, has more bytes than a file can state.
    TooLong,
}

/// How far a rounded value is from the exact one: [`Self::above`] / [`Self::parts`]. For example 1 and 3: the rounded value is a
/// third too large.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rounding {
    /// The numerator. Below 0 if the rounded value is too small, 0 if it is exact.
    pub above: i64,
    /// The denominator.
    pub parts: u32,
}

/// Options for writing. The default follows the standard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct WriteOptions {
    /// How texts are written, and which are refused.
    pub texts: Texts,
    /// A file can state at most 268,435,455 (`0FFFFFFF`) ticks between two events. `true`: longer gaps are filled with empty text
    /// events. `false`: they are refused.
    pub bridge_gaps: bool,
}

impl WriteOptions {
    /// Default options following the standard (`Texts::ByTheStandard`, `bridge_gaps: false`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            texts: Texts::ByTheStandard,
            bridge_gaps: false,
        }
    }

    /// Returns a copy with [`Self::texts`] set to `texts`.
    #[must_use]
    pub const fn with_texts(self, texts: Texts) -> Self {
        Self { texts, ..self }
    }

    /// Returns a copy with [`Self::bridge_gaps`] set to `bridge_gaps`.
    #[must_use]
    pub const fn with_bridge_gaps(self, bridge_gaps: bool) -> Self {
        Self {
            bridge_gaps,
            ..self
        }
    }
}

/// Which encoding texts get.
///
/// By the standard a copyright is plain ASCII, and lyrics are in Windows-1252 unless a lyric states Shift-JIS or UTF-16 (RP-026).
/// Other texts are written as they were read; those that you add are UTF-8.
///
/// **Lyrics that you add** get the encoding that applies at their place in the file. If it lacks one of their letters, all lyrics
/// of the file are written in one encoding: Windows-1252 if it has all letters, else Shift-JIS, else UTF-16. So a single "ő" or
/// "ł" turns all lyrics into UTF-16, which older players may not show. The alternative is [`Texts::In`] with an encoding that has
/// the letters, such as [`Encoding::Windows1250`]. But a file cannot state that encoding, so a player shows the right letters
/// only if it is set to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Texts {
    /// Refuse a copyright that is not plain ASCII ([`Why::CopyrightNotAscii`]), and lyrics whose encoding was only guessed
    /// ([`Why::LyricUndeclared`]).
    #[default]
    ByTheStandard,
    /// Write these two byte for byte as well (guessed lyrics can still be refused if a newly added lyric requires choosing another
    /// code set). Use this to get such a file back unchanged.
    AsTheyAre,
    /// Write all texts in this encoding, including the copyright and the lyrics. UTF-16 gets a byte order mark in each text;
    /// UTF-8 gets one only when bare bytes would otherwise be mistaken for another encoding (or, for non-lyrics, begin with
    /// U+FEFF). Texts whose encoding was only guessed are refused ([`Why::TextGuessed`], [`Why::LyricUndeclared`]).
    ///
    /// For lyrics a file can state only Windows-1252, Shift-JIS and UTF-16; other texts can state UTF-16 or UTF-8 via a byte order
    /// mark. Lyrics in any other encoding are listed as [`ChangeKind::CodeSetNotStated`].
    In(Encoding),
}

/// The result of writing.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "it holds the bytes of the file, which are stored nowhere yet"]
#[non_exhaustive]
pub struct Written {
    /// The whole file. Save these bytes yourself, for example with `std::fs::write`.
    pub bytes: Vec<u8>,
    /// Everything in the file that differs from what was written, sorted by place. Empty if nothing had to be changed.
    pub changes: Vec<Change>,
}

/// Why a file was not written or not converted.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteError {
    /// Memory has run out.
    Memory,
    /// Everything that has to be decided or corrected first, sorted by place; never empty.
    Refused(Vec<Refusal>),
}

/// One reason why a file is not written. It prints as one line of English.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Refusal {
    /// What it is about.
    pub at: At,
    /// What is wrong.
    pub why: Why,
}

/// A character that an encoding does not have.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoLetter {
    /// Its position in the text, in bytes from the start of the text in UTF-8.
    pub at: usize,
    /// The character. U+FFFD if the bytes at this position are no character in the encoding of the text.
    pub letter: char,
}

impl core::fmt::Debug for NoLetter {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "NoLetter {{ at: {}, letter: {:?} }}",
            self.at,
            QuotedLetter(self.letter)
        )
    }
}

/// Why something cannot be written, and what you can do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Why {
    /// The file has no track. Add one with [`Smf::add_track`].
    NoTrack,
    /// The file has more than 65,535 tracks.
    TooManyTracks,
    /// No document defines this format. Set [`Smf::format`].
    FormatUnknown,
    /// It is not known how long a tick is, or the value is impossible. Set [`Smf::division`], in a clip
    /// [`Clip::ticks_per_quarter`](crate::clip::Clip::ticks_per_quarter).
    DivisionUnknown,
    /// The event or its time is uncertain; if the place is [`At::File`], all times in seconds are. Accept it with [`Smf::settle`]
    /// or [`Clip::settle`](crate::clip::Clip::settle).
    Uncertain,
    /// The event cannot be right. Remove it with [`Smf::leave_out_damaged`], or set its content with [`Smf::replace`].
    Damaged(DamageReason),
    /// The event has a value that the format cannot hold. Set another with [`Smf::replace`], or remove the event with
    /// [`Smf::leave_out_unwritable`]. When a clip is converted, this can be a tempo that rounds to 0 µs (under 0.5 µs) or above
    /// 16,777,215 µs (at least 16.7772155 seconds per quarter note).
    Impossible,
    /// The event comes after one with a later time; in a clip it can also be on the wrong side of the start or the end. If the
    /// times are right, sort [`Track::events`](super::Track::events) by [`Event::tick`].
    OutOfOrder,
    /// The event is after End of Track. Keep it with [`Smf::take_in_after_end`], or remove it with [`Smf::leave_out_after_end`].
    BehindEndOfTrack,
    /// The note that starts here has no end. Set one with [`Smf::end_notes`] or [`Smf::end_open_notes`]. When converting to a
    /// clip: its end goes to another group than its start.
    NoteWithoutEnd,
    /// The channel message is between the parts of a System Exclusive message, where none is allowed. Move or remove it in
    /// [`Track::events`](super::Track::events).
    SysExInterrupted,
    /// The event belongs at the start of the track, but another one of its kind is already there. Remove it with
    /// [`Smf::leave_out_unwritable`].
    Misplaced,
    /// The copyright may contain only ASCII. Set another text with [`Smf::replace`], or allow it with [`Texts::AsTheyAre`].
    CopyrightNotAscii,
    /// The file does not state the encoding of the lyric, so a program would take it for Windows-1252, which it most likely is
    /// not. State the encoding with [`Smf::confirm_encoding`].
    LyricUndeclared,
    /// The lyrics must be written in another encoding, but this one is in an encoding that no document defines, so its characters
    /// are not known.
    LyricCodeSetUndefined,
    /// The lyrics must be written in another encoding, so an old statement of one has to go. It also ends an open bracket, and
    /// without it the marks in this lyric would mean something else. Close the bracket, or write it as plain text.
    LyricMarksChange,
    /// The text is to be written in another encoding, but its present one was only guessed. State it with
    /// [`Smf::confirm_encoding`].
    TextGuessed,
    /// The text has a character that the wanted encoding does not have. Choose another encoding in [`Texts::In`], or change the
    /// text.
    NoLetter(NoLetter),
    /// In the wanted encoding the text would start with the same bytes as a byte order mark or a statement of an encoding, and
    /// would be read wrongly.
    LikeCodeSet,
    /// A System Exclusive message contains a byte above 127 before its closing `F7`. What was meant cannot be known, and every
    /// program would take it for damage. Remove the message with [`Smf::leave_out_unwritable`], or set its bytes with
    /// [`Smf::replace`].
    StatusInSysEx,
    /// It has more bytes than a file can state: 268,435,455 (`0FFFFFFF`) in an event, 4,294,967,295 in a track, a chunk or the
    /// whole file. [`Smf::leave_out_unwritable`] removes such events. In a clip it can also be a text of more packets than the
    /// standard allows.
    TooLong,
    /// More than 268,435,455 (`0FFFFFFF`) ticks are before this event, or before the end of the track. Allow filling the gap with
    /// [`WriteOptions::bridge_gaps`].
    GapTooLong,
    /// The name of the chunk is not four printable letters, or is that of the header (`MThd`), of a track (`MTrk`) or, in a
    /// `.rmi`, of the MIDI data (`data`).
    ChunkName,
    /// Only in clips: the tempo is not on a MIDI clock, that is, at a whole 1/24 of a quarter note. Move it with
    /// [`Clip::settle_places`](crate::clip::Clip::settle_places).
    TempoOffClock,
    /// Only in clips: the time signature is not at the start of a bar. Move it with
    /// [`Clip::settle_places`](crate::clip::Clip::settle_places).
    MeterOffBar,
    /// Only in clips: a message of several packets lacks some of them, or is several messages.
    PartsBroken,
    /// Only in clips: the text is not UTF-8, starts with a byte order mark, or contains a zero.
    TextWrong,
    /// Only in clips: Property Exchange messages are not allowed in a clip.
    PropertyExchange,
    /// Only in clips: the time signature is before Start of Clip, but its group has no tempo there, which must come before it.
    /// Add one with [`Clip::add_before`](crate::clip::Clip::add_before).
    MeterWithoutTempo,
    /// Only in clips: the tempo, time signature, or metronome is not addressed to its whole group, as it must be.
    AddressWrong,
    /// Only when converting to a clip: a file of format 2 needs the number of the track that is to become the clip, and this one
    /// has no such track, or you gave none. For a file of another format you must not give one.
    NoSuchPattern,
    /// Only when converting to a clip: you gave no group for the port or the track of this event. Only the first such event of
    /// each track is named.
    NoGroup,
    /// Only when converting a clip: it has more than 32,767 ticks in a quarter note, and with fewer, as a `.mid` needs, this time
    /// would not be exact.
    TimeNotExact,
    /// Only in clips: the group has channel messages of both MIDI 1.0 and MIDI 2.0. The place is the first message of the second
    /// kind. [`translate`](crate::translate) turns all into one kind.
    BothProtocols(Group),
}

impl Why {
    /// The reason under which [`Smf::leave_out_unwritable`] removes an event that is refused for this. `None` if it does not
    /// remove it: another function settles it, it is not about one event, or it is about texts.
    const fn left_out(self) -> Option<LeftOut> {
        match self {
            Self::Misplaced => Some(LeftOut::Misplaced),
            Self::StatusInSysEx => Some(LeftOut::StatusInSysEx),
            Self::Impossible => Some(LeftOut::Impossible),
            Self::TooLong => Some(LeftOut::TooLong),
            // Of the whole file, a track or a chunk.
            Self::NoTrack
            | Self::TooManyTracks
            | Self::FormatUnknown
            | Self::DivisionUnknown
            | Self::ChunkName => None,
            // For these there are other functions, and an option.
            Self::Uncertain
            | Self::Damaged(_)
            | Self::BehindEndOfTrack
            | Self::NoteWithoutEnd
            | Self::GapTooLong => None,
            // Of two events, and nobody can tell which one is wrong.
            Self::OutOfOrder | Self::SysExInterrupted => None,
            Self::CopyrightNotAscii
            | Self::LyricUndeclared
            | Self::LyricCodeSetUndefined
            | Self::LyricMarksChange
            | Self::TextGuessed
            | Self::NoLetter(_)
            | Self::LikeCodeSet => None,
            // Only of a clip, or of a file that is to become one.
            Self::TempoOffClock
            | Self::MeterOffBar
            | Self::PartsBroken
            | Self::TextWrong
            | Self::PropertyExchange
            | Self::MeterWithoutTempo
            | Self::AddressWrong
            | Self::NoSuchPattern
            | Self::NoGroup
            | Self::TimeNotExact
            | Self::BothProtocols(_) => None,
        }
    }
}

impl core::fmt::Display for WriteError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Memory => f.write_str("out of memory"),
            Self::Refused(refusals) => match refusals.first() {
                Some(first) if refusals.len() == 1 => write!(f, "cannot write file: {first}"),
                Some(first) => write!(
                    f,
                    "cannot write file ({} reasons; first: {first})",
                    refusals.len()
                ),
                None => f.write_str("cannot write file"),
            },
        }
    }
}

impl core::error::Error for WriteError {}

impl From<OutOfMemory> for WriteError {
    fn from(_: OutOfMemory) -> Self {
        Self::Memory
    }
}

impl Smf {
    /// What [`Smf::write`] refuses because it has to be decided first: all that is uncertain, damaged, out of order or
    /// impossible, and notes without an end. Texts, chunks and events after End of Track are not checked.
    pub(crate) fn undecided(&self) -> Result<Vec<Refusal>, OutOfMemory> {
        let mut plan = Plan::default();
        plan.look_at_file(self)?;
        let modes = plan.look_at_events(self)?;
        plan.look_at_notes(self, modes)?;
        let mut refusals = plan.refusals;
        refusals.retain(|refusal| {
            let is_of_music = match refusal.at {
                At::AfterEnd(_) | At::Chunk(_) | At::RiffBlock(_) => false,
                At::File | At::Track(_) | At::Event(_) | At::Clip(_) => true,
            };
            is_of_music
                && matches!(
                    refusal.why,
                    Why::NoTrack
                        | Why::FormatUnknown
                        | Why::DivisionUnknown
                        | Why::Uncertain
                        | Why::Damaged(_)
                        | Why::Impossible
                        | Why::OutOfOrder
                        | Why::BehindEndOfTrack
                        | Why::NoteWithoutEnd
                        | Why::SysExInterrupted
                        | Why::StatusInSysEx
                )
        });
        if !self.timing_certain {
            mem::push(
                &mut refusals,
                Refusal {
                    at: At::File,
                    why: Why::Uncertain,
                },
            )?;
        }
        Ok(refusals)
    }

    /// The events that [`Smf::leave_out_unwritable`] removes, sorted by place, with one reason or more for each. Lyrics are not
    /// among them. Of an exclusive message only the part that is refused is here.
    pub(super) fn unwritable(&self) -> Result<Vec<(EventPlace, LeftOut)>, OutOfMemory> {
        let mut plan = Plan::default();
        plan.look_at_events(self)?;
        let is_lyric = |event: &Event| {
            matches!(
                event.what,
                What::NewLyric(_) | What::Text(TextKind::Lyric, _)
            )
        };
        let mut found = Vec::new();
        for Refusal { at, why } in plan.refusals {
            let (At::Event(place), Some(why)) = (at, why.left_out()) else {
                continue;
            };
            if !event_at(self, place).is_some_and(is_lyric) {
                mem::push(&mut found, (place, why))?;
            }
        }
        mem::sort_by_key(&mut found, |one| one.0)?;
        Ok(found)
    }

    /// Gives the bytes of the file. It is a `.rmi` if [`Smf::riff`] is `Some`, else a plain `.mid`. The [`Smf`] itself is not
    /// changed.
    ///
    /// **Refused** is anything that requires an explicit decision or cannot be represented in a valid MIDI file — even when the
    /// reader reported `Level::Exact` or `Level::Repaired` (for example, open notes, guessed lyrics by default — or all guessed
    /// texts under [`Texts::In`] — or misplaced duplicate meta events). [`WriteError::Refused`] lists every offending place at
    /// once; see [`build`](crate::smf::build#settle-what-reading-left-uncertain) for the repair steps.
    ///
    /// **In the list [`Written::changes`]:**
    ///
    /// - [`ChangeKind::Moved`]: a tempo or time signature of another track, now in the first one (not in format 2); or a name,
    ///   copyright, device name, sequence number or SMPTE offset, now at the start of its track or of the first one.
    /// - [`ChangeKind::LeftOut`]: a tempo or time signature that a later one at the same tick replaces, a second End of Track, or
    ///   an old statement of the encoding of lyrics.
    /// - [`ChangeKind::EndOfTrackAdded`], [`ChangeKind::SysExClosed`]: an end that was missing.
    /// - [`ChangeKind::BecameFormat1`]: the file stated format 0, but has several tracks.
    /// - [`ChangeKind::SurplusLeftOut`]: extra bytes in the header or in a meta event.
    /// - [`ChangeKind::OrderChanged`]: a chunk or a block of a `.rmi`, now at another place among the others.
    /// - [`ChangeKind::GapBridged`]: empty events in a very long gap, if [`WriteOptions::bridge_gaps`] is set.
    /// - [`ChangeKind::Encoded`], [`ChangeKind::CodeSetStated`], [`ChangeKind::CodeSetNotStated`]: another encoding for texts.
    ///
    /// ```
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # use midi_format::read::{ReadOptions, read};
    /// # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
    /// # let smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
    /// use midi_format::smf::write::WriteOptions;
    ///
    /// let written = smf.write(&WriteOptions::default())?;
    /// for change in &written.changes {
    ///     println!("{change}");
    /// }
    /// // The end of a note keeps its form, so this file comes out as it went in.
    /// assert_eq!(written.bytes, bytes);
    /// # Ok(())
    /// # }
    /// ```
    pub fn write(&self, options: &WriteOptions) -> Result<Written, WriteError> {
        // In steps, so that not all of them stand on the stack at one time.
        let mut plan = Plan::default();
        plan.look_at_texts(self, options.texts)?;
        plan.look_at_file(self)?;
        let modes = plan.look_at_events(self)?;
        plan.look_at_notes(self, modes)?;
        plan.sort()?;
        let mut lengths = Vec::new();
        plan.count(self, options, &mut lengths)?;
        let sizes = plan.sizes(self, &lengths)?;
        if !plan.refusals.is_empty() {
            mem::sort_by_key(&mut plan.refusals, |refusal| refusal.at)?;
            return Err(WriteError::Refused(plan.refusals));
        }
        mem::sort_by_key(&mut plan.changes, |change| change.at)?;
        let mut bytes = Vec::new();
        self.write_all(plan.walk(), &lengths, sizes, &mut bytes)?;
        Ok(Written {
            bytes,
            changes: plan.changes,
        })
    }
}

/// Whether a division can be written: a number of ticks above 32,767 would be read as frames.
pub(super) const fn division_is_possible(division: Division) -> bool {
    match division {
        Division::Quarter(ticks) => ticks.get() <= 0x7FFF,
        Division::Frames(..) => true,
        Division::Unknown(_) => false,
    }
}

/// How many bytes these are.
pub(crate) fn length(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
}

/// A length that was checked before to fit into 32 bits.
pub(crate) fn low_32_bits(length: u64) -> u32 {
    u32::try_from(length).unwrap_or(u32::MAX)
}

/// Whether a chunk can have this name: four printable letters.
pub(crate) fn is_chunk_name(name: [u8; 4]) -> bool {
    name.iter().all(|letter| matches!(letter, 0x20..=0x7E))
}

/// Removes the first place from a sorted list if it is this one.
pub(super) fn take(list: &mut &[EventPlace], place: EventPlace) -> bool {
    match *list {
        [first, rest @ ..] if *first == place => {
            *list = rest;
            true
        }
        _ => false,
    }
}

/// Whether an event sends something: a channel event, a System Exclusive one or an escape.
pub(crate) const fn is_sent(what: &What) -> bool {
    matches!(what, What::Channel(_) | What::SysEx(_) | What::Escape(_))
}

/// Whether it is End of Track.
pub(crate) const fn is_end(what: &What) -> bool {
    matches!(what.meta(), Some(Meta::EndOfTrack))
}

/// The meta events that must stand at the start.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Opening {
    Number,
    Copyright,
    Name,
    Offset,
    Device,
}

impl Opening {
    /// `None` for every other event.
    pub const fn of(what: &What) -> Option<Self> {
        match what {
            What::Meta(Meta::SequenceNumber(_)) | What::MetaLonger(Meta::SequenceNumber(_), _) => {
                Some(Self::Number)
            }
            What::Meta(Meta::SmpteOffset(_)) | What::MetaLonger(Meta::SmpteOffset(_), _) => {
                Some(Self::Offset)
            }
            What::Text(TextKind::Copyright, _) => Some(Self::Copyright),
            What::Text(TextKind::Name, _) => Some(Self::Name),
            What::Text(TextKind::Device, _) => Some(Self::Device),
            What::Text(..)
            | What::NewLyric(_)
            | What::Channel(_)
            | What::SysEx(_)
            | What::Escape(_)
            | What::Meta(_)
            | What::MetaLonger(..)
            | What::Sequencer(_)
            | What::UnknownMeta(..)
            | What::Damaged(..) => None,
        }
    }

    /// Whether it may stand in the first track only.
    pub const fn in_first_track(self, format: Format) -> bool {
        match self {
            Self::Copyright => true,
            Self::Offset | Self::Number => !matches!(format, Format::Patterns),
            Self::Name | Self::Device => false,
        }
    }
}

/// The event at a place.
pub(super) fn event_at(smf: &Smf, place: EventPlace) -> Option<&Event> {
    smf.tracks.get(place.track)?.events.get(place.event)
}
