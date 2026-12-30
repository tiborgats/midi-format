//! What is wrong with a file, where, and what the reader did about it.
//!
//! [`read`](crate::read::read) returns a [`Report`] together with the content of the file. A program can use it like this:
//!
//! 1. Check `report.accepts(Level::Repaired)`. If it is `true`, nothing in the file is uncertain or lost.
//! 2. If not, show the user [`Report::faults`]. Each [`Finding`] prints as one line of English. To react to a certain fault, or
//!    to show it in another language, match [`Finding::kind`].
//! 3. To use the good part of a damaged file, look at the [`Level`] that each event, note and track has
//!    ([`Event::level`](crate::smf::Event::level), [`Track::level`](crate::smf::Track::level)).
//!
//! Not every finding is a fault. For example, a file that omits tempo breaks no rule (`Level::Exact`). The four filter/flag
//! combinations work as follows:
//!
//! | Case | `level` | `damage` | `expected` | In `faults()`? | In `unexpected()`? |
//! |---|---|---|---|---|---|
//! | Harmless fact (e.g. `NoTempo`, `Wrapped`) | `Exact` | `false` | `false` | No | Yes |
//! | Unambiguous repair (e.g. `MoreTracks`) | `Repaired` | `false` | `false` | Yes | Yes |
//! | Accepted [`Habit`] (via `ReadOptions::accept`) | `Repaired` | `false` | `true` | Yes | No |
//! | Unaccepted doubt or damage | `Uncertain` / `Lost` | `true` for damage; `false` for non-damaging doubts | `false` | Yes | Yes |
//!
//! Check `level` (or `report.accepts(...)`), not `damage`, to test whether anything is uncertain or lost.
//!
//! ```
//! use midi_format::{
//!     Level, ReadOptions,
//!     habit::{Habit, Habits},
//!     program::Program,
//!     read,
//! };
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     // A file with one note. Its track lacks the required End of Track marker.
//!     let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x08\0\x90\x3C\x40\x60\x80\x3C\x40";
//!
//!     let options = ReadOptions::new(10_000_000);
//!     let reading = read(bytes, &options)?;
//!     for finding in reading.report.faults() {
//!         println!("{finding}");
//!     }
//!     // The track may have been truncated, so every event in it is marked Uncertain.
//!     assert_eq!(reading.report.worst(), Level::Uncertain);
//!
//!     // Some programs omit End of Track in every file. If you know the source, accept that habit by program ...
//!     let by_program = options.with_accept(Program::OcamlMm.habits());
//!     // ... or by the specific habit itself.
//!     let by_habit = options.with_accept(Habits::NONE.with(Habit::EndOfTrackMissing));
//!     for options in [by_program, by_habit] {
//!         assert_eq!(read(bytes, &options)?.report.worst(), Level::Repaired);
//!     }
//!     Ok(())
//! }
//! ```

use alloc::vec::Vec;
use core::ops::Range;

use crate::{
    habit::Habit,
    mem::{self, Limit, OutOfMemory},
    smf::Tick,
    value::ordered,
};

/// How far something can be trusted: an event, a track, or a whole file.
///
/// The levels are ordered from best to worst and can be compared: what is at most [`Level::Repaired`] can be trusted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Level {
    /// Read as written.
    #[default]
    Exact,
    /// A rule of the standard was broken, but only one reading makes sense.
    Repaired,
    /// May be wrong: several readings were possible, or there is damage in the same track.
    Uncertain,
    /// Could not be read, or is missing.
    Lost,
}

ordered!(Level, |one| one.number());

impl Level {
    const fn number(self) -> u8 {
        match self {
            Self::Exact => 0,
            Self::Repaired => 1,
            Self::Uncertain => 2,
            Self::Lost => 3,
        }
    }
}

