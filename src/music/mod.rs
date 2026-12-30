//! Notes with start and end, seconds, bars, lyrics and controller values, calculated from a `.mid`.
//!
//! [`Smf::music`] gives a list of [`Music`]: one for the whole file, or one for each track if the file has format 2, whose tracks
//! are independent pieces. After a change to the [`Smf`], call it again.
//!
//! The file stores times in *ticks*, usually fractions of a quarter note. Four coordinate types cover every time question:
//!
//! | Type | Unit | Obtained from |
//! |---|---|---|
//! | [`Tick`] | Cumulative ticks from start of track (+ `certain` flag) | [`Note::start`], [`Event::tick`] |
//! | [`Duration`] | Wall-clock seconds/nanoseconds (exact integer tempo integration) | [`TempoMap::time_at`], [`Music::duration`] |
//! | [`BarBeat`] | 1-based musical `(bar, beat, passed: Fraction)` position | [`BarMap::position`] |
//! | [`Fraction`] | Exact rational quarter-note length (e.g. `3/2`, `1/3`) | [`Music::quarters`] |
//!
//! | You want | Use | It is `None` if |
//! |---|---|---|
//! | all notes | [`Music::notes`], then [`Notes::all`] | never |
//! | the time of a note in seconds | [`TempoMap::time_at`] with `note.start.at` | the header states an impossible length of a tick |
//! | the end of a note | [`Note::end`], converted in the same way | the file has no end for the note |
//! | its length in seconds | [`TempoMap::time_between`] with both ticks | the header states an impossible length of a tick |
//! | its length in ticks | [`Note::length`] | the file has no end for the note |
//! | its length in quarter notes | [`Music::quarters`] with this length | frame division or invalid tick division |
//! | its bar and beat | [`BarMap::position`] | the file counts time in video frames, or states an impossible length of a tick |
//! | the length of the piece | [`Music::duration`] | the header states an impossible length of a tick |
//! | every event of all tracks, in order of time | [`Music::events`] | never |
//! | program, controllers and sounding notes at a tick | [`Music::state_at`] | never; a setting that was not sent is `None` |
//! | lyrics, and other texts | [`Music::lyrics`], [`Music::texts`] | never |
//! | key signatures | [`Music::key_signatures`] | never |
//! | pauses | [`Music::silences`] | the header states an impossible length of a tick |
//!
//! [`Music::tempo_map`] gives the [`TempoMap`], [`Music::bars`] the [`BarMap`]. The [quickstart](crate#quickstart) example at the
//! crate root lists notes with seconds.
//!
//! What the file does not say, or what is damaged, is `None`. The exceptions are the defaults of the standard, such as 120 quarter
//! notes a minute, and the encoding of texts, which may be guessed and is then marked so.
//!
//! For a `.midi2`, convert it first with [`Clip::to_smf`](crate::clip::Clip::to_smf).

mod events;
mod notes;
pub(crate) mod print;
pub(crate) mod state;
pub(crate) mod texts;
pub(crate) mod time;

use alloc::vec::Vec;
use core::time::Duration;

pub use events::{Events, Spot, TimedEvent};
pub use notes::{
    About, EndedBy, Note, NoteEnd, NoteFinding, NoteFindingKind, Notes, UnmatchedEnd, Velocity,
};
pub use state::{
    Bank, ChannelState, Cursor, Half, Parameter, ParameterKind, ParameterValue, PlacedRemark,
    PlacedState, Program, Remark, States, Voices,
};
pub use texts::{PlacedLyric, PlacedText, RawText};
pub use time::{
    BarBeat, BarMap, Fraction, Line, Lines, MeterChange, Silence, Silences, TempoChange, TempoMap,
};

use crate::{
    mem::{self, Limit, OutOfMemory},
    numbered::Numbering,
    report::Level,
    smf::{Division, Event, Format, KeySignature, Meta, Smf, Tick, Track, meta::is_possible},
    text::Heard,
};

