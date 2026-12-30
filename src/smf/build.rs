//! Create a file, add notes and other events to one, and decide what the reader left uncertain.
//!
//! [`Smf::new`] creates an empty file, [`Smf::add_track`] adds a track. [`Smf::at_track`] gives you an [`Adding`], whose
//! functions add notes, tempos, lyrics and so on in any order; [`Adding::done`] puts them into the track. What the format cannot
//! hold is refused at once, not only when the file is written.
//!
//! ```
//! use std::num::NonZeroU16;
//!
//! use midi_format::{
//!     names::key_of_note,
//!     smf::{Division, Format, Smf, build::NewNote, write::WriteOptions},
//!     value::{Channel, U7},
//! };
//!
//! // Values are checked at compile time: a velocity of 200 (the maximum is 127) would not compile.
//! /// Ticks in a quarter note: the unit of all times below.
//! const TICKS: NonZeroU16 = NonZeroU16::new(480).unwrap();
//! const CHANNEL: Channel = Channel::from_number(1).unwrap();
//! const VELOCITY: U7 = U7::new(80).unwrap();
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let mut smf = Smf::new(Format::Single, Division::Quarter(TICKS))?;
//!     let track = smf.add_track()?;
//!
//!     let mut adding = smf.at_track(track)?;
//!     adding.name("Three notes")?;
//!     // From tick 0 on: 90 quarter notes a minute.
//!     adding.tempo_bpm(0, 90)?;
//!     for (start, name) in [(0, "C4"), (480, "E4"), (960, "G4")] {
//!         adding.note(&NewNote {
//!             start,
//!             length: 480,
//!             channel: CHANNEL,
//!             key: key_of_note(name, 4).ok_or("no such note")?,
//!             velocity: VELOCITY,
//!             release: None,
//!         })?;
//!     }
//!     // This puts everything into the track. If something already there had to be changed, the list says what.
//!     let changes = adding.done()?;
//!     let written = smf.write(&WriteOptions::default())?;
//!     // Writing gives such a list too. Both are empty here.
//!     for change in changes.iter().chain(&written.changes) {
//!         println!("{change}");
//!     }
//!     println!("{} bytes", written.bytes.len());
//!     // std::fs::write("three-notes.mid", &written.bytes)?;
//!     Ok(())
//! }
//! ```
//!
//! # Settle what reading left uncertain
//!
//! [`Smf::write`] refuses uncertain, damaged, or invalid content and lists every offending place. When repairing a file before
//! editing or writing, run these steps in order (`end_open_notes` requires the file to be settled and in order first):
//!
//! | Order | Refused by `write` | What to call |
//! |---|---|---|
//! | 1 | Events after `End of Track` | [`Smf::take_in_after_end`] (keep) or [`Smf::leave_out_after_end`] (drop) |
//! | 2 | Damaged events (`What::Damaged`) | [`Smf::leave_out_damaged`] (drop) or [`Smf::replace`] (fix) |
//! | 3 | Uncertain events and times | [`Smf::settle`] (accept as read) |
//! | 4 | Misplaced, too-long, or impossible events | [`Smf::leave_out_unwritable`] (drop) |
//! | 5 | Open notes / guessed lyrics | [`Smf::end_notes`] or [`Smf::end_open_notes`] / [`Smf::confirm_encoding`] |
//!
//! ```
//! use midi_format::{
//!     ReadOptions, read,
//!     smf::{edit::OpenEnd, write::WriteOptions},
//! };
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     // Missing End of Track and an unclosed note (Note On with no Note Off).
//!     let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x04\0\x90\x3C\x40";
//!     let mut smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("not a .mid file")?;
//!
//!     let _ = smf.take_in_after_end()?;
//!     let _ = smf.leave_out_damaged()?;
//!     let _ = smf.settle();
//!     let _ = smf.leave_out_unwritable()?;
//!     let _ = smf.end_open_notes(OpenEnd::AtEndOfTrack)?;
//!
//!     let written = smf.write(&WriteOptions::default())?;
//!     assert!(!written.bytes.is_empty());
//!     Ok(())
//! }
//! ```

use alloc::vec::Vec;
use core::num::{NonZeroU8, NonZeroU32};

use super::{
    Division, Event, Format, KeySignature, Meta, Smf, Tempo, TextKind, Tick, TimeSignature, Track,
    What,
    pairs::{self, Ends, port_of},
    remake::{NewTrack, NoteStart, Pending, Rank, Source, end_event, notes_now, put},
    write::{self, Change, EventPlace, MOST_TRACKS, Opening, Rounding, Why, is_end},
};
use crate::{
    mem::{self, OutOfMemory},
    message::{ChannelKind, ChannelMessage},
    text::{LyricError, LyricPart, as_events, in_utf8},
    value::{Channel, U7, U14},
};

