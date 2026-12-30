//! Change a whole file: cut, join, transpose, move in time, change the format, clean up.
//!
//! | You want to | Function |
//! |---|---|
//! | cut out a part | [`Smf::passage`] |
//! | put another file after this one | [`Smf::append`] |
//! | transpose | [`Smf::move_in_key`] |
//! | move everything earlier or later | [`Smf::move_in_time`] |
//! | put all tracks into one, or one track for each channel | [`Smf::to_format_0`], [`Smf::to_format_1`], [`Smf::split_by_channel`] |
//! | change the number of ticks in a quarter note | [`Smf::set_ticks_per_quarter`] |
//! | end the notes that have no end | [`Smf::end_open_notes`] |
//! | remove what has no effect | [`Smf::leave_out_loose_ends`], [`Smf::leave_out_repeats`], [`Smf::leave_out_empty_tracks`] |
//! | compare, copy | [`Smf::same_content`], [`Smf::try_clone`] |
//!
//! To add events or notes, see [`build`](super::build).
//!
//! **If an edit fails, the file is as it was before.** An edit works on files that are in order. While something in the file is
//! uncertain, or is after End of Track, it returns [`EditError::Unsettled`]; if events are not in order of time,
//! [`EditError::OutOfOrder`].
//!
//! **An edit returns a list of [`Change`]:** everything that it changed beyond what you asked for, or had to leave out. Every
//! edit can list an event for which a port or a channel prefix had to be written again so that it still applies
//! ([`ChangeKind::StateWritten`](super::write::ChangeKind::StateWritten)). An edit that would give a note another length without
//! your asking is refused, or lists the note.
//!
//! # Lyrics
//!
//! Two things make lyrics depend on each other, so that joining, cutting or moving could change what they say:
//!
//! - **Encoding.** A lyric can state the character encoding for all lyrics after it. If none does, the reader works out the
//!   likeliest one from all texts of the file. If lyrics would be read differently after an edit, the edit keeps them as
//!   characters ([`ChangeKind::KeptAsCharacters`](super::write::ChangeKind::KeptAsCharacters)), and [`Smf::write`] chooses the
//!   encoding. If it is not certain what they say, the edit is refused: [`EditError::CodeSetUnknown`],
//!   [`EditError::NotInEncoding`].
//! - **Brackets.** A ruby (`[...]`, small letters above the words, used in Japanese) and a detail of the song (`{#Title=...}`)
//!   can go on over several lyrics of a track. An edit that would cut one in two, or put another lyric into it, is refused:
//!   [`EditError::LyricsParted`].
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # use midi_format::read::{ReadOptions, read};
//! # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
//! # let mut smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
//! use midi_format::{names::key_of_note, smf::edit::EditError, value::Channel};
//!
//! // Three keys up, except the drums, which are on channel 10.
//! const DRUMS: Channel = Channel::from_number(10).unwrap();
//! for change in smf.move_in_key(None, 3, &[DRUMS])? {
//!     // Nothing here. With a key signature in the file: "track 0, event 0: the key signature was not changed, ...".
//!     println!("{change}");
//! }
//! assert_eq!(smf.music()?.first().and_then(|music| music.notes().all().first()?.key), key_of_note("D#4", 4));
//!
//! // So far no key goes: nothing is changed, and the error names the events.
//! assert!(matches!(smf.move_in_key(None, 100, &[DRUMS]), Err(EditError::DoNotFit(_))));
//! # Ok(())
//! # }
//! ```
//!
//! Transposing, cutting out bar 2, and reading bar/beat positions:
//!
//! ```
//! use midi_format::{
//!     ReadOptions,
//!     names::{Spelling, note_name},
//!     read,
//!     smf::edit::{AtEdge, Edges},
//!     value::Channel,
//! };
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     // 96 ticks per quarter note (384 ticks per 4/4 bar): C4 at bar 1 beat 1, E4 at bar 2 beat 1.
//!     let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x15\
//!         \0\x90\x3C\x40\x60\x80\x3C\x40\x82\x20\x90\x40\x40\x60\x80\x40\x40\0\xFF\x2F\0";
//!     let mut smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("not a .mid file")?;
//!
//!     // Transpose up 2 semitones, leaving drums on channel 10 untouched.
//!     const DRUMS: Channel = Channel::from_number(10).unwrap();
//!     let _ = smf.move_in_key(None, 2, &[DRUMS])?;
//!
//!     // Cut out bar 2 (ticks 384..768). In the resulting passage, bar counting restarts at bar 1.
//!     let cut = smf.passage(384, 768, Edges { start: AtEdge::Cut, end: AtEdge::Cut })?;
//!     let music = cut.smf.single_music()?;
//!     for note in music.notes().all() {
//!         let bar = music.bars().position(note.start.at).ok_or("no bar grid")?;
//!         let key = note.key.map_or("?".to_string(), |key| note_name(key, 4, Spelling::Sharps).to_string());
//!         println!("bar {}, beat {}: {key}", bar.bar, bar.beat);
//!     }
//!     Ok(())
//! }
//! ```

