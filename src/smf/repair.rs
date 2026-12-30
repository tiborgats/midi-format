//! What the reader found uncertain, damaged or without an end, accepted, ended or taken out: the functions that the table in
//! [`build`](super::build) lists.

use alloc::vec::Vec;

use super::{
    Event, Smf, Tick, Track, What,
    build::{BuildError, NewEnd, check_new, check_place, note_end},
    edit::{EditError, heeds_prefix, lyrics_stay},
    pairs::{self, Ends, Paired, PortMap, Spot},
    remake::{
        Holds, NoteStart, Pending, Rank, Source, made_anew, message_at, notes_now, put, set_marks,
    },
    write::{At, Change, ChangeKind, EventPlace, LeftOut, Opening, event_at, is_end, is_sent},
};
use crate::{
    mem::{self, OutOfMemory},
    message::ChannelKind,
    music::texts::{all_lyrics, has_brackets, parted},
    numbered::Numbering,
    report::Level,
    value::{Channel, U7},
};

/// Why notes cannot be ended, with the notes that cause it, sorted.
pub(super) enum NotEnded {
    Why(BuildError),
    /// Their ends would come between the parts of an exclusive message.
    Parting(Vec<EventPlace>),
    /// Another note would take their ends.
    Lost(Vec<EventPlace>),
}

impl From<BuildError> for NotEnded {
    fn from(error: BuildError) -> Self {
        Self::Why(error)
    }
}

impl From<OutOfMemory> for NotEnded {
    fn from(_: OutOfMemory) -> Self {
        Self::Why(BuildError::Memory)
    }
}

impl Smf {
    /// Accepts everything that reading marked as uncertain: events, their times, and the tempos ([`Smf::timing_certain`]). Only
    /// these marks are changed. Returns how many things were uncertain; a track of which something was lost counts as one if none
    /// of its events does.
    ///
    /// Damaged events stay damaged: see [`Smf::leave_out_damaged`] and [`Smf::replace`].
    #[must_use = "returns how many items were settled; use `let _ =` if unused"]
    pub fn settle(&mut self) -> usize {
        let mut settled = usize::from(!self.timing_certain);
        self.timing_certain = true;
        for track in &mut self.tracks {
            let (is_uncertain, before) = (track.found > Level::Repaired, settled);
            track.found = track.found.min(Level::Repaired);
            for event in track.events.iter_mut().chain(&mut track.after_end) {
                let (tick, level) = (event.tick(), event.level());
                if !tick.certain || level > Level::Repaired {
                    set_marks(
                        event,
                        Tick {
                            at: tick.at,
                            certain: true,
                        },
                        level.min(Level::Repaired),
                    );
                    // At most the number of events in memory.
                    settled = settled.saturating_add(1);
                }
            }
            if is_uncertain && settled == before {
                settled = settled.saturating_add(1);
            }
        }
        settled
    }

    /// Removes all events that cannot be right ([`What::Damaged`]). Each is in the list as [`LeftOut::Damaged`]. If one of them
    /// ended a MIDI Channel Prefix, that prefix now applies to what follows: [`ChangeKind::BehindPrefix`].
    #[must_use = "inspect the returned list of changes"]
    pub fn leave_out_damaged(&mut self) -> Result<Vec<Change>, OutOfMemory> {
        let is_damaged = |event: &Event| matches!(event.what, What::Damaged(..));
        let mut changes = Vec::new();
        for (track, content) in self.tracks.iter().numbered() {
            // What applies to each event now, and once the damaged ones are gone.
            let (mut was, mut now) = (Holds::default(), Holds::default());
            let events = content
                .events
                .iter()
                .numbered()
                .map(|(event, content)| (At::Event(EventPlace { track, event }), content));
            let behind = content
                .after_end
                .iter()
                .numbered()
                .map(|(event, content)| (At::AfterEnd(EventPlace { track, event }), content));
            for (at, event) in events.chain(behind) {
                let held = was.step(&event.what);
                if is_damaged(event) {
                    mem::push(
                        &mut changes,
                        Change {
                            at,
                            kind: ChangeKind::LeftOut(LeftOut::Damaged),
                        },
                    )?;
                    continue;
                }
                let left = now.step(&event.what);
                if heeds_prefix(&event.what) && held.prefix != left.prefix {
                    mem::push(
                        &mut changes,
                        Change {
                            at,
                            kind: ChangeKind::BehindPrefix,
                        },
                    )?;
                }
            }
        }
        for track in &mut self.tracks {
            track.events.retain(|event| !is_damaged(event));
            track.after_end.retain(|event| !is_damaged(event));
        }
        Ok(changes)
    }