/// Why something cannot be set, added or ended. Nothing was changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BuildError {
    /// Memory has run out.
    Memory,
    /// [`Format::Other`]: no document defines this format.
    FormatUnknown,
    /// [`Division::Unknown`], or more than 32,767 ticks in a quarter note.
    DivisionUnknown,
    /// A file of format 0 has only one track. For more, create it with [`Format::Together`] or call [`Smf::to_format_1`].
    OneTrackOnly,
    /// A file has at most 65,535 tracks.
    TooManyTracks,
    /// There is no track with this number.
    NoSuchTrack,
    /// There is no event at this place.
    NoSuchEvent,
    /// The time is above [`Tick::MAX`].
    TimeTooLarge,
    /// [`Adding::end_at`] was given a time before the last event of the track.
    EndBeforeLastEvent,
    /// End of Track cannot be added or replaced as an event. Use [`Adding::end_at`].
    EndOfTrack,
    /// Allowed only in the first track, number 0: a copyright, and in formats 0 and 1 a tempo, a time signature, a sequence
    /// number and an SMPTE offset.
    FirstTrackOnly,
    /// Allowed only at tick 0, before the first message of the track: a name, a copyright, a device name, a sequence number, an
    /// SMPTE offset.
    StartOnly,
    /// [`Meta::PatchType`] is meant only for MIDI data inside an XMF file.
    XmfOnly,
    /// [`What::MetaLonger`]: only the standard may add bytes to a meta event that it defines.
    Surplus,
    /// The format cannot hold this value, for example a note with velocity 0 or a key signature with 8 sharps.
    Impossible,
    /// More than 268,435,455 bytes, the most that an event can have.
    TooLong,
    /// A copyright may contain only ASCII.
    CopyrightNotAscii,
    /// A lyric cannot hold this, for example a line end inside a ruby: see [`LyricError::NoMark`].
    NoMark,
    /// The event at this place does not start a note.
    NoNote,
    /// The note would end before it begins.
    EndBeforeStart,
    /// The note already has an end in its track, or was named twice in one call.
    EndedAlready,
    /// The track already has a device name, and may have only one.
    DeviceNamedAlready,
    /// Two notes of the same key and channel would overlap, and one would get the wrong length: a file only says "this key ends",
    /// so the note that started first always gets the first end. Choose other times or another channel.
    NotesWouldChange,
    /// A channel message would come between the parts of a System Exclusive message, where the standard allows none.
    SysExParted,
    /// Only for clips: the time is on the wrong side of Start of Clip. Settings that apply before the music are added with
    /// [`Clip::add_before`](crate::clip::Clip::add_before), the music with [`Clip::add_after`](crate::clip::Clip::add_after);
    /// [`Clip::set_start`](crate::clip::Clip::set_start) moves the start.
    WrongSideOfStart,
}

impl core::fmt::Display for BuildError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Memory => "out of memory",
            Self::FormatUnknown => "format is not defined by the MIDI specification",
            Self::DivisionUnknown => "invalid tick division",
            Self::OneTrackOnly => "format 0 allows only one track",
            Self::TooManyTracks => "a file may have at most 65,535 tracks",
            Self::NoSuchTrack => "no track with this index",
            Self::NoSuchEvent => "no event at this index",
            Self::TimeTooLarge => "tick exceeds Tick::MAX",
            Self::EndBeforeLastEvent => "end is earlier than the last event",
            Self::EndOfTrack => {
                "End of Track cannot be added or replaced as an event (use Adding::end_at)"
            }
            Self::FirstTrackOnly => "only allowed in track 0",
            Self::StartOnly => "only allowed at tick 0 before the first sent event",
            Self::XmfOnly => "Meta::PatchType is only valid in XMF files",
            Self::Surplus => "extra bytes cannot be added to a defined meta event",
            Self::Impossible => "value cannot be stored in this format",
            Self::TooLong => "event payload exceeds the format length limit",
            Self::CopyrightNotAscii => "copyright must contain only ASCII characters",
            Self::NoMark => "cannot be represented in RP-026 lyric markup",
            Self::NoNote => "event does not start a note",
            Self::EndBeforeStart => "note end is earlier than its start",
            Self::EndedAlready => "note already has an end",
            Self::DeviceNamedAlready => "track already has a device name",
            Self::NotesWouldChange => {
                "overlapping notes on the same key and channel would swap ends"
            }
            Self::SysExParted => {
                "channel event would interrupt a multi-part System Exclusive message"
            }
            Self::WrongSideOfStart => "tick is on the wrong side of Start of Clip",
        })
    }
}

impl core::error::Error for BuildError {}

impl From<OutOfMemory> for BuildError {
    fn from(_: OutOfMemory) -> Self {
        Self::Memory
    }
}

impl From<LyricError> for BuildError {
    fn from(error: LyricError) -> Self {
        match error {
            LyricError::Memory => Self::Memory,
            _ => Self::NoMark,
        }
    }
}