use alloc::vec::Vec;

use super::{
    Chunk, Event, Meta, Smf, Tempo, TextKind, Tick, TimeSignature, What,
    build::BuildError,
    pairs::Ends,
    remake::{NewTracks, set_marks, strays},
    texts::{HiddenLyrics, hangs_on_code_set, keep_lyrics},
    write::{At, Change, EventPlace, is_end},
};
use crate::{
    clip::ClipPlace,
    mem::{self, OutOfMemory},
    music::{self, texts::has_brackets},
    numbered::Numbering,
    report::Level,
    value::Channel,
    words::Many,
};

mod append;
mod clean;
mod format;
mod order;
mod passage;
mod transform;

pub(super) use passage::{NewMessage, Turn};

/// Why an edit was refused. The file is as it was before.
///
/// Lists of places are sorted; they count in the file that you edit, except where a variant says otherwise.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditError {
    /// Memory has run out.
    Memory,
    /// These events are uncertain, after End of Track / End of Clip, or (for [`Clip::end_open_notes`](crate::clip::Clip::end_open_notes))
    /// out of order. [`At::File`] means that its times in seconds are uncertain. Settle them with [`Smf::settle`] /
    /// [`Clip::settle`](crate::clip::Clip::settle), `take_in_after_end` / `leave_out_after_end`, or fix the event order.
    Unsettled(Vec<At>),
    /// [`Smf::append`]: these places in the file to be appended are uncertain, after End of Track, or not in order of time.
    /// [`At::File`] means that its times in seconds are uncertain.
    NextUnsettled(Vec<At>),
    /// These events come after one with a later time, or after an End of Track inside the list of events. Reading never causes
    /// the second. If the times are right, sort [`Track::events`](super::Track::events) by [`Event::tick`].
    OutOfOrder(Vec<EventPlace>),
    /// The edit is not possible with this format, or the two files have different ones. See [`Smf::to_format_0`] and
    /// [`Smf::to_format_1`].
    WrongFormat,
    /// The edit is not possible with this division: it is impossible, or one of the two counts ticks in a quarter note and the
    /// other in a frame.
    WrongDivision,
    /// There is no track with this number.
    NoSuchTrack,
    /// There would be more than 65,535 tracks.
    TooManyTracks,
    /// [`Smf::passage`]: the end is not after the start.
    WrongRange,
    /// A time would be above [`Tick::MAX`].
    TimeTooLarge,
    /// With the new number of ticks in a quarter note these events would not be exactly at their time. Allow rounding with
    /// [`Inexact::Round`], or choose another number. For [`Smf::append`] the places are in the file to be appended.
    NotExact(Vec<EventPlace>),
    /// These notes would start before tick 0, or these events would get a key outside 0 to 127. Move by less, or move the tracks
    /// one by one.
    DoNotFit(Vec<EventPlace>),
    /// These notes have no end. Set one with [`Smf::end_open_notes`] or [`Smf::end_notes`].
    OpenNotes(Vec<EventPlace>),
    /// The tracks with these numbers play on another port or device than the others, or on several. In one track they could not
    /// be told apart.
    SeveralPorts(Vec<usize>),
    /// These events would come between the parts of a System Exclusive message of another track. For [`Smf::end_open_notes`]:
    /// these notes would end between the parts of one in their own track.
    SysExParted(Vec<EventPlace>),
    /// These notes would end at another time, or no longer end. That happens to a note whose end is in another track, that is
    /// ended by a message for the whole channel, or that overlaps another one of the same key. Give them ends of their own with
    /// [`Smf::end_notes`], then try again.
    NotesWouldChange(Vec<EventPlace>),
    /// [`Smf::append`]: the same for notes of the file to be appended. The places are in that file.
    NextNotesWouldChange(Vec<EventPlace>),
    /// [`Smf::append`]: these events are at the tick where the next file starts, and would be played too late, after events of
    /// the next file. Let this file end one tick later with [`Adding::end_at`](super::build::Adding::end_at), then try again.
    OrderWouldChange(Vec<EventPlace>),
    /// These texts contain bytes that are no character in the encoding, or these lyrics would begin with a mark that states one,
    /// such as `{@LATIN}`. For [`Smf::append`] the places are in the file to be appended.
    NotInEncoding(Vec<At>),
    /// These lyrics would be read in another encoding than before, and it is not certain what they say: their encoding was only
    /// guessed (state it with [`Smf::confirm_encoding`]), or no document defines it. For [`Smf::append`] the places are in the
    /// file to be appended.
    CodeSetUnknown(Vec<At>),
    /// [`Smf::append`]: these lyrics of this file do not state their encoding, and together with the texts of the next file they
    /// would be read in another one. State it with [`Smf::confirm_encoding`], then try again.
    LyricsWouldChange(Vec<At>),
    /// The marks in these lyrics would mean something else, because a bracket that goes on over several lyrics would be cut in
    /// two, or would take in a lyric of another track or file: see [lyrics](crate::smf::edit#lyrics). This includes a bracket
    /// that is never closed, or closed only by a statement of an encoding that has to go. Close the bracket in the lyric where it
    /// opens.
    LyricsParted(Vec<EventPlace>),
    /// [`Smf::append`]: the same for lyrics of the file to be appended. The places are in that file.
    NextLyricsParted(Vec<EventPlace>),
}