    /// Removes the events that [`Smf::write`] refuses and that no other function settles. Each is in the list, with the reason:
    ///
    /// - [`LeftOut::Misplaced`]: the event belongs at the start of the track, but is elsewhere, and another one of its kind is
    ///   already there, for example a second track name after a note. Of two device names the second is always removed.
    /// - [`LeftOut::StatusInSysEx`]: a System Exclusive message (SysEx) contains a byte above 127.
    /// - [`LeftOut::Impossible`]: a value that the format cannot hold; only a program can have set it.
    /// - [`LeftOut::TooLong`]: more bytes than a file can state, for example the longest possible SysEx message if its end is
    ///   missing.
    ///
    /// A SysEx message in several parts is removed as a whole. If the message before it has no end, it gets one, so that a later
    /// part is not taken for its continuation: [`ChangeKind::SysExClosed`].
    ///
    /// **These stay, and `write` still refuses them:**
    ///
    /// - What [other functions settle](crate::smf::build#settle-what-reading-left-uncertain). Events after End of Track are not
    ///   checked, so take them in first.
    /// - What is wrong between two events: a channel message between the parts of a SysEx message, and an event after one with a
    ///   later time.
    /// - Texts with a wrong encoding, and every lyric, because the marks in other lyrics can depend on it.
    /// - What is wrong with the whole file, a track or a chunk, and gaps that are too long.
    ///
    /// ```
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # use midi_format::{read::{ReadOptions, read}, smf::write::WriteOptions};
    /// // A track with two names, "a" at its start and "b" one tick later.
    /// let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0E\0\xFF\x03\x01a\x01\xFF\x03\x01b\0\xFF\x2F\0";
    /// let mut smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
    /// assert!(smf.write(&WriteOptions::default()).is_err());
    /// for change in smf.leave_out_unwritable()? {
    ///     println!("{change}");
    /// }
    /// assert!(smf.write(&WriteOptions::default()).is_ok());
    /// # Ok(())
    /// # }
    /// ```
    #[must_use = "inspect the returned list of changes"]
    pub fn leave_out_unwritable(&mut self) -> Result<Vec<Change>, OutOfMemory> {
        let gone = self.with_all_parts(&self.unwritable()?)?;
        self.leave_out_these(&gone)
    }

    /// The events in `found`, sorted by place. If one is a part of an exclusive message, all parts of it are added. Each has the
    /// first reason that was given for it.
    fn with_all_parts(
        &self,
        found: &[(EventPlace, LeftOut)],
    ) -> Result<Vec<(EventPlace, LeftOut)>, OutOfMemory> {
        let mut gone = Vec::new();
        let mut found = found.iter().peekable();
        for (track, content) in self.tracks.iter().numbered() {
            let mut holds = Holds::default();
            // The parts so far of the last message, unless they are in `gone`, and why it goes.
            let (mut parts, mut goes) = (Vec::new(), None);
            for (event, content) in content.events.iter().numbered() {
                let place = EventPlace { track, event };
                let mut why = None;
                // Ends: each round takes one out of `found`.
                while let Some((_, reason)) = found.next_if(|(at, _)| *at == place) {
                    why = why.or(Some(*reason));
                }
                let held = holds.step(&content.what);
                if matches!(content.what, What::SysEx(_)) {
                    parts.clear();
                    goes = None;
                } else if !(held.open && matches!(content.what, What::Escape(_))) {
                    if let Some(why) = why {
                        mem::push(&mut gone, (place, why))?;
                    }
                    continue;
                }
                mem::push(&mut parts, place)?;
                goes = goes.or(why);
                if let Some(why) = goes {
                    for part in &parts {
                        mem::push(&mut gone, (*part, why))?;
                    }
                    parts.clear();
                }
            }
        }
        mem::sort_by_key(&mut gone, |one| one.0)?;
        Ok(gone)
    }