/// The notes, times, bars and texts of one piece: a file, or one track of a file of format 2. [`Smf::music`] makes it; the [page of
/// the module](self) lists which function gives what.
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # use midi_format::read::{ReadOptions, read};
/// # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
/// # let smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
/// // A file with one note of a quarter, C4, on channel 1.
/// use std::time::Duration;
///
/// let music = smf.single_music()?;
/// assert_eq!(music.notes().all().len(), 1);
/// assert_eq!(music.duration(), Some(Duration::from_millis(500)));
/// // Tick 96 is the second beat of the first bar.
/// let place = music.bars().position(96).ok_or("no bars")?;
/// assert_eq!((place.bar, place.beat), (1, 2));
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Music<'a> {
    tracks: &'a [Track],
    /// The number of the first of `tracks` in the file.
    first: usize,
    division: Division,
    notes: Notes,
    tempo: TempoMap,
    bars: BarMap,
    /// For each track.
    ends: Vec<TrackEnds>,
    /// Earliest tick from which events in some track may be missing (lost bytes, unreadable or cut-off track).
    lost_from: Option<u64>,
    /// What is needed to find the encodings of its texts: the encoding that lyrics have stated before its start, and the texts of
    /// the whole file whose encoding is not stated.
    heard: Heard,
}

/// Where a track ends. The three answers can differ, for example if the last note has no end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TrackEnds {
    /// The tick of its End of Track event. `None` if that is missing.
    pub stated: Option<Tick>,
    /// The tick of its last event before End of Track. `None` if there is none.
    pub last_event: Option<Tick>,
    /// The tick at which the last of its notes ends. Certain only if the ends of all its notes are. `None` if no note begins in this
    /// track, or if one of its notes has no known end.
    pub last_note: Option<Tick>,
}

impl TrackEnds {
    /// The tick of End of Track or, if that is missing, of the last event. `None` for a track without events.
    #[must_use]
    pub fn end(&self) -> Option<Tick> {
        self.stated.or(self.last_event)
    }
}

/// A key signature, and where it is in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct PlacedKeySignature {
    /// The key signature.
    pub signature: KeySignature,
    /// From when it applies.
    pub tick: Tick,
    /// Its event: see [`Music::event`].
    pub spot: Spot,
    /// How far the event can be trusted.
    pub level: Level,
    /// Whether the event comes after End of Track.
    pub after_end: bool,
}

/// Why [`Smf::music_within`] gave no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NoMusic {
    /// Memory ran out.
    Memory,
    /// It would need more memory than the limit given to [`Smf::music_within`].
    MemoryLimit,
    /// Only from [`Smf::single_music`]: the file has format 2, whose tracks are independent pieces, and not exactly one track.
    NotSingle,
}

impl core::fmt::Display for NoMusic {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Memory => "out of memory",
            Self::MemoryLimit => "music analysis exceeds the allowed memory limit",
            Self::NotSingle => {
                "file is format 2 with multiple (or zero) independent patterns; use Smf::music()"
            }
        })
    }
}

impl core::error::Error for NoMusic {}

impl From<OutOfMemory> for NoMusic {
    fn from(_: OutOfMemory) -> Self {
        Self::Memory
    }
}