impl From<Why> for BuildError {
    fn from(why: Why) -> Self {
        match why {
            Why::TooLong => Self::TooLong,
            _ => Self::Impossible,
        }
    }
}

/// A note to be added with [`Adding::note`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NewNote {
    /// When it begins, in ticks from the start of the track.
    pub start: u64,
    /// How long it lasts, in ticks. A quarter note has as many ticks as the [`Division`] of the file says.
    pub length: u64,
    /// Its channel.
    pub channel: Channel,
    /// Its key, 0 to 127; 60 is middle C. [`key_of_note`](crate::names::key_of_note) gives the key for a name such as "C4".
    pub key: U7,
    /// How hard it is struck, 1 to 127. 0 is refused, since in a file it means the end of a note.
    pub velocity: U7,
    /// How fast the key is released, or `None` if you do not know. With a value the note ends with a Note Off, with `None` with a
    /// Note On of velocity 0, which means the same.
    pub release: Option<U7>,
}

/// The end for a note that has none: see [`Smf::end_notes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NewEnd {
    /// The place of the event that starts the note.
    pub start: EventPlace,
    /// When the note is to end, in ticks from the start of the track.
    pub tick: u64,
    /// How fast the key is released, or `None` if you do not know: as in [`NewNote::release`].
    pub release: Option<U7>,
}

/// The number of a parameter: a setting of a channel that has no controller of its own, such as the range of the pitch bend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParameterNumber {
    /// A parameter that the standard defines (RPN). It is chosen with controllers 101 and 100.
    Registered(U14),
    /// A parameter that the manufacturer of the device defines (NRPN). It is chosen with controllers 99 and 98.
    NonRegistered(U14),
}

/// A new value for a parameter. The value that a parameter has at some time in a file is a
/// [`ParameterValue`](crate::music::ParameterValue).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NewParameterValue {
    /// Only the high 7 bits: controller 6.
    High(U7),
    /// All 14 bits: controllers 6 and 38.
    Whole(U14),
}

/// A rounded value, and how far it is from the exact one.
#[derive(Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rounded<T> {
    /// The rounded value.
    pub value: T,
    /// The difference from the exact value.
    pub rounding: Rounding,
}

impl<T: Copy> Clone for Rounded<T> {
    fn clone(&self) -> Self {
        *self
    }
}

/// A controller message, as one of several.
const fn control(channel: Channel, controller: u8, value: U7) -> Option<ChannelMessage> {
    Some(ChannelMessage {
        channel,
        kind: ChannelKind::Control {
            controller: U7::low_bits(controller),
            value,
        },
    })
}

/// The messages that change the program (sound) of a channel, in the order to send them: controllers 0 and 32 for the bank, a
/// group of 128 programs, if you give one, then the program change. Unused places are `None`. For a file use [`Adding::program`].
#[must_use]
pub const fn program_messages(
    channel: Channel,
    bank: Option<U14>,
    program: U7,
) -> [Option<ChannelMessage>; 3] {
    let change = Some(ChannelMessage {
        channel,
        kind: ChannelKind::Program { program },
    });
    match bank {
        Some(bank) => [
            control(channel, 0, bank.high()),
            control(channel, 32, bank.low()),
            change,
        ],
        None => [change, None, None],
    }
}

/// The messages that set a parameter, in the order to send them: its number, its value and, if `ended` is `true`, the null
/// number. After the null number, value controllers that are sent later cannot change this parameter by mistake. Unused places
/// are `None`. For a file use [`Adding::parameter`].
#[must_use]
pub const fn parameter_messages(
    channel: Channel,
    number: ParameterNumber,
    value: NewParameterValue,
    ended: bool,
) -> [Option<ChannelMessage>; 6] {
    let [high, low] = match number {
        ParameterNumber::Registered(number) => [
            control(channel, 101, number.high()),
            control(channel, 100, number.low()),
        ],
        ParameterNumber::NonRegistered(number) => [
            control(channel, 99, number.high()),
            control(channel, 98, number.low()),
        ],
    };
    let [first, second] = match value {
        NewParameterValue::High(value) => [control(channel, 6, value), None],
        NewParameterValue::Whole(value) => [
            control(channel, 6, value.high()),
            control(channel, 38, value.low()),
        ],
    };
    let [null_high, null_low] = if ended {
        [
            control(channel, 101, U7::MAX),
            control(channel, 100, U7::MAX),
        ]
    } else {
        [None, None]
    };
    [high, low, first, second, null_high, null_low]
}

/// The message that ends a note.
pub(super) fn note_end(channel: Channel, key: U7, release: Option<U7>) -> What {
    let kind = match release {
        Some(velocity) => ChannelKind::NoteOff { key, velocity },
        None => ChannelKind::NoteOn {
            key,
            velocity: U7::MIN,
        },
    };
    What::Channel(ChannelMessage { channel, kind })
}

