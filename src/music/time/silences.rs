//! The pauses of a piece.

use core::{fmt, time::Duration};

use super::TempoMap;
use crate::{
    music::{Music, Note, Spot, events::event_at, notes::Perhaps, print::Seconds},
    numbered::count_of,
    report::Level,
    smf::{Tick, Track},
};

/// A pause: a stretch in which no note sounds.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Silence {
    /// The tick at which it begins.
    pub from: u64,
    /// The tick at which it ends.
    pub to: u64,
    /// How long it lasts. `None` if that is too long for a `Duration`.
    pub length: Option<Duration>,
    /// Whether it is certain. It is not if an earlier note has no certain end and may still sound, if a track lost events or was
    /// cut off at or before this pause, if something in it was perhaps a note
    /// ([`UnmatchedEnd::perhaps_note`](crate::music::UnmatchedEnd::perhaps_note)), if the note that ends it is uncertain or comes
    /// after End of Track, or if its times are not certain.
    pub certain: bool,
}

impl fmt::Debug for Silence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let doubt = if self.certain { "" } else { ", not certain" };
        write!(
            f,
            "Silence(ticks {} to {}, {}{doubt})",
            self.from,
            self.to,
            Seconds(self.length)
        )
    }
}

/// All pauses longer than a limit, given by [`Music::silences`](crate::music::Music::silences).
pub struct Silences<'a> {
    /// The tracks of the piece, and the number of the first of them in the file.
    tracks: &'a [Track],
    first: usize,
    notes: core::slice::Iter<'a, Note>,
    /// Where notes perhaps sounded, in the order of their starts.
    perhaps: core::slice::Iter<'a, Perhaps>,
    /// The latest end of those that were looked at.
    perhaps_until: u64,
    tempo: &'a TempoMap,
    limit: Duration,
    /// Up to this tick notes have sounded.
    covered: u64,
    /// Whether all ends so far are certain.
    certain: bool,
    /// Earliest tick from which events in some track may be missing.
    lost_from: Option<u64>,
    /// The end of the piece, until it was reached.
    end: Option<Tick>,
}

impl Clone for Silences<'_> {
    fn clone(&self) -> Self {
        Self {
            notes: self.notes.as_slice().iter(),
            perhaps: self.perhaps.as_slice().iter(),
            ..*self
        }
    }
}

impl fmt::Debug for Silences<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (limit, notes) = (Seconds(Some(self.limit)), self.notes.len());
        write!(
            f,
            "Silences(longer than {limit}, from tick {}, {notes} notes left)",
            self.covered
        )
    }
}

impl<'a> Silences<'a> {
    pub(in crate::music) fn new(music: &'a Music<'_>, limit: Duration) -> Option<Self> {
        let Music {
            tracks,
            first,
            tempo,
            notes,
            lost_from,
            ..
        } = music;
        let (perhaps, notes) = (notes.perhaps().iter(), notes.all().iter());
        let (covered, end) = (0, music.end());
        tempo.has_times().then_some(Self {
            tracks,
            first: *first,
            notes,
            perhaps,
            perhaps_until: 0,
            tempo,
            limit,
            covered,
            certain: true,
            lost_from: *lost_from,
            end,
        })
    }

    /// The time of the start or the end of a note. Not certain if its event is not. [`Note::level`] does not tell that: it counts
    /// both events, and that the file does not say which end belongs to which start.
    fn tick_of(&self, tick: Tick, spot: Spot) -> Tick {
        let track = spot
            .track
            .checked_sub(self.first)
            .and_then(|track| self.tracks.get(track));
        let event = track.and_then(|track| event_at(track, spot.event));
        let is_sure =
            event.is_some_and(|(event, after_end)| !after_end && event.level() <= Level::Repaired);
        Tick {
            at: tick.at,
            certain: tick.certain && is_sure,
        }
    }

    fn until(&mut self, to: Tick) -> Option<Silence> {
        if to.at <= self.covered {
            return None;
        }
        // Ends: each round takes one of `perhaps`.
        while let Some(perhaps) = self
            .perhaps
            .as_slice()
            .first()
            .filter(|perhaps| perhaps.from < to.at)
        {
            self.perhaps_until = self.perhaps_until.max(perhaps.to);
            self.perhaps.next();
        }
        let length = self.tempo.time_between(self.covered, to.at);
        let certain = self.certain
            && to.certain
            && self.perhaps_until <= self.covered
            && self.tempo.is_certain_at(to.at)
            && self.lost_from.is_none_or(|from| to.at <= from);
        length
            .is_none_or(|length| length > self.limit)
            .then_some(Silence {
                from: self.covered,
                to: to.at,
                length,
                certain,
            })
    }
}

impl Iterator for Silences<'_> {
    type Item = Silence;

    // Ends: each silence takes a note, and the last one takes `end`.
    fn next(&mut self) -> Option<Silence> {
        // Ends: each round takes a note.
        while let Some(note) = self.notes.next() {
            let silence = self.until(self.tick_of(note.start, note.spot));
            let end = note.end.map(|end| self.tick_of(end.tick, end.spot));
            self.covered = self
                .covered
                .max(note.start.at)
                .max(end.map_or(0, |end| end.at));
            self.certain &= end.is_some_and(|end| end.certain);
            if silence.is_some() {
                return silence;
            }
        }
        let end = self.end.take()?;
        self.until(end)
    }

    fn count(self) -> usize {
        count_of(self)
    }
}