impl Smf {
    /// Calculates the notes, times and bars of the file, and prepares its texts. Gives one [`Music`], or for format 2 one for each
    /// track. See the [page of the module](crate::music) for what to do with it.
    ///
    /// **Memory:** never more than 150 times the size of the file and 150 KB for each port that its tracks name ([`Meta::Port`]; at
    /// least one is counted), on a 64-bit machine. This includes the result, but not the `Smf`. A real file can need much less.
    /// Example: the 74 `.mid` files of the free collection [test-midi-files](https://github.com/jazz-soft/test-midi-files), made to
    /// test instruments. The 9 of them with 1,000 bytes or more needed at most 42 times their size, the smaller ones at most 33 KB.
    ///
    /// [`ReadOptions::most_memory`](crate::read::ReadOptions::most_memory) limits only the reading of the file. To set a limit
    /// here, use [`Self::music_within`].
    pub fn music(&self) -> Result<Vec<Music<'_>>, OutOfMemory> {
        self.music_counted(&Limit::new(None))
    }

    /// Like [`Self::music`], for a file that is one piece, as nearly every file is. A file of format 2 has a piece in each track:
    /// unless it has exactly one track, the error is [`NoMusic::NotSingle`].
    pub fn single_music(&self) -> Result<Music<'_>, NoMusic> {
        if self.format == Format::Patterns && self.tracks.len() != 1 {
            return Err(NoMusic::NotSingle);
        }
        self.music()?.pop().ok_or(NoMusic::NotSingle)
    }

    /// Like [`Self::music`], but never holds more than `most_memory` bytes at a time. If it needs more, it returns
    /// [`NoMusic::MemoryLimit`] before it takes that memory.
    ///
    /// Every byte requested from the allocator counts, as with [`ReadOptions::most_memory`](crate::read::ReadOptions::most_memory).
    /// The result is included, the `Smf` is not. A limit that is high enough does not change the result; the memory that
    /// [`Self::music`] states is enough for every file.
    ///
    /// The limit applies to this call only. These functions of the result take more memory later, without a limit:
    /// [`Music::events`], [`Music::key_signatures`], [`Music::raw_texts`], [`Music::texts`], [`Music::lyrics`], [`Music::remarks`],
    /// [`Music::state_at`].
    ///
    /// ```
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # use midi_format::read::{ReadOptions, read};
    /// # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
    /// # let smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
    /// use midi_format::music::NoMusic;
    ///
    /// assert_eq!(smf.music_within(1_000_000)?.len(), 1);
    /// assert_eq!(smf.music_within(1_000).err(), Some(NoMusic::MemoryLimit));
    /// # Ok(())
    /// # }
    /// ```
    pub fn music_within(&self, most_memory: u64) -> Result<Vec<Music<'_>>, NoMusic> {
        let limit = Limit::new(Some(most_memory));
        self.music_counted(&limit).map_err(|_| {
            if limit.is_reached() {
                NoMusic::MemoryLimit
            } else {
                NoMusic::Memory
            }
        })
    }

    fn music_counted(&self, limit: &Limit) -> Result<Vec<Music<'_>>, OutOfMemory> {
        let mut keys = notes::Keys::new();
        let mut heard = Heard::new();
        let mut list = Vec::new();
        if self.format == Format::Patterns {
            limit.reserve_exact(&mut list, self.tracks.len())?;
            for (number, track) in self.tracks.iter().numbered() {
                let music = Music::read(
                    core::slice::from_ref(track),
                    number,
                    self,
                    &mut keys,
                    &mut heard,
                    limit,
                )?;
                limit.push(&mut list, music)?;
            }
        } else {
            limit.reserve_exact(&mut list, 1)?;
            limit.push(
                &mut list,
                Music::read(&self.tracks, 0, self, &mut keys, &mut heard, limit)?,
            )?;
        }
        for music in &mut list {
            music.heard = music.heard.knowing(&heard);
        }
        Ok(list)
    }
}

impl<'a> Music<'a> {
    fn read(
        tracks: &'a [Track],
        first: usize,
        smf: &Smf,
        keys: &mut notes::Keys,
        heard: &mut Heard,
        limit: &Limit,
    ) -> Result<Self, OutOfMemory> {
        let division = smf.division;
        let heard_before = *heard;
        let mut tempo = TempoMap::new(division);
        let mut bars = BarMap::new(division);
        let mut ends = filled(tracks.len(), TrackEnds::default(), limit)?;
        // Tempos and time signatures stand in the first track, so if that is damaged one of them may be missing.
        let damaged = tracks.first().is_some_and(|track| {
            // A track of which nothing could be read has no event that tells it.
            let is_lost = track.events.is_empty() && track.found > Level::Repaired;
            is_lost || track.events.iter().any(|event| !event.tick().certain)
        });
        if damaged {
            tempo.doubt_tempos();
        }
        if !smf.timing_certain {
            tempo.distrust();
        }
        if damaged || !smf.timing_certain {
            bars.distrust();
        }
        let mut sounds = notes::Heard::new(tracks.len(), keys, limit)?;
        let events = Events::new(tracks, first, limit)?;
        let of_events = events.size();
        for timed in events {
            tempo.take(&timed, limit)?;
            bars.take(&timed, limit)?;
            texts::hear(timed, heard);
            // Here and below: `first` is the number of the first of these tracks.
            let track = timed.spot.track.saturating_sub(first);
            sounds.take(&timed, track, keys, limit)?;
            if let Some(ends) = ends.get_mut(track).filter(|_| !timed.after_end) {
                if timed.meta() == Some(Meta::EndOfTrack) {
                    ends.stated = Some(timed.tick);
                } else {
                    ends.last_event = Some(timed.tick);
                }
            }
        }
        limit.less(of_events);
        let notes = sounds.pair(keys, limit)?;
        for note in notes.all() {
            if let (Some(ends), Some(end)) = (
                ends.get_mut(note.spot.track.saturating_sub(first)),
                note.end,
            ) {
                ends.last_note = Some(
                    ends.last_note
                        .map_or(end.tick, |before| later(before, end.tick)),
                );
            }
        }
        for note in notes.all().iter().filter(|note| note.end.is_none()) {
            if let Some(ends) = ends.get_mut(note.spot.track.saturating_sub(first)) {
                ends.last_note = None;
            }
        }
        // Earliest tick from which events in some track may be missing.
        let mut lost_from: Option<u64> = None;
        for track in tracks {
            if track.found > Level::Repaired {
                let from = if track.events.is_empty()
                    || track.events.iter().any(|event| !event.tick().certain)
                {
                    Some(0)
                } else if track.found == Level::Lost {
                    track.events.last().map(|last| last.tick().at)
                } else {
                    None
                };
                if let Some(from) = from {
                    lost_from = Some(lost_from.map_or(from, |old| old.min(from)));
                }
            }
        }
        Ok(Self {
            tracks,
            first,
            division,
            notes,
            tempo,
            bars,
            ends,
            lost_from,
            heard: heard_before,
        })
    }