impl Tempo {
    /// The tempo for `quarters` quarter notes in `minutes` minutes: 120 in 1, or 1205 in 10 for 120.5 a minute.
    ///
    /// A file stores whole microseconds for a quarter note, so the result is rounded, by at most half a microsecond.
    /// [`Rounded::rounding`] states the difference, in parts of `quarters`. `None` if the format cannot hold so slow or so fast a
    /// tempo.
    #[must_use]
    pub fn from_beats(quarters: NonZeroU32, minutes: NonZeroU32) -> Option<Rounded<Self>> {
        let all = u64::from(minutes.get()).checked_mul(60_000_000)?;
        let (value, rounding) = divide_rounded(all.into(), quarters)?;
        let value = Self::new(u32::try_from(value).ok()?)?;
        Some(Rounded { value, rounding })
    }
}

/// `number / by`, to the nearest whole, halves up.
pub(crate) fn divide_rounded(number: u128, by: NonZeroU32) -> Option<(u64, Rounding)> {
    let parts = by.get();
    let wide = u128::from(parts);
    let below = number.checked_div(wide)?;
    let rest = i64::try_from(number.checked_rem(wide)?).ok()?;
    let (value, above) = if rest.checked_mul(2)? >= i64::from(parts) {
        (below.checked_add(1)?, i64::from(parts).checked_sub(rest)?)
    } else {
        (below, rest.checked_neg()?)
    };
    Some((u64::try_from(value).ok()?, Rounding { above, parts }))
}

impl Smf {
    /// Creates a file without tracks. Add some with [`Smf::add_track`].
    ///
    /// Refused are [`Format::Other`] ([`BuildError::FormatUnknown`]), and [`Division::Unknown`] and more than 32,767 ticks in a
    /// quarter note ([`BuildError::DivisionUnknown`]).
    pub const fn new(format: Format, division: Division) -> Result<Self, BuildError> {
        if matches!(format, Format::Other(_)) {
            return Err(BuildError::FormatUnknown);
        }
        if !write::division_is_possible(division) {
            return Err(BuildError::DivisionUnknown);
        }
        Ok(Self::empty(format, division))
    }

    /// The same for a format and a division that are known to be right.
    pub(super) const fn empty(format: Format, division: Division) -> Self {
        Self {
            format,
            division,
            tracks: Vec::new(),
            chunks: Vec::new(),
            header_surplus: Vec::new(),
            riff: None,
            timing_certain: true,
        }
    }

    /// Adds an empty track after the others, and returns its number, from 0. It ends at tick 0 until you add events.
    ///
    /// Refused in format 0 if there is a track already ([`BuildError::OneTrackOnly`]), and above 65,535 tracks.
    pub fn add_track(&mut self) -> Result<usize, BuildError> {
        let number = self.tracks.len();
        if self.format == Format::Single && number > 0 {
            return Err(BuildError::OneTrackOnly);
        }
        if number >= MOST_TRACKS {
            return Err(BuildError::TooManyTracks);
        }
        let mut track = Track::default();
        if let Some(end) = end_event(None, Some(0), 0)? {
            mem::push(&mut track.events, end)?;
        }
        mem::push(&mut self.tracks, track)?;
        Ok(number)
    }

    /// Starts adding events to the track with this number, from 0. Finish with [`Adding::done`].
    pub fn at_track(&mut self, track: usize) -> Result<Adding<'_>, BuildError> {
        if track >= self.tracks.len() {
            return Err(BuildError::NoSuchTrack);
        }
        Ok(Adding {
            smf: self,
            track,
            new: Pending::default(),
            end: None,
            has_device: None,
            notes: 0,
            has_own_notes: false,
        })
    }
}

/// Whether an event can be set at all, wherever it is.
pub(super) fn check_new(what: &What) -> Result<(), BuildError> {
    write::check(what)?;
    match what {
        What::MetaLonger(..) => Err(BuildError::Surplus),
        What::Meta(Meta::EndOfTrack) => Err(BuildError::EndOfTrack),
        What::Meta(Meta::PatchType(_)) => Err(BuildError::XmfOnly),
        What::Text(TextKind::Copyright, bytes) if !bytes.is_ascii() => {
            Err(BuildError::CopyrightNotAscii)
        }
        _ => Ok(()),
    }
}

/// Whether an event of this kind is allowed in this track and at this tick: tempos, time signatures and some of the events that
/// belong at the start only in the first track, and the latter only at tick 0. Returns which one it is, if it is one of the
/// latter.
pub(super) fn check_place(
    format: Format,
    track: usize,
    tick: u64,
    what: &What,
) -> Result<Option<Opening>, BuildError> {
    if matches!(what, What::Meta(Meta::Tempo(_) | Meta::TimeSignature(_)))
        && track > 0
        && format != Format::Patterns
    {
        return Err(BuildError::FirstTrackOnly);
    }
    let Some(opening) = Opening::of(what) else {
        return Ok(None);
    };
    if track > 0 && opening.in_first_track(format) {
        return Err(BuildError::FirstTrackOnly);
    }
    if tick > 0 {
        Err(BuildError::StartOnly)
    } else {
        Ok(Some(opening))
    }
}