    /// Removes these events, sorted by place, and lists them. No other event may depend on one of them: so no channel event, and
    /// none that chooses a port or a channel.
    pub(super) fn leave_out_these(
        &mut self,
        gone: &[(EventPlace, LeftOut)],
    ) -> Result<Vec<Change>, OutOfMemory> {
        let mut changes = Vec::new();
        let is_meant = |track| {
            gone.binary_search_by_key(&track, |(place, _)| place.track)
                .is_ok()
        };
        let mut next = gone.iter().peekable();
        let new = made_anew(self, is_meant, &mut changes, |place, event, changes| {
            let Some((_, why)) = next.next_if(|(gone, _)| *gone == place) else {
                return Ok(Some(event.try_clone()?));
            };
            mem::push(
                changes,
                Change {
                    at: At::Event(place),
                    kind: ChangeKind::LeftOut(*why),
                },
            )?;
            Ok(None)
        })?;
        put(&mut self.tracks, new)?;
        Ok(changes)
    }

    /// Replaces the content of the event at a place, for example of a damaged one. Its time stays, and its level becomes
    /// [`Level::Exact`]. Returns the old content.
    ///
    /// What the format does not allow at this place is refused, as in [`Adding::event`](super::build::Adding::event); so is
    /// replacing End of Track ([`BuildError::EndOfTrack`]). In formats 0 and 1, a damaged tempo or time signature in a later track
    /// cannot be replaced in place ([`BuildError::FirstTrackOnly`]): remove it with [`Smf::leave_out_damaged`] and add the
    /// corrected event to track 0. Places after End of Track cannot be reached: call [`Smf::take_in_after_end`] first.
    pub fn replace(&mut self, place: EventPlace, what: What) -> Result<What, BuildError> {
        check_new(&what)?;
        let format = self.format;
        let events = self
            .tracks
            .get_mut(place.track)
            .map(|track| track.events.as_mut_slice())
            .unwrap_or_default();
        let event = events.get(place.event).ok_or(BuildError::NoSuchEvent)?;
        if is_end(&event.what) {
            return Err(BuildError::EndOfTrack);
        }
        let tick = event.tick();
        if let Some(opening) = check_place(format, place.track, tick.at, &what)? {
            if events
                .iter()
                .take(place.event)
                .any(|event| is_sent(&event.what))
            {
                return Err(BuildError::StartOnly);
            }
            let mut others = events
                .iter()
                .numbered()
                .filter(|(event, _)| *event != place.event);
            if opening == Opening::Device
                && others.any(|(_, event)| Opening::of(&event.what) == Some(Opening::Device))
            {
                return Err(BuildError::DeviceNamedAlready);
            }
        }
        let event = events.get_mut(place.event).ok_or(BuildError::NoSuchEvent)?;
        let before = core::mem::replace(&mut event.what, what);
        set_marks(event, tick, Level::Exact);
        Ok(before)
    }

    /// Sets the end of a note that has none: `start` is the place of its first event, `tick` the time of its end.
    ///
    /// This adds an event, so the places of all later events of the track change. For several notes use [`Smf::end_notes`], which
    /// also explains the errors and the list.
    #[must_use = "inspect the returned list of changes"]
    pub fn end_note(
        &mut self,
        start: EventPlace,
        tick: u64,
        release: Option<U7>,
    ) -> Result<Vec<Change>, BuildError> {
        self.end_notes(&[NewEnd {
            start,
            tick,
            release,
        }])
    }