/// What was found in a file: a fault, or a harmless fact.
///
/// Each entry says what is wrong, what the reader does then, and which [`Level`] the finding has. Where it says *damage*, the
/// whole track becomes uncertain, because damage is often noticed only some bytes after the place where it is.
///
/// Terms used here:
///
/// - **Tick:** the unit of time in a file, usually a fraction of a quarter note.
/// - **Chunk:** a section of the file: four letters, a length, and as many bytes. The header (`MThd`) is a chunk, and so is
///   each track (`MTrk`).
/// - **Delta time:** the number of ticks since the event before. Each event of a track begins with it.
/// - **Status byte:** the byte, 80 to FF in hexadecimal, that says what kind of event it is. The **data bytes** after it, such
///   as key and velocity, are 0 to 127.
/// - **Running status:** a channel message (a note, a controller and so on) may leave out its status byte if that is the same
///   as in the channel message before.
/// - **Meta event:** an event for programs, not for instruments: tempo, time signature, texts. It begins with `FF`.
/// - **End of Track:** the meta event `FF 2F 00`, which must be the last event of each track.
/// - **System Exclusive:** a message of any length whose content a manufacturer defines. It begins with `F0` and ends with
///   `F7`.
/// - **RIFF file:** a container made of blocks, each with a name, a size and its content. A `.rmi` file is a MIDI file in the
///   block `data` of a RIFF file.
///
/// `docs/research/faults.md` in the repository says which programs cause a fault, and how other programs treat it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FindingKind {
    /// There are other bytes before the header of the MIDI file, for example the 128 bytes of MacBinary, from old Macintosh
    /// transfers. They are skipped: `Repaired`. If there is a track or another header among them, they are probably an earlier
    /// file with a broken header: `Lost`.
    BytesBeforeHeader,
    /// The MIDI file is inside a RIFF file, as in every `.rmi`. This is no fault: `Exact`.
    Wrapped,
    /// A size in the RIFF file is wrong. The music is not affected. `Repaired` if it is the size of the whole file or of the
    /// block with the MIDI file. `Uncertain` if it is that of another block, because the end of that block may be missing.
    RiffSizeWrong,
    /// In the RIFF file, the name `data` or the size before the MIDI file is damaged or missing. The MIDI file was found all
    /// the same: `Repaired`.
    RiffDataMissing,
    /// In the RIFF file, another block comes before the MIDI file, which must be the first. The music is not affected:
    /// `Repaired`.
    RiffDataNotFirst,
    /// The RIFF file has a second block named `data`. It is not read, but kept in [`Smf::riff`](crate::smf::Smf::riff):
    /// `Repaired`.
    RiffSecondData,
    /// In the RIFF file, the byte that fills up a block of odd length is not 0. The music is not affected: `Repaired`.
    RiffPaddingWrong,
    /// The file was transferred as if it were a text, and a byte `0D` was put before every `0A`. The reader took these bytes
    /// out again: `Repaired`. If the file can also be read as it came, the change is only likely: `Uncertain`, and damage to
    /// all tracks. All byte positions in the report count without the bytes that were taken out.
    LineEndsChanged,
    /// The file may have been transferred as if it were a text: its chunks do not fit, and there is a `0D` before every `0A`.
    /// But taking these bytes out does not make the chunks fit either, so the file was read as it is: `Uncertain`.
    LineEndsSuspected,
    /// Two or more events in a row consist only of zeros. Because of running status they read as events, but a part of a file
    /// that was overwritten with zeros looks the same: `Uncertain`, damage.
    Zeros,
    /// The file ends in the middle of a track, a chunk or a packet. What comes before is kept. `Repaired` if no more than the
    /// End of Track is missing, else `Lost`.
    FileCut,
    /// Another MIDI file follows this one. Only the first is read: `Repaired`. To read the other, give the bytes from this
    /// place on to [`read`](crate::read::read). If the second header is damaged, the rest of the file is `Lost`.
    SecondHeader,
    /// The header has more than the usual six bytes, which the standard allows. The others are kept in
    /// [`Smf::header_surplus`](crate::smf::Smf::header_surplus): `Exact`.
    HeaderLonger,
    /// The header states a wrong length for itself: `Repaired`. Or bytes of the header may be missing: `Uncertain`. Then the
    /// length of a tick is uncertain too, and with it every time in seconds
    /// ([`Smf::timing_certain`](crate::smf::Smf::timing_certain)).
    HeaderLengthWrong,
    /// The file has more tracks than the header states. All are read: `Repaired`.
    MoreTracks,
    /// The file has fewer tracks than the header states. Either that number is wrong or tracks are missing: `Uncertain`. If the
    /// file was also cut off: `Lost`.
    FewerTracks,
    /// The header states format 0, which has a single track, but there are several. They are read as tracks that play together,
    /// as in format 1: `Repaired`.
    FormatZeroManyTracks,
    /// The header states a format other than 0, 1 and 2, or its format is missing. The file is read as format 1, in which all
    /// tracks play together: `Uncertain`.
    FormatUnknown,
    /// One of two things about the stated length of tracks:
    ///
    /// - `Repaired`, in a track: it states 0 or `FFFFFFFF` as its length. The reader looked for its end.
    /// - `Exact`, about the whole file: every track states a length that is wrong by the same number of bytes. Most often the
    ///   program that wrote the file counts wrongly. Each track also has the finding [`Habit::TrackLengthWrong`].
    TrackLengthMiscounted,
    /// A chunk is not named `MTrk`, but its content reads as a track, and the header states more tracks than there are
    /// otherwise. It is read as a track: `Uncertain`, damage.
    TrackNameWrong,
    /// A chunk that is no track. The standard allows it, and some manufacturers keep their own data in one. It is kept in
    /// [`Smf::chunks`](crate::smf::Smf::chunks): `Exact`.
    UnknownChunk,
    /// Zeros between the chunks or after the last one, or in a RIFF file outside of its blocks. They are skipped: `Repaired`.
    Padding,
    /// A track ends with `FF 2F`: its End of Track lacks the last byte, `00`. Nothing else is missing: `Repaired`.
    EndOfTrackIncomplete,
    /// An End of Track has content, though it must be empty. This content may be events that belong to the track: `Uncertain`,
    /// damage.
    EndOfTrackLonger,
    /// After its End of Track, a track has a single byte, only zeros, or another End of Track. The music is not affected:
    /// `Repaired`.
    PaddingAfterEndOfTrack,
    /// After its End of Track, a track has bytes that do not read cleanly up to a second End of Track: `Lost`, damage. For events
    /// that read cleanly up to a second End of Track, see [`Habit::EventsAfterEndOfTrack`].
    BytesAfterEndOfTrack,
    /// An event has no status byte, and there is no channel message before it in the track whose status byte could apply. A
    /// track that is read from a wrong place looks like this. The rest of the track is `Lost`; damage.
    NoStatus,
    /// An event begins with `F4` or `F5`. These bytes have no defined meaning or length, so the place of the next event is
    /// unknown. The rest of the track is `Lost`; damage.
    Unreadable,
    /// An event is longer than what is left of its track, or states a length that no event can have. The rest of the track is
    /// `Lost`; damage.
    EventOverEnd,
    /// A meta event has more bytes than the standard defines, which a later version of the standard may allow. The known part
    /// is used, the rest is kept in [`What::MetaLonger`](crate::smf::What::MetaLonger): `Exact`.
    MetaLonger,
    /// A meta event has fewer bytes than its value needs. It is kept as [`What::Damaged`](crate::smf::What::Damaged) and has no
    /// effect. `Uncertain` for a tempo or a time signature, because the times or bars after it may be wrong; else `Repaired`.
    MetaTooShort,
    /// A key signature has more than 7 sharps or flats, or is neither major nor minor. It is kept as
    /// [`What::Damaged`](crate::smf::What::Damaged) and has no effect: `Repaired`.
    KeySignatureImpossible,
    /// The upper number of a time signature is 0, or the lower one is above 65,536. It has no effect, so the bars after it may
    /// be wrong: `Uncertain`.
    TimeSignatureImpossible,
    /// An SMPTE offset, the start time of a track in hours, minutes, seconds and frames, has an impossible value. It is kept as
    /// [`What::Damaged`](crate::smf::What::Damaged), and the notes are not affected: `Repaired`.
    SmpteOffsetImpossible,
    /// A channel prefix, the meta event that says to which channel the texts after it belong, names a channel that does not
    /// exist. It is kept as [`What::Damaged`](crate::smf::What::Damaged) and has no effect: `Repaired`.
    ChannelPrefixImpossible,
    /// A meta event has a type above `7F`, which does not exist. It is kept as [`What::Damaged`](crate::smf::What::Damaged) and
    /// has no effect: `Repaired`.
    MetaTypeImpossible,
    /// A meta event is where the standard forbids it: a sequence number or SMPTE offset (outside format 2) or a copyright notice
    /// that is not at the start of the first track, a track name after tick 0, a device name that is not at the start of its track
    /// or is the second there. It is kept: `Repaired`.
    MetaMisplaced,
    /// A System Exclusive message has no end (`F7`). It is kept as it is: `Repaired`.
    SysExOpen,
    /// Another message comes between the parts of a System Exclusive message:
    ///
    /// - in a `.mid` a channel message: all parts are kept, `Repaired`;
    /// - in a `.midi2` another packet of the same group, which ends the message by the standard: the parts are joined all the
    ///   same, `Uncertain`.
    SysExInterrupted,
    /// A delta time or a length is written with more than the four bytes allowed. The bytes in front only add zeros, so the
    /// value is clear: `Repaired`.
    NumberPadded,
    /// The division, which is the field of the header that says how long a tick is, has an impossible value or is missing. The
    /// events have times in ticks, but none in seconds: `Uncertain`.
    DivisionImpossible,
    /// A tempo is 0. It has no effect, and the tempo before it still applies, so the times after it may be wrong: `Uncertain`.
    TempoZero,
    /// The file states no tempo. This is no fault: `Exact`. In a `.mid`, 120 quarter notes a minute apply then. A `.midi2` has
    /// no such default.
    NoTempo,
    /// Outside format 2, a tempo or a time signature is outside the first track, where the standard wants all of them. It is used
    /// all the same: `Repaired`.
    TempoOutsideFirstTrack,
    /// There are two different tempos, or two different time signatures, at the same tick. The last one is used: `Uncertain`.
    TempoTwice,
    /// In a file of format 1, the first track has notes, though it is meant for tempos and time signatures. They are read as in
    /// any track: `Exact`.
    NotesInFirstTrack,
    /// A fault that only a MIDI Clip File (`.midi2`) can have: see [`ClipFault`].
    Clip(ClipFault),
    /// A mistake that some programs always make: see [`Habit`]. You can tell the reader to accept it.
    Habit(Habit),
}