    /// The events of all tracks in the order of time. At the same tick the lower track number comes first, and within a track the
    /// order of the file is kept. Events after End of Track are included; [`TimedEvent::after_end`] marks them.
    pub fn events(&self) -> Result<Events<'_>, OutOfMemory> {
        Ok(self.plain_events()?.with_times(&self.tempo))
    }

    fn plain_events(&self) -> Result<Events<'a>, OutOfMemory> {
        Events::new(self.tracks, self.first, &Limit::new(None))
    }

    /// The event at this place in the file. `None` if there is none, or if its track does not belong to this music, as can be with
    /// format 2.
    #[must_use]
    pub fn event(&self, spot: Spot) -> Option<&'a Event> {
        let track = self.tracks.get(spot.track.checked_sub(self.first)?)?;
        events::event_at(track, spot.event).map(|(event, _)| event)
    }

    /// All notes, each with its start and end.
    #[must_use]
    pub const fn notes(&self) -> &Notes {
        &self.notes
    }

    /// The tempos, and the conversion from ticks to seconds and back.
    #[must_use]
    pub const fn tempo_map(&self) -> &TempoMap {
        &self.tempo
    }

    /// The time signatures, and the conversion from ticks to bars and beats and back.
    #[must_use]
    pub const fn bars(&self) -> &BarMap {
        &self.bars
    }

    /// The state of every channel (program, controllers, pitch bend and so on) and the notes that sound at a tick, after all events
    /// of that tick.
    ///
    /// To know what applies where a passage begins at tick `t`, ask for `t - 1`: the events at `t` already belong to the passage.
    ///
    /// Each call reads the piece from its start. To ask for several ticks, call this once and move the [`Cursor`] on with
    /// [`Cursor::go_to`].
    ///
    /// ```
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # use midi_format::read::{ReadOptions, read};
    /// # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
    /// # let smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
    /// // A file with one note of a quarter, C4, on channel 1.
    /// for music in smf.music()? {
    ///     let mut cursor = music.state_at(48)?;
    ///     assert_eq!(cursor.sounding()?.count(), 1);
    ///     for placed in cursor.states().all() {
    ///         match placed.state.program() {
    ///             Some(chosen) => println!("channel {}: program {}", placed.channel.number(), chosen.program),
    ///             None => println!("channel {}: no program was chosen", placed.channel.number()),
    ///         }
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn state_at(&self, tick: u64) -> Result<Cursor<'_>, OutOfMemory> {
        let mut cursor = Cursor::new(self.plain_events()?, self.notes.all());
        cursor.go_to(tick)?;
        Ok(cursor)
    }

    /// Lists messages that were probably sent incompletely, such as a program change with only half of its bank: see [`Remark`].
    /// They are not faults of the file.
    pub fn remarks(&self) -> Result<Vec<PlacedRemark>, OutOfMemory> {
        let mut remarks = Vec::new();
        Cursor::new(self.plain_events()?, &[])
            .follow(u64::MAX, |remark| mem::push(&mut remarks, remark))?;
        Ok(remarks)
    }

    /// Where a track ends. `track` is its number in the file, from 0. `None` if it does not belong to this music.
    #[must_use]
    pub fn track_ends(&self, track: usize) -> Option<TrackEnds> {
        self.ends.get(track.checked_sub(self.first)?).copied()
    }

    /// The end of the piece: the latest [`TrackEnds::end`] of all tracks. It is certain only if the ends of all tracks are, and if
    /// no track lost events or was cut off. `None` if there is no event.
    #[must_use]
    pub fn end(&self) -> Option<Tick> {
        let end = self.ends.iter().filter_map(TrackEnds::end).reduce(later)?;
        Some(Tick {
            at: end.at,
            certain: end.certain && self.lost_from.is_none(),
        })
    }

    /// How long the piece lasts, from tick 0 to [`Self::end`]. `None` as for [`TempoMap::time_at`].
    #[must_use]
    pub fn duration(&self) -> Option<Duration> {
        self.tempo.time_at(self.end().map_or(0, |end| end.at))
    }

    /// Converts ticks to quarter notes, as an exact fraction: 3/2 is a dotted quarter, 1/3 an eighth of a triplet. `None` if ticks
    /// are no fractions of a quarter note ([`Division::Frames`], [`Division::Unknown`]).
    #[must_use]
    pub fn quarters(&self, ticks: u64) -> Option<Fraction> {
        Fraction::new(
            u128::from(ticks),
            u64::from(time::ticks_in_quarter(self.division)?.get()),
        )
    }

    /// Converts a length in quarter notes to ticks, the reverse of [`Self::quarters`]. `None` as there, and if the result is no
    /// whole number of ticks.
    #[must_use]
    pub fn ticks_in(&self, quarters: Fraction) -> Option<u64> {
        let ticks = quarters
            .numerator()
            .checked_mul(u128::from(time::ticks_in_quarter(self.division)?.get()))?;
        let below = u128::from(quarters.denominator().get());
        if ticks.checked_rem(below)? == 0 {
            u64::try_from(ticks.checked_div(below)?).ok()
        } else {
            None
        }
    }

    /// The pauses longer than `limit`, including those before the first note and after the last one. A note ends at its Note Off,
    /// even if a pedal would let it sound on. `None` with [`Division::Unknown`].
    #[must_use]
    pub fn silences(&self, limit: Duration) -> Option<Silences<'_>> {
        Silences::new(self, limit)
    }

    /// The key signatures of all tracks, in the order of [`Self::events`]. Impossible ones, with more than 7 sharps or flats, are
    /// left out. A repeated one is included, and there may be two different ones at the same tick.
    pub fn key_signatures(
        &self,
    ) -> Result<impl Iterator<Item = PlacedKeySignature> + use<'a>, OutOfMemory> {
        Ok(self.plain_events()?.filter_map(|timed| {
            match timed.meta().filter(|meta| is_possible(*meta)) {
                Some(Meta::KeySignature(signature)) => Some(PlacedKeySignature {
                    signature,
                    tick: timed.tick,
                    spot: timed.spot,
                    level: timed.event.level(),
                    after_end: timed.after_end,
                }),
                _ => None,
            }
        }))
    }
}

/// The later of two ends. It is certain only if both are: one that is not may be the later one in truth.
fn later(one: Tick, other: Tick) -> Tick {
    Tick {
        at: one.at.max(other.at),
        certain: one.certain && other.certain,
    }
}

/// The port on which a track plays: a track that states none plays on the first one, 0.
fn port_number(port: Option<u8>) -> usize {
    port.map_or(0, usize::from)
}

/// A list of `count` equal entries.
fn filled<T: Copy>(count: usize, value: T, limit: &Limit) -> Result<Vec<T>, OutOfMemory> {
    let mut list = Vec::new();
    limit.reserve_exact(&mut list, count)?;
    // Ends: there is room for so many.
    for _ in 0..count {
        limit.push(&mut list, value)?;
    }
    Ok(list)
}

/// Writes one entry of a list. Does nothing where there is no such entry.
fn set<T>(list: &mut [T], at: usize, value: T) {
    if let Some(place) = list.get_mut(at) {
        *place = value;
    }
}