    /// Sets the ends of notes that have none in their track. All places are those before the call.
    ///
    /// A file only says "this key ends", so of several notes on one key and channel the one that started first gets the first
    /// end, whichever note you meant it for. The list says when each note concerned ends now.
    ///
    /// **Refused** are a place where no note starts ([`BuildError::NoSuchEvent`], [`BuildError::NoNote`]), a note that has an end
    /// in its track or is named twice ([`BuildError::EndedAlready`]), an end before the start or above [`Tick::MAX`], a note that
    /// would lose its end to another one ([`BuildError::NotesWouldChange`]), and an end between the parts of a System Exclusive
    /// message ([`BuildError::SysExParted`]).
    ///
    /// **In the list:**
    ///
    /// - [`ChangeKind::NoteEnded`]: a named note, or another one whose end has changed.
    /// - [`ChangeKind::Moved`]: the end of another note, from another track into the track of its note, so that this note does
    ///   not take the new end.
    /// - [`LeftOut::EndWithoutNote`]: the old end of a named note, in another track.
    /// - [`ChangeKind::StateWritten`]: the port of the note was chosen again for its end, because the track has changed its port
    ///   since.
    ///
    /// A note that is ended by a message for the whole channel (controller 120, or 123 to 127) gets an end of its own there, if
    /// it would otherwise take the new one. Controller 88, the fine part of a velocity, stays where it is even if the end that it
    /// was for is gone; it then applies to the next note or note end on its channel.
    #[must_use = "inspect the returned list of changes"]
    pub fn end_notes(&mut self, ends: &[NewEnd]) -> Result<Vec<Change>, BuildError> {
        self.with_ends(ends).map_err(|error| match error {
            NotEnded::Why(error) => error,
            NotEnded::Parting(_) => BuildError::SysExParted,
            NotEnded::Lost(_) => BuildError::NotesWouldChange,
        })
    }

    /// [`Smf::end_notes`], but an error also names the notes.
    pub(super) fn with_ends(&mut self, ends: &[NewEnd]) -> Result<Vec<Change>, NotEnded> {
        let ports = PortMap::new(self)?;
        let mut all = Vec::new();
        let mut keys = Vec::new();
        for end in ends {
            mem::push(&mut keys, self.key_of(*end, &ports)?)?;
            mem::push(&mut all, *end)?;
        }
        mem::sort_by_key(&mut keys, |key| *key)?;
        mem::sort_by_key(&mut all, |end| end.start)?;

        // All notes without an end of their own in their track, with what ends them, and whether that is an end.
        let mut without: Vec<(EventPlace, Option<Spot>, bool)> = Vec::new();
        // When each note ends now.
        let mut before = Ends::default();
        pairs::pair(self, |paired| {
            before.add(&paired)?;
            match paired {
                Paired::Open(start) => mem::push(&mut without, (start.place, None, false)),
                Paired::EndedByMode { start, by } => {
                    mem::push(&mut without, (start.place, Some(by), false))
                }
                Paired::Note { start, end } if start.place.track != end.place.track => {
                    mem::push(&mut without, (start.place, Some(end), true))
                }
                Paired::Note { .. } | Paired::LooseEnd(_) => Ok(()),
            }
        })?;
        before.sort()?;
        mem::sort_by_key(&mut without, |note| note.0)?;
        let is_twice = all
            .iter()
            .zip(all.iter().skip(1))
            .any(|(one, next)| one.start == next.start);
        if is_twice
            || all.iter().any(|end| {
                without
                    .binary_search_by_key(&end.start, |note| note.0)
                    .is_err()
            })
        {
            return Err(BuildError::EndedAlready.into());
        }
        let (mut gone, mut changes) = (Vec::new(), Vec::new());
        // The ends that come from other tracks.
        let mut moved: Vec<(NewEnd, EventPlace)> = Vec::new();
        let given = all.len();
        for (start, by, is_end) in &without {
            let Some(by) = *by else { continue };
            let end = NewEnd {
                start: *start,
                tick: by.tick,
                release: None,
            };
            let is_given = all
                .get(..given)
                .is_some_and(|given| given.binary_search_by_key(start, |end| end.start).is_ok());
            if !is_given && keys.binary_search(&self.key_of(end, &ports)?).is_err() {
                continue;
            }
            if *is_end {
                mem::push(&mut gone, by.place)?;
                let kind = if is_given {
                    ChangeKind::LeftOut(LeftOut::EndWithoutNote)
                } else {
                    mem::push(&mut moved, (end, by.place))?;
                    ChangeKind::Moved {
                        track: start.track,
                        tick: by.tick,
                    }
                };
                mem::push(
                    &mut changes,
                    Change {
                        at: At::Event(by.place),
                        kind,
                    },
                )?;
            } else if !is_given {
                mem::push(&mut all, end)?;
            }
        }
        mem::sort_by_key(&mut all, |end| end.start)?;
        mem::sort_by_key(&mut gone, |place| *place)?;

        let mut new = Vec::new();
        let mut parting = Vec::new();
        let mut gone = gone.as_slice();
        let (mut ends, mut from_others) = (all.iter().peekable(), moved.iter().peekable());
        for (number, track) in self.tracks.iter().numbered() {
            let mut pending = Pending::default();
            // Ends: each round takes an end out of `ends` or out of `from_others`, or leaves.
            loop {
                let (end, message) =
                    if let Some(end) = ends.next_if(|end| end.start.track == number) {
                        (end, None)
                    } else if let Some((end, from)) =
                        from_others.next_if(|(end, _)| end.start.track == number)
                    {
                        (end, message_at(self, *from))
                    } else {
                        break;
                    };
                let (_, port, channel, key) = self.key_of(*end, &ports)?;
                let began = event_at(self, end.start).map_or(0, |start| start.tick().at);
                // Before all others at its tick, unless the note has no length; then behind them.
                let rank = if end.tick > began {
                    Rank::End
                } else {
                    Rank::Any
                };
                let what =
                    message.map_or_else(|| note_end(channel, key, end.release), What::Channel);
                pending.add(
                    end.tick,
                    rank,
                    what,
                    Source::Of(
                        At::Event(end.start),
                        Holds {
                            port,
                            ..Holds::default()
                        },
                    ),
                )?;
            }
            let stays =
                pending.is_empty() && gone.first().is_none_or(|place| place.track != number);
            let made = if stays {
                None
            } else {
                Some(pending.remake(number, &track.events, &mut gone, None, &mut changes)?)
            };
            match made {
                Some(made) if made.is_parted => {
                    mem::extend(&mut parting, &made.parting)?;
                    mem::push(&mut new, None)?;
                }
                made => mem::push(&mut new, made)?,
            }
        }
        if !parting.is_empty() {
            mem::sort_by_key(&mut parting, |place| *place)?;
            return Err(NotEnded::Parting(parting));
        }

        let mut lost = Vec::new();
        notes_now(self, &new, |start, end| {
            let NoteStart::From(place) = start else {
                return Ok(());
            };
            let is_new = all.binary_search_by_key(&place, |end| end.start).is_ok();
            match end {
                Some(tick) if is_new || before.at(place) != end => mem::push(
                    &mut changes,
                    Change {
                        at: At::Event(place),
                        kind: ChangeKind::NoteEnded { tick },
                    },
                ),
                None if is_new || before.at(place).is_some() => mem::push(&mut lost, place),
                _ => Ok(()),
            }
        })?;
        if !lost.is_empty() {
            mem::sort_by_key(&mut lost, |place| *place)?;
            return Err(NotEnded::Lost(lost));
        }
        mem::sort_by_key(&mut changes, |change| change.at)?;
        put(&mut self.tracks, new)?;
        Ok(changes)
    }

