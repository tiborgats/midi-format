//! The parts of a Standard MIDI File.

use alloc::vec::Vec;
use core::{num::NonZeroU8, num::NonZeroU16, ops::Range};

use super::{
    Event,
    remake::copy_events,
    write::{EventPlace, event_at},
};
use crate::{
    mem::{self, OutOfMemory},
    music::Spot,
    report::Level,
};

/// A Standard MIDI File in memory. Damaged parts of the file it was read from are in it too.
/// Does not implement `Clone` to stay OOM-safe; use [`Smf::try_clone`].
///
/// You can read and change all fields. For changes prefer the functions of [`build`](super::build) and [`edit`](super::edit):
/// they refuse at once what the format cannot hold. If you set a field yourself, only [`Smf::write`] checks it.
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # use midi_format::read::{ReadOptions, read};
/// # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
/// # let smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
/// // A file with one note of a quarter, C4, on channel 1.
/// use midi_format::smf::What;
///
/// for (number, track) in smf.tracks.iter().enumerate() {
///     for event in &track.events {
///         if let What::Channel(message) = &event.what {
///             println!("track {number}, {}: {message}", event.tick());
///         }
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Smf {
    /// How the tracks belong together.
    pub format: Format,
    /// How long a tick is, the unit of all times in the file.
    pub division: Division,
    /// The tracks in the order of the file. Wherever a track has a number, it is the index in this list, from 0.
    pub tracks: Vec<Track>,
    /// Chunks (blocks of the file) that are neither the header nor a track, for example private data of a music program. They are
    /// kept and written again.
    pub chunks: Vec<Chunk>,
    /// Bytes in the header after the six that the standard defines. [`Smf::write`] leaves them out.
    pub header_surplus: Vec<u8>,
    /// Whether you can rely on times in seconds. Reading sets this to `false` if the header may be read wrongly, or (outside
    /// format 2, with a quarter-note division) if the first track is damaged and may have lost a tempo. (A damaged tempo in
    /// another track marks its events uncertain and is reflected by [`TempoMap::is_certain_at`](crate::music::TempoMap::is_certain_at).)
    /// [`Smf::write`] and edits then refuse the file until you accept it with [`Smf::settle`]. Whether the ticks are certain is
    /// stated for each event: [`Tick::certain`](super::Tick::certain).
    pub timing_certain: bool,
    /// For a `.rmi` file, the blocks of its RIFF frame other than the MIDI data, such as its title: see [`riff`](crate::riff).
    /// `None` for a plain `.mid`. If this is `Some`, [`Smf::write`] writes a `.rmi`.
    pub riff: Option<Vec<Chunk>>,
}

impl Smf {
    /// The event at a place. `None` if there is none.
    #[must_use]
    pub fn event(&self, place: EventPlace) -> Option<&Event> {
        event_at(self, place)
    }

    /// The place of an event that the [`music`](crate::music) module names. `None` if there is no such event, and for one after
    /// End of Track: call [`Smf::take_in_after_end`] before you change such an event.
    #[must_use]
    pub fn event_place(&self, spot: Spot) -> Option<EventPlace> {
        let place = EventPlace {
            track: spot.track,
            event: spot.event,
        };
        self.event(place).map(|_| place)
    }
}

/// How the tracks of a file belong together. The file states it as a number in its header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// Format 0: one track, with everything in it.
    Single,
    /// Format 1: all tracks play at the same time.
    Together,
    /// Format 2: each track is an independent piece with its own tempos.
    Patterns,
    /// A number that no document defines, or 0 if the header is damaged and has lost the format. The file is treated as format 1,
    /// but [`Smf::write`] refuses it until you set [`Smf::format`].
    Other(u16),
}

/// How long a tick is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Division {
    /// This many ticks in a quarter note, 1 to 32,767; [`Smf::new`] and [`Smf::write`] refuse more. How long a quarter note is,
    /// the tempo events say.
    Quarter(NonZeroU16),
    /// A fixed length that no tempo changes: this many frames in a second, and this many ticks in a frame.
    Frames(FrameRate, NonZeroU8),
    /// The file states an impossible value; these are its two bytes, or `[0, 0]` if the header is damaged and has lost them. The
    /// file then has times in ticks, but none in seconds. [`Smf::write`] refuses it until you set [`Smf::division`].
    Unknown([u8; 2]),
}

/// Frames in a second, as in film and video.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameRate {
    /// 24
    F24,
    /// 25
    F25,
    /// 30 drop frame: in fact 30000/1001 frames in a second, about 29.97. The file states it as 29.
    F30Drop,
    /// 30
    F30,
}

/// A track: a list of events. Does not implement `Clone` to stay OOM-safe; use [`Track::try_clone`].
#[derive(Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Track {
    /// The events in the order of the file. The last one is End of Track, the end mark that every track should have, unless the
    /// file lacks it.
    pub events: Vec<Event>,
    /// Events that the file has after End of Track, where none are allowed. [`Smf::write`] refuses them until you call
    /// [`Smf::take_in_after_end`] or [`Smf::leave_out_after_end`].
    pub after_end: Vec<Event>,
    /// Which bytes of the file the track was read from, including the eight bytes of its name and length. Empty if it was not
    /// read from a file.
    pub bytes: Range<u32>,
    /// The worst level of the faults that were found while reading this track. It can be worse than the levels of all its events,
    /// for example if bytes after the last event could not be read. [`Track::level`] takes both into account.
    pub found: Level,
}

impl Track {
    /// How far the track can be trusted: the worst of [`Track::found`] and the levels of its events.
    #[must_use]
    pub fn level(&self) -> Level {
        self.events
            .iter()
            .chain(&self.after_end)
            .map(Event::level)
            .fold(self.found, Level::max)
    }

    /// A copy, including the levels and the places in the file.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        let (events, after_end) = (copy_events(&self.events)?, copy_events(&self.after_end)?);
        Ok(Self {
            events,
            after_end,
            bytes: self.bytes.start..self.bytes.end,
            found: self.found,
        })
    }
}

/// A block of the file that this crate keeps without interpreting it: an entry of [`Smf::chunks`] or [`Smf::riff`].
/// Does not implement `Clone` to stay OOM-safe; use [`Chunk::try_clone`].
#[derive(Debug, PartialEq, Eq)]
pub struct Chunk {
    /// Its name: four bytes, normally printable letters. [`Smf::write`] refuses other names.
    pub name: [u8; 4],
    /// Its content, without the name and the length.
    pub bytes: Vec<u8>,
    /// How many tracks come before it in the file. Not used in [`Smf::riff`].
    pub after_tracks: u32,
}

impl Chunk {
    /// A copy, including its bytes.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(Self {
            name: self.name,
            bytes: mem::copy(&self.bytes)?,
            after_tracks: self.after_tracks,
        })
    }
}