/// What is wrong with a MIDI Clip File (`.midi2`).
///
/// Where an entry says *damage*, everything in the clip becomes [`Level::Uncertain`], because packets may be missing or in the
/// wrong place.
///
/// Terms used here:
///
/// - **Packet:** 4, 8, 12 or 16 bytes with a message, or with a part of a long one such as a text.
/// - **Clockstamp:** the packet before a message that says how many ticks to wait before it.
/// - **Group:** a set of 16 channels. A clip has up to 16 groups.
/// - **Start of Clip** and **End of Clip:** the packets before the first bar and after the end of the music. What comes before
///   Start of Clip are settings, in this order: profiles, the ticks per quarter note, tempos, time signatures, all others.
///
/// Section 4, H, of `docs/research/faults.md` in the repository says how other programs treat them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ClipFault {
    /// The size of the clip is no multiple of 4 bytes, and it does not close with a proper End of Clip. A byte is missing or
    /// one too many, and nothing tells where. The bytes that are left over are `Lost`; damage.
    SizeOdd,
    /// The number of ticks per quarter note is missing (damage) or 0. In both cases there are times in ticks, but none in
    /// seconds: `Uncertain`.
    TicksMissing,
    /// The number of ticks per quarter note is stated twice. The first one is used: `Uncertain`, damage.
    TicksTwice,
    /// There is no Start of Clip, or a second one: `Uncertain`, damage. Without one, all events except profiles are in
    /// [`Clip::after`](crate::clip::Clip::after). A second one is skipped.
    StartOfClip,
    /// There is no End of Clip, so the file may have been cut off: `Uncertain`, damage.
    EndOfClipMissing,
    /// There is data after End of Clip. Messages are kept in [`Clip::after_end`](crate::clip::Clip::after_end), the rest is
    /// skipped: `Repaired`.
    AfterEndOfClip,
    /// There is no clockstamp before the ticks per quarter note, a setting, Start of Clip or End of Clip, where the standard
    /// requires one. The time of the message before applies: `Repaired`.
    ClockstampMissing,
    /// There is a clockstamp between the parts of a long message. The message has the time of its first part: `Repaired`.
    ClockstampInside,
    /// A long message lacks its first part, its last part or one between, or was aborted by its sender. The parts that are there
    /// are kept: `Uncertain`, for this message only.
    PartsBroken,
    /// A group has messages but no tempo, while another group has one. In a clip, a tempo applies only to its own group. This
    /// is no fault: `Exact`.
    GroupWithoutTempo,
    /// A group has two tempos or two time signatures before Start of Clip. The last one is used: `Uncertain`, damage.
    TempoTwice,
    /// Something else is not where it must be, for example a tempo after other settings. `Uncertain` and damage if packets may
    /// be missing or in the wrong place, else `Repaired`.
    Order,
    /// The clip has a Property Exchange message, with which connected devices read and set each other's properties. The
    /// standard forbids it in a file. It is kept: `Repaired`.
    PropertyExchange,
    /// A tempo, time signature, or metronome is not addressed to its whole group, as it must be. Whom it is meant for is unknown,
    /// so it is kept but applies to no group: `Uncertain`.
    AddressWrong,
    /// A group has channel messages of both MIDI 1.0 and MIDI 2.0, which the standard forbids. All are kept: `Repaired`. There
    /// is one place for each group, where the second kind begins. To bring a group to one kind, use
    /// [`translate`](crate::translate).
    BothProtocols,
    /// The first tempo or time signature after Start of Clip has the same clockstamp as Start of Clip. The standard allows this
    /// as a repetition, but it could also mean a further step in time. It is read as a repetition: `Uncertain`, and so are all
    /// times after it.
    ClockstampRepeated,
    /// A Set Profile On (the message that turns on a profile, a standard set of functions) has contents that do not fit:
    /// `Uncertain`. Or it is not sent from all devices to all, as it must be in a file: `Repaired`.
    ProfileWrong,
    /// A packet has a value that is not allowed. It is kept as its bytes: `Uncertain`, for this message only.
    PacketDamaged,
    /// Bits are set that must be 0, for example those after the last byte that a part of a long message states: `Repaired`. In
    /// an event the bits are kept. Those of clockstamps, empty messages (NOOP), the ticks per quarter note, Start of Clip and
    /// End of Clip are not.
    ReservedBits,
}