    /// The track, port, channel and key of a note that is to be ended, after a look at whether it can be.
    fn key_of(&self, end: NewEnd, ports: &PortMap) -> Result<(usize, u8, Channel, U7), BuildError> {
        let start = event_at(self, end.start).ok_or(BuildError::NoSuchEvent)?;
        let What::Channel(message) = start.what else {
            return Err(BuildError::NoNote);
        };
        let ChannelKind::NoteOn { key, velocity } = message.kind else {
            return Err(BuildError::NoNote);
        };
        if velocity == U7::MIN {
            return Err(BuildError::NoNote);
        }
        if end.tick > Tick::MAX {
            return Err(BuildError::TimeTooLarge);
        }
        if end.tick < start.tick().at {
            return Err(BuildError::EndBeforeStart);
        }
        Ok((end.start.track, ports.at(end.start), message.channel, key))
    }

    /// Moves the events after End of Track into their tracks. The end of each track moves to its last event, if that is later.
    ///
    /// Each event is in the list as [`ChangeKind::TakenIn`]; a further End of Track is left out ([`LeftOut::SecondEndOfTrack`]).
    /// If the track ends with a SysEx message that has no end, it gets one, so that an escape after End of Track does not become
    /// its next part: [`ChangeKind::SysExClosed`] at the escape.
    #[must_use = "inspect the returned list of changes"]
    pub fn take_in_after_end(&mut self) -> Result<Vec<Change>, OutOfMemory> {
        let mut changes = self.after_end(ChangeKind::TakenIn)?;
        // First room for all, then the moving, which cannot fail.
        for (number, track) in self
            .tracks
            .iter_mut()
            .numbered()
            .filter(|(_, track)| !track.after_end.is_empty())
        {
            mem::reserve(&mut track.events, track.after_end.len())?;
            if let Some((bytes, escape)) = left_open(track) {
                mem::reserve(bytes, 1)?;
                let at = At::AfterEnd(EventPlace {
                    track: number,
                    event: escape,
                });
                mem::push(
                    &mut changes,
                    Change {
                        at,
                        kind: ChangeKind::SysExClosed,
                    },
                )?;
            }
        }
        mem::sort_by_key(&mut changes, |change| change.at)?;
        for track in self
            .tracks
            .iter_mut()
            .filter(|track| !track.after_end.is_empty())
        {
            if let Some((bytes, _)) = left_open(track) {
                mem::push(bytes, 0xF7)?;
            }
            let end = if track.events.last().is_some_and(|last| is_end(&last.what)) {
                track.events.pop()
            } else {
                None
            };
            for event in core::mem::take(&mut track.after_end) {
                if !is_end(&event.what) {
                    mem::push(&mut track.events, event)?;
                }
            }
            if let Some(mut end) = end {
                let (old, level) = (end.tick(), end.level());
                let last = track.events.last().map_or(old, Event::tick);
                set_marks(
                    &mut end,
                    Tick {
                        at: old.at.max(last.at),
                        certain: old.certain && last.certain,
                    },
                    level,
                );
                mem::push(&mut track.events, end)?;
            }
        }
        Ok(changes)
    }