/// Adds events to one track. You get it from [`Smf::at_track`]; call its functions in any order, then [`Adding::done`]. **Without
/// `done` nothing is added.**
///
/// All times are in ticks from the start of the track. If a function returns an error, only this call is lost, and you can go on.
///
/// **Order at the same tick:** a new event comes after those that are there, in the order of your calls. But what belongs at the
/// start of a track, such as its name, is put there, and the end of an earlier note (length > 0) comes before everything else at
/// its tick (a zero-length note ends after its start).
///
/// **Events that are in the track already** keep their port (for sent events: channel, System Exclusive, and escape), their
/// channel prefix, and the lengths of their notes. Only a port, a channel prefix, the start or end of a note, or a message that
/// ends all notes applies to what comes after it, if you add it as a single event.
///
/// **Add many events with one `Adding`.** `done` goes through the whole track, so a new `Adding` for each event takes a time that
/// grows with the square of their number. Only single events after the last one of the track are as fast one by one.
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # use midi_format::read::{ReadOptions, read};
/// # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
/// # let mut smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
/// use midi_format::smf::{TextKind, build::BuildError};
/// use std::num::NonZeroU8;
///
/// const THREE: NonZeroU8 = NonZeroU8::new(3).unwrap();
///
/// let mut adding = smf.at_track(0)?;
/// adding.tempo_bpm(0, 120)?;
/// adding.time_signature(0, THREE, 4, 24)?;
/// adding.text(96, TextKind::Marker, "here")?;
/// // What cannot be is refused at once, and the rest stays as it is.
/// assert_eq!(adding.key_signature(0, 8, false), Err(BuildError::Impossible));
/// let changes = adding.done()?;
/// assert!(changes.is_empty());
/// # Ok(())
/// # }
/// ```
#[must_use = "call Adding::done() to commit added events to the track"]
pub struct Adding<'a> {
    smf: &'a mut Smf,
    track: usize,
    new: Pending,
    end: Option<u64>,
    /// Whether the track names a device. `None` until it was looked up.
    has_device: Option<bool>,
    /// How many notes were added with `note`.
    notes: usize,
    /// Whether single events were added that begin or end notes.
    has_own_notes: bool,
}

impl core::fmt::Debug for Adding<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "Adding(track {}, {} pending)",
            self.track,
            self.new.len()
        )
    }
}