/// What the reader did with the faulty bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Done {
    /// Kept them as they are.
    Kept,
    /// Skipped them.
    Skipped,
    /// Kept the bytes, without a value for them.
    KeptRaw,
    /// Read them in the only way that makes sense.
    Repaired,
    /// Went on reading at the next place that is certain.
    ReadOn,
    /// Stopped there. The rest is lost.
    Stopped,
    /// Ignored the value. The one before it still applies.
    KeptBefore,
    /// Used the value that the standard sets.
    TookDefault,
    /// Chose the most likely of several readings.
    Guessed,
    /// Undid the change to the file, then read it.
    ChangedBack,
}

/// Which track of the file: its number among the tracks, and its number among all chunks (sections) of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TrackPlace {
    /// Its number among the tracks, from 0: the index in [`Smf::tracks`](crate::smf::Smf::tracks).
    pub track: u32,
    /// Its number among the chunks of the MIDI file. The header is 0, so without other chunks the first track is 1.
    pub chunk: u32,
}

/// Where in the file, and when in the music, something was found.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Place {
    /// The bytes of the file, counted from 0. For an event they include its delta time, or in a clip the clockstamps before it.
    ///
    /// An empty range (`30..30`) means that something is missing before that byte. If the number is the size of the file, it is
    /// missing at the end.
    ///
    /// The numbers count in the bytes that you gave to [`read`](crate::read::read), with one exception:
    /// [`FindingKind::LineEndsChanged`].
    pub bytes: Range<u32>,
    /// The time in ticks, counted from the start of the track, or in a clip from the start of the file. `None` if the finding
    /// is not about an event but about the file itself, such as its header. [`Tick::certain`] says whether you can rely on the
    /// number.
    pub tick: Option<Tick>,
}