/// How many things prevent an edit, and where the first of them is.
struct Listed<'a, T>(&'a [T], &'a str);

impl<T: core::fmt::Display> core::fmt::Display for Listed<'_, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", Many(self.0.len(), self.1))?;
        match self.0 {
            [] => Ok(()),
            [only] => write!(f, " ({only})"),
            [first, ..] => write!(f, ", the first at {first}"),
        }
    }
}

impl core::fmt::Display for EditError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Memory => f.write_str("out of memory"),
            Self::Unsettled(places) => {
                write!(
                    f,
                    "unsettled or out-of-order content (settle, handle after-end events, or fix order): {}",
                    Listed(places, "event")
                )
            }
            Self::NextUnsettled(places) => write!(
                f,
                "appended file is not settled or is out of order: {}",
                Listed(places, "event")
            ),
            Self::OutOfOrder(places) => {
                write!(f, "events are out of order: {}", Listed(places, "event"))
            }
            Self::WrongFormat => f.write_str("not supported for this MIDI format"),
            Self::WrongDivision => f.write_str("not supported for this tick division"),
            Self::NoSuchTrack => f.write_str("no track with this index"),
            Self::TooManyTracks => f.write_str("a file may have at most 65,535 tracks"),
            Self::WrongRange => f.write_str("passage end must be after start"),
            Self::TimeTooLarge => f.write_str("tick exceeds Tick::MAX"),
            Self::NotExact(places) => write!(
                f,
                "timing would require rounding: {}",
                Listed(places, "event")
            ),
            Self::DoNotFit(places) => {
                write!(
                    f,
                    "events would move out of range (tick < 0 or key outside 0..=127): {}",
                    Listed(places, "event")
                )
            }
            Self::OpenNotes(places) => write!(
                f,
                "notes have no end (call end_open_notes() or end_notes()): {}",
                Listed(places, "note")
            ),
            Self::SeveralPorts(tracks) => write!(
                f,
                "tracks use multiple ports and cannot be merged: {}",
                Many(tracks.len(), "track")
            ),
            Self::SysExParted(places) => {
                write!(
                    f,
                    "would interrupt a multi-part System Exclusive message: {}",
                    Listed(places, "event")
                )
            }
            Self::NotesWouldChange(places) => {
                write!(f, "notes would change end time: {}", Listed(places, "note"))
            }
            Self::NextNotesWouldChange(places) => write!(
                f,
                "notes in the appended file would change end time: {}",
                Listed(places, "note")
            ),
            Self::OrderWouldChange(places) => {
                write!(
                    f,
                    "events at the boundary tick would be reordered after the appended file: {}",
                    Listed(places, "event")
                )
            }
            Self::CodeSetUnknown(places) => {
                write!(
                    f,
                    "lyrics have an unknown or guessed encoding (call confirm_encoding()): {}",
                    Listed(places, "lyric")
                )
            }
            Self::LyricsWouldChange(places) => {
                write!(
                    f,
                    "undeclared lyrics would be decoded differently when appended to the next file: {}",
                    Listed(places, "lyric")
                )
            }
            Self::LyricsParted(places) => write!(
                f,
                "RP-026 lyric brackets would be split or altered: {}",
                Listed(places, "lyric")
            ),
            Self::NextLyricsParted(places) => {
                write!(
                    f,
                    "RP-026 lyric brackets in the appended file would be split or altered: {}",
                    Listed(places, "lyric")
                )
            }
            Self::NotInEncoding(places) => {
                write!(
                    f,
                    "texts have invalid bytes, or lyrics would begin with a code-set mark: {}",
                    Listed(places, "text")
                )
            }
        }
    }
}