    /// Removes the events after End of Track. Each is in the list as [`LeftOut::BehindEndOfTrack`], a further End of Track as
    /// [`LeftOut::SecondEndOfTrack`].
    ///
    /// If one of them states the encoding of lyrics that stay, those are kept as characters ([`ChangeKind::KeptAsCharacters`]).
    /// Except for memory, only [lyrics](crate::smf::edit#lyrics) can make this fail, for example [`EditError::LyricsParted`] if a
    /// ruby goes on into a removed event.
    #[must_use = "inspect the returned list of changes"]
    pub fn leave_out_after_end(&mut self) -> Result<Vec<Change>, EditError> {
        if self
            .tracks
            .iter()
            .any(|track| !track.after_end.is_empty() && has_brackets(&track.events))
        {
            lyrics_stay(&parted(all_lyrics(self)?, |_, lyric| {
                (!lyric.after_end).then_some(lyric.spot)
            })?)?;
        }
        self.edit_with_lyrics(|smf| {
            let changes = smf.after_end(ChangeKind::LeftOut(LeftOut::BehindEndOfTrack))?;
            for track in &mut smf.tracks {
                track.after_end.clear();
            }
            Ok(changes)
        })
    }

    /// One change for each event after End of Track; a further End of Track is always left out.
    pub(crate) fn after_end(&self, kind: ChangeKind) -> Result<Vec<Change>, OutOfMemory> {
        let mut changes = Vec::new();
        for (track, content) in self.tracks.iter().numbered() {
            for (event, content) in content.after_end.iter().numbered() {
                let kind = if is_end(&content.what) {
                    ChangeKind::LeftOut(LeftOut::SecondEndOfTrack)
                } else {
                    kind
                };
                mem::push(
                    &mut changes,
                    Change {
                        at: At::AfterEnd(EventPlace { track, event }),
                        kind,
                    },
                )?;
            }
        }
        Ok(changes)
    }
}

/// The last part of the exclusive message that a track leaves open, if an escape after End of Track would become its next part, and
/// the place of that escape.
fn left_open(track: &mut Track) -> Option<(&mut Vec<u8>, usize)> {
    let is_exclusive = |event: &Event| matches!(event.what, What::SysEx(_) | What::Escape(_));
    let escape = track.after_end.iter().place_of(is_exclusive)?;
    if !matches!(track.after_end.get(escape)?.what, What::Escape(_)) {
        return None;
    }
    let mut holds = Holds::default();
    let mut part = None;
    for (event, content) in track.events.iter().numbered() {
        holds.pass(&content.what);
        if is_exclusive(content) && holds.open {
            part = Some(event);
        }
    }
    match &mut track.events.get_mut(part.filter(|_| holds.open)?)?.what {
        What::SysEx(bytes) | What::Escape(bytes) => Some((bytes, escape)),
        _ => None,
    }
}