impl Place {
    /// `Clone::clone` is forbidden in the crate, because of the types whose copy takes memory. This one takes none.
    const fn copy(&self) -> Self {
        Self {
            bytes: self.bytes.start..self.bytes.end,
            ..*self
        }
    }
}

impl Clone for Place {
    fn clone(&self) -> Self {
        self.copy()
    }
}

/// One fault or fact, with all places where it was found.
///
/// The same [`Self::kind`] with the same [`Self::level`] in the same track is one finding with several [`Self::places`].
///
/// A finding prints as one line of English. This gives the first place in full, and how many more there are.
/// Does not implement `Clone` to stay OOM-safe; use [`Self::try_clone`].
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Finding {
    /// What was found.
    pub kind: FindingKind,
    /// How far the content at these places can be trusted. [`Level::Exact`]: no fault, only worth knowing.
    pub level: Level,
    /// The track. `None` if the finding is about the whole file, or in a clip, which has no tracks.
    pub track: Option<TrackPlace>,
    pub(crate) places: Vec<Place>,
    /// What the reader did.
    pub done: Done,
    /// What else the reader could have done. `None` if it had no choice.
    pub also: Option<Done>,
    /// Whether it counts as damage. In a track, or in a clip, everything else is then at least [`Level::Uncertain`] too, its
    /// times included. If the finding is about a whole `.mid`, its [`Self::kind`] says what is affected.
    pub damage: bool,
    /// Whether you accepted it beforehand, with [`ReadOptions::accept`](crate::read::ReadOptions::accept).
    pub expected: bool,
}