impl Adding<'_> {
    fn old(&self) -> &[Event] {
        self.smf
            .tracks
            .get(self.track)
            .map(|track| track.events.as_slice())
            .unwrap_or_default()
    }

    /// Adds any event. For notes, tempos, texts and so on the functions below are easier.
    ///
    /// Refused are values that the format cannot hold, and events at a place where it does not allow them:
    /// [`BuildError::FirstTrackOnly`] and [`BuildError::StartOnly`] say which. [`What::Damaged`] is [`BuildError::Impossible`].
    pub fn event(&mut self, tick: u64, what: What) -> Result<(), BuildError> {
        check_new(&what)?;
        if check_place(self.smf.format, self.track, tick, &what)? == Some(Opening::Device) {
            let is_device = |event: &Event| Opening::of(&event.what) == Some(Opening::Device);
            if self
                .has_device
                .unwrap_or_else(|| self.old().iter().any(is_device))
            {
                self.has_device = Some(true);
                return Err(BuildError::DeviceNamedAlready);
            }
            self.new.add(tick, Rank::Opening, what, Source::Here)?;
            self.has_device = Some(true);
            return Ok(());
        }
        let is_of_note =
            matches!(&what, What::Channel(message) if pairs::counts_for_notes(message.kind));
        self.new
            .add(tick, Rank::of(tick, &what), what, Source::Here)?;
        self.has_own_notes |= is_of_note;
        Ok(())
    }

    /// Adds a channel message, such as a controller or a pitch bend.
    pub fn message(&mut self, tick: u64, message: ChannelMessage) -> Result<(), BuildError> {
        self.event(tick, What::Channel(message))
    }

    /// Adds a note: its start and its end. If the port of the track changes while the note sounds, the end still goes to the port
    /// of the start.
    ///
    /// Refused are velocity 0 ([`BuildError::Impossible`]) and an end above [`Tick::MAX`]. Whether the note overlaps another one
    /// of the same key and channel is checked only by [`Adding::done`].
    pub fn note(&mut self, note: &NewNote) -> Result<(), BuildError> {
        let NewNote {
            start,
            length,
            channel,
            key,
            velocity,
            release,
        } = *note;
        if velocity == U7::MIN {
            return Err(BuildError::Impossible);
        }
        let end = start
            .checked_add(length)
            .filter(|end| *end <= Tick::MAX)
            .ok_or(BuildError::TimeTooLarge)?;
        self.new.reserve(2)?;
        let source = Source::Note(self.notes, end);
        self.new.add(
            start,
            Rank::Any,
            What::Channel(ChannelMessage {
                channel,
                kind: ChannelKind::NoteOn { key, velocity },
            }),
            source,
        )?;
        let rank = if length > 0 { Rank::End } else { Rank::Any };
        self.new
            .add(end, rank, note_end(channel, key, release), source)?;
        // Each stands in memory.
        self.notes = self.notes.saturating_add(1);
        Ok(())
    }

    /// Changes the program (sound) of a channel. `program` counts from 0. If you give a `bank`, a group of 128 programs, it is
    /// chosen first.
    pub fn program(
        &mut self,
        tick: u64,
        channel: Channel,
        bank: Option<U14>,
        program: U7,
    ) -> Result<(), BuildError> {
        self.messages(tick, &program_messages(channel, bank, program))
    }

    /// Sets a parameter of a channel, such as the range of the pitch bend. With `ended` as `true` the null number follows, so
    /// that later value controllers cannot change this parameter by mistake.
    pub fn parameter(
        &mut self,
        tick: u64,
        channel: Channel,
        number: ParameterNumber,
        value: NewParameterValue,
        ended: bool,
    ) -> Result<(), BuildError> {
        self.messages(tick, &parameter_messages(channel, number, value, ended))
    }

    /// Adds all of these messages or none.
    fn messages(
        &mut self,
        tick: u64,
        messages: &[Option<ChannelMessage>],
    ) -> Result<(), BuildError> {
        self.new.reserve(messages.len())?;
        // The first tells whether the time is right; it is the same for all.
        for message in messages.iter().flatten() {
            self.message(tick, *message)?;
        }
        Ok(())
    }

    /// Sets the tempo from `tick` on: `quarters` quarter notes in `minutes` minutes, as in [`Tempo::from_beats`]. Returns the
    /// tempo as the file stores it, and how much it was rounded. [`BuildError::Impossible`] if it is too slow or too fast for the
    /// format.
    pub fn tempo(
        &mut self,
        tick: u64,
        quarters: NonZeroU32,
        minutes: NonZeroU32,
    ) -> Result<Rounded<Tempo>, BuildError> {
        let tempo = Tempo::from_beats(quarters, minutes).ok_or(BuildError::Impossible)?;
        self.event(tick, What::Meta(Meta::Tempo(tempo.value)))?;
        Ok(tempo)
    }

    /// Like [`Self::tempo`], with the tempo as a whole number of quarter notes a minute. [`BuildError::Impossible`] if it is too
    /// slow (below 4) or too fast for the format.
    pub fn tempo_bpm(
        &mut self,
        tick: u64,
        quarters_a_minute: u32,
    ) -> Result<Rounded<Tempo>, BuildError> {
        self.tempo(
            tick,
            NonZeroU32::new(quarters_a_minute).ok_or(BuildError::Impossible)?,
            NonZeroU32::MIN,
        )
    }

    /// Adds a time signature, such as 6/8. `clocks_in_click` says how often the metronome clicks, in 1/24 of a quarter note: 24
    /// for each quarter note, 36 for each dotted one.
    ///
    /// [`BuildError::Impossible`] if `denominator` is not a power of two.
    pub fn time_signature(
        &mut self,
        tick: u64,
        numerator: NonZeroU8,
        denominator: u8,
        clocks_in_click: u8,
    ) -> Result<(), BuildError> {
        if !denominator.is_power_of_two() {
            return Err(BuildError::Impossible);
        }
        let denominator_power =
            u8::try_from(denominator.trailing_zeros()).map_err(|_| BuildError::Impossible)?;
        // 8 thirty-seconds in a quarter: a quarter is a quarter.
        let meter = TimeSignature {
            numerator: numerator.get(),
            denominator_power,
            clocks_in_click,
            thirty_seconds: 8,
        };
        self.event(tick, What::Meta(Meta::TimeSignature(meter)))
    }

    /// Adds a key signature: `sharps` is the number of sharps, or below 0 the number of flats, from -7 to 7.
    pub fn key_signature(&mut self, tick: u64, sharps: i8, minor: bool) -> Result<(), BuildError> {
        self.event(
            tick,
            What::Meta(Meta::KeySignature(KeySignature { sharps, minor })),
        )
    }

    /// Adds the name of the track at tick 0. In the first track of formats 0 and 1 it is the name of the piece.
    pub fn name(&mut self, name: &str) -> Result<(), BuildError> {
        self.text(0, TextKind::Name, name)
    }

    /// Adds the copyright at tick 0 of the first track. It may contain only ASCII.
    pub fn copyright(&mut self, notice: &str) -> Result<(), BuildError> {
        self.text(0, TextKind::Copyright, notice)
    }

    /// Adds a text, stored as UTF-8 (with a UTF-8 byte order mark if bare bytes could be mistaken for a Windows encoding).
    ///
    /// For [`TextKind::Lyric`] this is a short form of [`Adding::lyric`]: `\r` ends a line, `\n` or `\r\n` ends a paragraph, and
    /// all other characters are plain text, also `[` or `{`, which are marks in a lyric that is read from a file.
    pub fn text(&mut self, tick: u64, kind: TextKind, text: &str) -> Result<(), BuildError> {
        if kind != TextKind::Lyric {
            return self.event(tick, What::Text(kind, in_utf8(text)?));
        }
        let mut parts = Vec::new();
        for piece in text.split_inclusive(['\r', '\n']) {
            let (words, end) = if let Some(words) = piece.strip_suffix('\r') {
                (words, Some(LyricPart::LineEnd))
            } else if let Some(words) = piece.strip_suffix('\n') {
                (words, Some(LyricPart::ParagraphEnd))
            } else {
                (piece, None)
            };
            if !words.is_empty() {
                mem::push(&mut parts, LyricPart::Text(mem::text(words)?))?;
            }
            match (parts.last_mut(), end) {
                // `\r\n` is one end, not two.
                (Some(last @ LyricPart::LineEnd), Some(LyricPart::ParagraphEnd))
                    if words.is_empty() =>
                {
                    *last = LyricPart::ParagraphEnd
                }
                (_, Some(end)) => mem::push(&mut parts, end)?,
                (_, None) => {}
            }
        }
        self.lyric(tick, &parts)
    }

    /// Adds a lyric: normally one syllable at the tick of its note, with a space at the end of a word. With no parts, the
    /// syllable before continues. The end of a line or paragraph becomes an event of its own at the same tick.
    ///
    /// The lyric is kept as characters, [`What::NewLyric`]. [`Smf::write`] chooses one encoding for all lyrics of the file.
    pub fn lyric(&mut self, tick: u64, parts: &[LyricPart]) -> Result<(), BuildError> {
        let events = as_events(parts)?;
        self.new.reserve(events.len())?;
        for text in &events {
            write::check_new_lyric(text)?;
        }
        // The first tells whether the time is right; it is the same for all.
        for text in events {
            self.event(tick, What::NewLyric(text))?;
        }
        Ok(())
    }

    /// Sets when the track ends, for example at the end of the last bar. Without this call the end stays where it was, or moves
    /// to the last event if that is later.
    pub const fn end_at(&mut self, tick: u64) -> Result<(), BuildError> {
        if tick > Tick::MAX {
            return Err(BuildError::TimeTooLarge);
        }
        self.end = Some(tick);
        Ok(())
    }

    /// Puts everything that you have added into the track. If this fails, the track is as it was:
    ///
    /// - [`BuildError::NotesWouldChange`]: a note that you added with [`Adding::note`], or one that was there, would end at the
    ///   wrong time, because it overlaps another one of the same key and channel.
    /// - [`BuildError::SysExParted`]: a channel message would come between the parts of a System Exclusive message, because you
    ///   added it there, or a part before or after it.
    /// - [`BuildError::EndBeforeLastEvent`]: an event comes after the time given to [`Adding::end_at`].
    ///
    /// The list names what else had to be written, mostly nothing: a port for the end of a note, and a port or a channel prefix
    /// for events that were there already ([`ChangeKind::StateWritten`](super::write::ChangeKind::StateWritten)).
    #[must_use = "inspect the returned list of side-effect changes"]
    pub fn done(mut self) -> Result<Vec<Change>, BuildError> {
        if let Some(end) = self.end {
            let last = self
                .old()
                .iter()
                .rev()
                .find(|event| !is_end(&event.what))
                .map_or(0, |event| event.tick().at);
            if end < last.max(self.new.last_tick()) {
                return Err(BuildError::EndBeforeLastEvent);
            }
        }
        self.new.sort()?;
        if self.new.is_behind(self.old()) && (self.notes == 0 || self.notes_stand_alone()?) {
            if self.new.part_behind_channel(self.old()) {
                return Err(BuildError::SysExParted);
            }
            let track = self
                .smf
                .tracks
                .get_mut(self.track)
                .ok_or(BuildError::NoSuchTrack)?;
            self.new.put_behind(&mut track.events, self.end)?;
            return Ok(Vec::new());
        }
        let Self {
            smf,
            track,
            new,
            end,
            notes,
            has_own_notes,
            ..
        } = self;
        let old = smf.tracks.get(track).ok_or(BuildError::NoSuchTrack)?;
        let mut changes = Vec::new();
        let made = new.remake(track, &old.events, &mut [].as_slice(), end, &mut changes)?;
        if made.is_parted {
            return Err(BuildError::SysExParted);
        }
        let is_right = notes == 0 || notes_stay(track, &old.events, &made, has_own_notes)?;
        let mut tracks = Vec::new();
        mem::reserve_exact(&mut tracks, smf.tracks.len())?;
        // Ends: at the number of a track that the file has.
        for _ in 0..track {
            mem::push(&mut tracks, None)?;
        }
        mem::push(&mut tracks, Some(made))?;
        if !is_right {
            // Perhaps another track tells more: a mode message there, or an end.
            // Ends: each round adds one to `tracks`.
            while tracks.len() < smf.tracks.len() {
                mem::push(&mut tracks, None)?;
            }
            let before = Ends::of(smf)?;
            let mut is_right = true;
            notes_now(smf, &tracks, |start, end| {
                is_right &= ends_right(start, end, &before, has_own_notes);
                Ok(())
            })?;
            if !is_right {
                return Err(BuildError::NotesWouldChange);
            }
        }
        put(&mut smf.tracks, tracks)?;
        Ok(changes)
    }

    /// Whether the added notes, which come after all other events, surely end where they should: no note of their keys is open in
    /// the track. It may have been ended by a mode message or by an end in another track; that is not checked here.
    fn notes_stand_alone(&self) -> Result<bool, OutOfMemory> {
        let mut has_old_notes = false;
        for event in self.old() {
            if port_of(&event.what).is_some() {
                return Ok(false);
            }
            if matches!(&event.what, What::Channel(message) if key_of(message).is_some()) {
                has_old_notes = true;
            }
        }
        if has_old_notes {
            // For each key of each channel how many notes are open. In a list, since it would take 16 KB of the stack.
            let mut open = Vec::new();
            mem::reserve_exact(&mut open, 16 * 128)?;
            for _ in 0..16 * 128 {
                mem::push(&mut open, 0_usize)?;
            }
            for event in self.old() {
                let What::Channel(message) = &event.what else {
                    continue;
                };
                let Some(open) = key_of(message).and_then(|key| open.get_mut(key)) else {
                    continue;
                };
                // At most the number of events in memory.
                *open = if message.is_note_start() {
                    open.saturating_add(1)
                } else {
                    open.saturating_sub(1)
                };
            }
            for (event, source) in self.new.sorted() {
                if port_of(&event.what).is_some() {
                    return Ok(false);
                }
                if let (Source::Note(..), What::Channel(message)) = (source, &event.what)
                    && key_of(message)
                        .and_then(|key| open.get(key))
                        .is_some_and(|open| *open > 0)
                {
                    return Ok(false);
                }
            }
        } else if self
            .new
            .sorted()
            .any(|(event, _)| port_of(&event.what).is_some())
        {
            return Ok(false);
        }
        let events = || core::iter::once(self.new.sorted().map(|(event, _)| event));
        let ends = Ends::of_tracks(Format::Single, 0, events, |tick| tick)?;
        let starts = self.new.sorted().filter(
            |(event, _)| matches!(&event.what, What::Channel(message) if message.is_note_start()),
        );
        let is_right = |((_, source), (_, end)): (&(Event, Source), &(EventPlace, Option<u64>))| {
            match source {
                Source::Note(_, until) => *end == Some(*until),
                Source::Here | Source::Of(..) => true,
            }
        };
        Ok(ends.all_clear && starts.zip(&ends.list).all(is_right))
    }
}