impl core::error::Error for EditError {}

impl From<OutOfMemory> for EditError {
    fn from(_: OutOfMemory) -> Self {
        Self::Memory
    }
}

/// The first difference between two files or two clips: see [`Smf::same_content`] and
/// [`Clip::same_content`](crate::clip::Clip::same_content). Numbers count from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Difference {
    /// The format.
    Format,
    /// The division.
    Division,
    /// The extra bytes of the header.
    HeaderSurplus,
    /// An event. If only one of the two files has an event at this place, the track of the other ends before it.
    Event(EventPlace),
    /// The same for the events after End of Track.
    AfterEnd(EventPlace),
    /// Only one of the two files has a track with this number.
    Track(usize),
    /// A chunk, or its position among the tracks.
    Chunk(usize),
    /// Only one of the two is a `.rmi` file.
    Riff,
    /// A block of the `.rmi` file.
    RiffBlock(usize),
    /// No difference: memory ran out while the lyrics were compared, so the result is not known.
    Memory,
    /// A place in a clip. If only one of the two clips has an event there, the other ends before it.
    Clip(ClipPlace),
}

impl core::error::Error for Difference {}

/// What to do with times that are no whole number of ticks in the new division.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Inexact {
    /// Refuse the edit and name all of them: [`EditError::NotExact`].
    Refuse,
    /// Round them to the nearest tick, and halves up. Each is in the list as [`ChangeKind::Rounded`](super::write::ChangeKind::Rounded).
    Round,
}

/// What to do with a note that sounds across an edge of a passage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AtEdge {
    /// Keep the part that is inside the passage.
    Cut,
    /// Leave out the whole note.
    LeaveOut,
}

/// What to do with notes at the two edges of a passage. A note that sounds across both is kept only if both say [`AtEdge::Cut`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Edges {
    /// For notes that start before the passage.
    pub start: AtEdge,
    /// For notes that end after it.
    pub end: AtEdge,
}

/// The result of [`Smf::passage`].
#[derive(Debug, PartialEq, Eq)]
#[must_use = "returns a new Smf for the passage; the original file is unchanged"]
#[non_exhaustive]
pub struct Passage {
    /// The new file. Its tick 0 is the start of the passage.
    pub smf: Smf,
    /// What was cut, left out or added at the edges. The places are in the original file, the ticks count from the start of the
    /// passage.
    pub changes: Vec<Change>,
}

/// When a note that has no end is to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OpenEnd {
    /// At the end of its track (or clip).
    AtEndOfTrack,
    /// When the same key is struck again on the same channel (in the same track for `.mid`, or same group for `.midi2`);
    /// otherwise at the end of the track (or clip).
    AtNextStart,
    /// This many ticks after its start.
    After(u64),
}

/// Whether a channel prefix applies to this event. It does not apply to a copyright, which is always at the start of the file,
/// nor to a device name, which is for the whole track.
pub(super) const fn heeds_prefix(what: &What) -> bool {
    match what {
        What::Text(kind, _) => !matches!(kind, TextKind::Copyright | TextKind::Device),
        What::NewLyric(_) | What::Sequencer(_) | What::UnknownMeta(..) | What::SysEx(_) => true,
        _ => is_key_signature(what),
    }
}

pub(super) const fn prefix_of(what: &What) -> Option<Channel> {
    match what.meta() {
        Some(Meta::ChannelPrefix(channel)) => Some(channel),
        _ => None,
    }
}

const fn tempo_of(what: &What) -> Option<Tempo> {
    match what.meta() {
        Some(Meta::Tempo(tempo)) => Some(tempo),
        _ => None,
    }
}