impl Finding {
    /// Every place where it was found, in the order in which they were found. Never empty.
    #[must_use]
    pub fn places(&self) -> &[Place] {
        &self.places
    }

    /// A copy, with all places.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        let mut places = Vec::new();
        mem::reserve_exact(&mut places, self.places.len())?;
        for place in &self.places {
            mem::push(&mut places, place.copy())?;
        }
        Ok(Self { places, ..*self })
    }
}

/// Some bytes of the file in a row, and what they are. See [`Report::account`].
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Stretch {
    /// Which bytes of the file, counted from 0.
    pub bytes: Range<u32>,
    /// What they are.
    pub kind: StretchKind,
}

impl Stretch {
    /// As [`Place::copy`].
    const fn copy(&self) -> Self {
        Self {
            bytes: self.bytes.start..self.bytes.end,
            ..*self
        }
    }
}

impl Clone for Stretch {
    fn clone(&self) -> Self {
        self.copy()
    }
}

/// What some bytes of the file are. Every byte belongs to exactly one [`Stretch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StretchKind {
    /// The header of the file, or the name and length of a chunk (eight bytes). In a RIFF file also its first twelve bytes, the
    /// name and size of each block, and the 0 that fills up a block of odd length.
    Header,
    /// In a clip: the ticks per quarter note, Start of Clip or End of Clip, with the clockstamps (time packets) before it. Also
    /// clockstamps with nothing after them.
    Frame,
    /// This many events, one directly after the other.
    Events(u32),
    /// In a clip: further parts of a long message that are separated from its beginning by other packets.
    Parts,
    /// The content of a chunk or RIFF block that is no track. It is kept as it is.
    Chunk,
    /// Skipped, for example filling bytes or a second MIDI file after the first.
    Skipped,
    /// Could not be read.
    Lost,
    /// The `0D` bytes that were taken out: see [`FindingKind::LineEndsChanged`]. They are counted at the end of the account,
    /// not at the places where they were.
    RemovedLineEnds,
}

/// Everything that was found in a file: [`Self::faults`] is what is wrong, [`Self::account`] says what each byte is.
/// Does not implement `Clone` to stay OOM-safe; use [`Self::try_clone`].
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use midi_format::{read::{ReadOptions, read}, report::StretchKind};
///
/// let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
/// let report = read(bytes, &ReadOptions::new(1000))?.report;
///
/// // The file states no tempo. That is a finding, but no fault.
/// assert_eq!((report.findings().len(), report.faults().count()), (1, 0));
/// // What each byte of the file is: here a header of 14 bytes, that of the track, and 3 events.
/// for stretch in report.account() {
///     println!("{stretch}");
/// }
/// // The bytes that could not be read.
/// assert!(!report.account().iter().any(|stretch| stretch.kind == StretchKind::Lost));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    findings: Vec<Finding>,
    account: Vec<Stretch>,
}

/// A finding without its places, as the reader hands it to the report. The fields are those of [`Finding`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub kind: FindingKind,
    pub level: Level,
    pub track: Option<TrackPlace>,
    pub done: Done,
    pub also: Option<Done>,
    pub damage: bool,
    pub expected: bool,
}