/// A number for the key and channel of a note's start or end: 128 for each channel, those of the first channel first.
fn key_of(message: &ChannelMessage) -> Option<usize> {
    let (ChannelKind::NoteOn { key, .. } | ChannelKind::NoteOff { key, .. }) = message.kind else {
        return None;
    };
    Some(usize::from(message.channel.get()) << 7 | usize::from(key.get()))
}

/// Whether the notes of a track that was written anew end where they should, if other tracks are ignored. If not, the other
/// tracks have to be looked at too.
fn notes_stay(
    track: usize,
    old: &[Event],
    made: &NewTrack,
    has_own_notes: bool,
) -> Result<bool, OutOfMemory> {
    let ends = |events: &[Event]| {
        Ends::of_tracks(
            Format::Single,
            track,
            || core::iter::once(events),
            |tick| tick,
        )
    };
    let (before, now) = (ends(old)?, ends(&made.events)?);
    Ok(now.all_clear
        && made
            .with_ends(&now)
            .all(|(start, end)| ends_right(start, end, &before, has_own_notes)))
}

/// Whether a note ends where it should. The old notes may change if the caller added single starts or ends of notes.
fn ends_right(start: NoteStart, end: Option<u64>, before: &Ends, has_own_notes: bool) -> bool {
    match start {
        NoteStart::From(place) => has_own_notes || before.at(place) == end,
        NoteStart::Until(until) => end == Some(until),
        NoteStart::Next(_) | NoteStart::Free => true,
    }
}