const fn meter_of(what: &What) -> Option<TimeSignature> {
    match what.meta() {
        Some(Meta::TimeSignature(meter)) => Some(meter),
        _ => None,
    }
}

const fn is_key_signature(what: &What) -> bool {
    matches!(what.meta(), Some(Meta::KeySignature(_)))
}

fn new_event(tick: u64, what: What) -> Result<Event, EditError> {
    Event::new(
        Tick {
            at: tick,
            certain: true,
        },
        0..0,
        Level::Exact,
        what,
    )
    .ok_or(EditError::TimeTooLarge)
}

/// A copy of an event at another time.
fn copy_at(event: &Event, tick: u64) -> Result<Event, EditError> {
    if tick > Tick::MAX {
        return Err(EditError::TimeTooLarge);
    }
    let mut copy = event.try_clone()?;
    set_marks(
        &mut copy,
        Tick {
            at: tick,
            certain: event.tick().certain,
        },
        event.level(),
    );
    Ok(copy)
}

/// Why a track cannot be written anew: apart from memory, only the time of its end can be wrong.
fn not_remade(error: BuildError) -> EditError {
    if error == BuildError::Memory {
        EditError::Memory
    } else {
        EditError::TimeTooLarge
    }
}

/// The time of the last event.
fn end_of(events: &[Event]) -> u64 {
    events.last().map_or(0, |last| last.tick().at)
}

fn copy_chunks(chunks: &[Chunk]) -> Result<Vec<Chunk>, OutOfMemory> {
    let mut copies = Vec::new();
    mem::reserve_exact(&mut copies, chunks.len())?;
    for chunk in chunks {
        mem::push(&mut copies, chunk.try_clone()?)?;
    }
    Ok(copies)
}

/// The place of the first two that differ, or where the shorter list ends. `same` also gets the place.
fn first_difference<T>(
    one: &[T],
    other: &[T],
    same: impl Fn(usize, &T, &T) -> bool,
) -> Option<usize> {
    let mut pairs = one.iter().zip(other).numbered();
    let differs =
        pairs.find_map(|(place, (one, other))| (!same(place, one, other)).then_some(place));
    differs.or_else(|| (one.len() != other.len()).then(|| one.len().min(other.len())))
}