impl Report {
    /// All findings, also those that are no faults. For what is wrong see [`Self::faults`].
    ///
    /// The order: first those about the whole file, then track by track. Two exceptions come last: different tempos or time
    /// signatures at the same tick, and in a `.rmi` the bytes after the last block.
    #[must_use]
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    /// What is wrong: the findings above [`Level::Exact`], in the order of [`Self::findings`].
    ///
    /// It includes the mistakes that you accepted beforehand; those have [`Finding::expected`] set.
    pub fn faults(&self) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(|finding| finding.level > Level::Exact)
    }

    /// All findings except the mistakes that you accepted beforehand. It includes those that are no faults.
    pub fn unexpected(&self) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(|finding| !finding.expected)
    }

    /// The worst level of all findings. [`Level::Exact`] if there are none.
    #[must_use]
    pub fn worst(&self) -> Level {
        self.findings
            .iter()
            .map(|finding| finding.level)
            .max()
            .unwrap_or_default()
    }

    /// Whether no finding is worse than `level`. With [`Level::Repaired`]: whether nothing is uncertain or lost.
    #[must_use]
    pub fn accepts(&self, level: Level) -> bool {
        self.worst() <= level
    }

    /// What each byte of the file is, for example header, events or lost. The stretches are in the order of the file, do not
    /// overlap, and together have its size.
    #[must_use]
    pub fn account(&self) -> &[Stretch] {
        &self.account
    }

    /// A copy.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        let (mut findings, mut account) = (Vec::new(), Vec::new());
        mem::reserve_exact(&mut findings, self.findings.len())?;
        for finding in &self.findings {
            mem::push(&mut findings, finding.try_clone()?)?;
        }
        mem::reserve_exact(&mut account, self.account.len())?;
        for stretch in &self.account {
            mem::push(&mut account, stretch.copy())?;
        }
        Ok(Self { findings, account })
    }

    /// Adds a finding. One of the same kind, level and track gets one more place.
    ///
    /// This looks at all entries, which are few as long as the report is that of one track, or of the file without its
    /// tracks: one for each kind and level. The others come in by [`Self::append`].
    pub(crate) fn add(
        &mut self,
        limit: &Limit,
        found: Found,
        place: Place,
    ) -> Result<(), OutOfMemory> {
        let is_same = |one: &Finding| {
            one.kind == found.kind && one.level == found.level && one.track == found.track
        };
        if let Some(finding) = self.findings.iter_mut().find(|finding| is_same(finding)) {
            return limit.push_tight(&mut finding.places, place);
        }
        let mut places = Vec::new();
        limit.push_tight(&mut places, place)?;
        let size = mem::size(&places);
        self.add_whole(limit, found, places)
            .inspect_err(|_| limit.less(size))
    }

    /// Adds a finding of a kind that is not there yet, with all its places.
    pub(crate) fn add_whole(
        &mut self,
        limit: &Limit,
        found: Found,
        places: Vec<Place>,
    ) -> Result<(), OutOfMemory> {
        let Found {
            kind,
            level,
            track,
            done,
            also,
            damage,
            expected,
        } = found;
        limit.push_tight(
            &mut self.findings,
            Finding {
                kind,
                level,
                track,
                places,
                done,
                also,
                damage,
                expected,
            },
        )
    }

    /// Marks the times of all places as not certain.
    pub(crate) fn doubt_times(&mut self) {
        for place in self
            .findings
            .iter_mut()
            .flat_map(|finding| &mut finding.places)
        {
            if let Some(tick) = &mut place.tick {
                tick.certain = false;
            }
        }
    }

    /// Adds the findings of the tracks after those about the whole file.
    pub(crate) fn append(
        &mut self,
        limit: &Limit,
        findings: Vec<Vec<Finding>>,
    ) -> Result<(), OutOfMemory> {
        // All of them stand in memory, so their number fits.
        let more = findings
            .iter()
            .fold(0_usize, |more, list| more.saturating_add(list.len()));
        limit.reserve_exact(&mut self.findings, more)?;
        // All lists lie in memory together, so their combined byte size fits in `u64`.
        let given_back = findings.iter().fold(mem::size(&findings), |sum, list| {
            sum.saturating_add(mem::size(list))
        });
        for finding in findings.into_iter().flatten() {
            mem::push(&mut self.findings, finding)?;
        }
        limit.less(given_back);
        Ok(())
    }

    /// Its findings and its account.
    pub(crate) fn into_parts(self) -> (Vec<Finding>, Vec<Stretch>) {
        (self.findings, self.account)
    }

    /// Adds a stretch. Events that begin exactly where the last ended join it; every other gap or
    /// overlap stays visible, so that a test can find it.
    pub(crate) fn stretch(&mut self, limit: &Limit, stretch: Stretch) -> Result<(), OutOfMemory> {
        if let (Some(last), StretchKind::Events(more)) = (self.account.last_mut(), stretch.kind)
            && let StretchKind::Events(count) = last.kind
            && last.bytes.end == stretch.bytes.start
        {
            // Fewer than the file has bytes.
            last.kind = StretchKind::Events(count.saturating_add(more));
            last.bytes.end = stretch.bytes.end;
            return Ok(());
        }
        limit.push_tight(&mut self.account, stretch)
    }
}