impl Smf {
    /// A copy of everything, including the levels and the places in the file.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        let mut tracks = Vec::new();
        mem::reserve_exact(&mut tracks, self.tracks.len())?;
        for track in &self.tracks {
            mem::push(&mut tracks, track.try_clone()?)?;
        }
        Ok(Self {
            format: self.format,
            division: self.division,
            tracks,
            chunks: copy_chunks(&self.chunks)?,
            header_surplus: mem::copy(&self.header_surplus)?,
            riff: self.riff.as_deref().map(copy_chunks).transpose()?,
            timing_certain: self.timing_certain,
        })
    }

    /// Compares the content of two files. `Ok` if it is the same, otherwise the first difference.
    ///
    /// The levels, certainty flags, and the places of events in the file are ignored. The two ways to end a note, Note Off and
    /// Note On with velocity 0, count as different.
    ///
    /// A lyric that was added as characters equals one that was read as bytes if the bytes alone show the same characters: in
    /// UTF-16 with a byte order mark, or in ASCII if no earlier lyric states UTF-16 or an undefined encoding.
    pub fn same_content(&self, other: &Self) -> Result<(), Difference> {
        if self.format != other.format {
            return Err(Difference::Format);
        }
        if self.division != other.division {
            return Err(Difference::Division);
        }
        if self.header_surplus != other.header_surplus {
            return Err(Difference::HeaderSurplus);
        }
        let hidden = HiddenLyrics::new(self, other).map_err(|_| Difference::Memory)?;
        for (track, (one, two)) in self.tracks.iter().zip(&other.tracks).numbered() {
            let same = |before: usize| {
                let hidden = &hidden;
                move |event: usize, one: &Event, two: &Event| {
                    // Both count events in memory.
                    let place = EventPlace {
                        track,
                        event: before.saturating_add(event),
                    };
                    one.same_content(two) && !hidden.differ(place, &one.what, &two.what)
                }
            };
            if let Some(event) = first_difference(&one.events, &two.events, same(0)) {
                return Err(Difference::Event(EventPlace { track, event }));
            }
            if let Some(event) =
                first_difference(&one.after_end, &two.after_end, same(one.events.len()))
            {
                return Err(Difference::AfterEnd(EventPlace { track, event }));
            }
        }
        if self.tracks.len() != other.tracks.len() {
            return Err(Difference::Track(self.tracks.len().min(other.tracks.len())));
        }
        if let Some(chunk) = first_difference(&self.chunks, &other.chunks, |_, one, two| one == two)
        {
            return Err(Difference::Chunk(chunk));
        }
        match (&self.riff, &other.riff) {
            (None, None) => Ok(()),
            (Some(one), Some(two)) => first_difference(one, two, |_, one, two| one == two)
                .map_or(Ok(()), |block| Err(Difference::RiffBlock(block))),
            _ => Err(Difference::Riff),
        }
    }

    /// The places that are uncertain or after End of Track, track by track, and those that are out of order.
    fn unready(&self) -> Result<(Vec<At>, Vec<EventPlace>), OutOfMemory> {
        let (mut unsettled, mut unordered) = (Vec::new(), Vec::new());
        if !self.timing_certain {
            mem::push(&mut unsettled, At::File)?;
        }
        for (track, content) in self.tracks.iter().numbered() {
            let (mut latest, mut ended, mut has_uncertain) = (0, false, false);
            for (event, content) in content.events.iter().numbered() {
                let place = EventPlace { track, event };
                let tick = content.tick();
                if !tick.certain || content.level() > Level::Repaired {
                    has_uncertain = true;
                    mem::push(&mut unsettled, At::Event(place))?;
                }
                if tick.at < latest || ended {
                    mem::push(&mut unordered, place)?;
                }
                latest = latest.max(tick.at);
                ended |= is_end(&content.what);
            }
            if content.found > Level::Repaired && !has_uncertain {
                mem::push(&mut unsettled, At::Track(track))?;
            }
            for event in 0..content.after_end.len() {
                mem::push(&mut unsettled, At::AfterEnd(EventPlace { track, event }))?;
            }
        }
        Ok((unsettled, unordered))
    }

    /// Refuses a file in which something is uncertain or out of order: no edit guesses what the reader could not tell.
    fn ready(&self) -> Result<(), EditError> {
        let (mut unsettled, unordered) = self.unready()?;
        if !unsettled.is_empty() {
            mem::sort_by_key(&mut unsettled, |at| *at)?;
            return Err(EditError::Unsettled(unsettled));
        }
        if !unordered.is_empty() {
            return Err(EditError::OutOfOrder(unordered));
        }
        Ok(())
    }

    /// Makes an edit so that each lyric still says the same, see [`keep_lyrics`].
    pub(super) fn edit_with_lyrics(
        &mut self,
        edit: impl Fn(&mut Self) -> Result<Vec<Change>, EditError>,
    ) -> Result<Vec<Change>, EditError> {
        if !hangs_on_code_set(self) {
            return edit(self);
        }
        let on_copy = |smf: &Self| {
            let mut copy = smf.try_clone()?;
            let changes = edit(&mut copy)?;
            Ok((copy, changes))
        };
        let (made, changes) = keep_lyrics(&[self], self, |_| true, on_copy)?;
        *self = made;
        Ok(changes)
    }

    /// Whether a mark in a lyric may go on over several lyrics.
    fn has_brackets(&self) -> bool {
        self.tracks.iter().any(|track| has_brackets(&track.events))
    }

    /// Refuses tracks in which a note of this file would end at another time than `wanted` says.
    fn notes_stay(&self, new: &NewTracks, wanted: &Ends) -> Result<(), EditError> {
        let strays = strays(self, new, wanted)?;
        if strays.is_empty() {
            Ok(())
        } else {
            Err(EditError::NotesWouldChange(strays))
        }
    }
}

/// Whether it is a text whose order among the others matters: all but the copyright and the device name.
const fn is_text(what: &What) -> bool {
    matches!(what, What::Text(..) | What::NewLyric(_)) && heeds_prefix(what)
}

/// A tempo, a time signature or a key signature.
const fn is_beat(what: &What) -> bool {
    tempo_of(what).is_some() || meter_of(what).is_some() || is_key_signature(what)
}

/// Refuses an edit that would change these lyrics.
pub(super) fn lyrics_stay(parted: &[music::Spot]) -> Result<(), EditError> {
    let mut places = Vec::new();
    for spot in parted {
        mem::push(
            &mut places,
            EventPlace {
                track: spot.track,
                event: spot.event,
            },
        )?;
    }
    if places.is_empty() {
        Ok(())
    } else {
        Err(EditError::LyricsParted(places))
    }
}
