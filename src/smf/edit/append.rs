//! One file after another.

use alloc::vec::Vec;

use super::{
    EditError, Inexact, copy_at, copy_chunks, end_of, format::Used, is_key_signature, is_text,
    lyrics_stay, meter_of, new_event, not_remade, order::channels_of, tempo_of, transform::Scale,
};
use crate::{
    mem::{self, OutOfMemory},
    message::{ChannelKind, ChannelMessage},
    music::{
        self,
        texts::{parted, placed_lyrics},
        time::{BarMap, OpenBar, beats_at_least, begins_bar, bridge_meter},
    },
    numbered::Numbering,
    smf::{
        Chunk, Division, Event, Format, Meta, Smf, Tempo, Tick, TimeSignature, Track, What, held,
        pairs::{self, Ends, Paired, Spot, entry},
        remake::{Holds, NewTrack, NewTracks, NoteStart, end_event, notes_now, put},
        texts::{hangs_on_code_set, keep_lyrics},
        write::{
            At, Change, ChangeKind, EventPlace, LeftOut, MOST_TRACKS, Opening, is_end, is_sent,
        },
    },
};

/// A plain list of the places.
fn places(spots: &[Spot]) -> Result<Vec<EventPlace>, OutOfMemory> {
    let mut places = Vec::new();
    mem::reserve_exact(&mut places, spots.len())?;
    for spot in spots {
        mem::push(&mut places, spot.place)?;
    }
    Ok(places)
}

impl Smf {
    /// Puts another file after this one. `next` starts where the longest track of this file ends.
    ///
    /// Both files must have the same format. Tracks with the same number are joined; in format 2 the tracks of `next` are added
    /// after those of this file instead. The times of `next` are converted to the division of this file; `inexact` says what to
    /// do if that is not exact.
    ///
    /// **Settings that this file leaves on a channel, such as the volume or a pressed pedal, also apply to `next`.** They are not
    /// reset; [`ChangeKind::StateStays`] names the notes concerned. What System Exclusive messages have set is not known, so it
    /// is not listed.
    ///
    /// **Refused** are:
    ///
    /// - [`EditError::WrongFormat`], [`EditError::WrongDivision`]: the formats differ or are unknown, or one file counts ticks in
    ///   a quarter note and the other in a frame.
    /// - [`EditError::NextUnsettled`]: something in `next` is uncertain or out of order.
    /// - [`EditError::NotExact`]: a time of `next` would have to be rounded, and `inexact` is [`Inexact::Refuse`].
    /// - [`EditError::OpenNotes`]: a note of this file has no end (outside format 2).
    /// - [`EditError::NotesWouldChange`], [`EditError::NextNotesWouldChange`]: a note of this file, or of `next`, would end at
    ///   another time.
    /// - [`EditError::OrderWouldChange`]: an event of this file at the tick where the two meet would be played too late.
    /// - [`EditError::SeveralPorts`]: two tracks to be joined play on different devices (outside format 2).
    /// - [`EditError::TooManyTracks`], [`EditError::TimeTooLarge`], and [lyrics](crate::smf::edit#lyrics) whose meaning cannot be
    ///   kept.
    ///
    /// **In the list all places count in `next`:**
    ///
    /// - [`ChangeKind::StateWritten`] at [`At::File`]: `next` states no tempo or no time signature at its start, so the default
    ///   was written there (120 quarter notes a minute or 4/4, adjusting the numerator if `next`'s first time signature is 4/4 inside
    ///   its first bar, or adding a second bridging time signature at the last bar line before it if later); or this file ended
    ///   mid-bar in the same time signature as `next`, so its final incomplete bar got another numerator to start a fresh bar.
    /// - [`ChangeKind::StateStays`]: the first note of `next` on a channel, if something that this file has set there still
    ///   applies to it.
    /// - [`ChangeKind::Moved`]: a copyright, now at the start of the first track, or the name or device name of a new track, now
    ///   at its start.
    /// - [`ChangeKind::SurplusLeftOut`]: surplus header bytes of `next`.
    /// - [`ChangeKind::LeftOut`]: the names of joined tracks, sequence numbers, SMPTE offsets, the blocks of a `.rmi`, and a
    ///   device name that the track states already or for which it plays nothing.
    /// - [`ChangeKind::OrderChanged`]: a chunk that was before or between the tracks of `next` now comes after all tracks; or a
    ///   text or key signature is now read before one of this file at the same tick, which is in a later track; or rounding
    ///   brought an event to the same tick as one in a later track that it came after.
    /// - [`ChangeKind::Rounded`]: a time that was not exact.
    ///
    /// The guessed encoding of texts other than lyrics can change in the joined file. To prevent it, call
    /// [`Smf::confirm_encoding`] on each file first.
    ///
    /// Each call copies this file, so joining very many files one by one takes a time that grows with the square of their number.
    /// Join them in pairs, then the pairs, and so on.
    #[must_use = "the list says what was changed"]
    pub fn append(&mut self, next: &Self, inexact: Inexact) -> Result<Vec<Change>, EditError> {
        if !hangs_on_code_set(self) && !hangs_on_code_set(next) {
            return self.put_behind(next, inexact);
        }
        let on_copy = |next: &Self| {
            let mut copy = self.try_clone()?;
            let changes = copy.put_behind(next, inexact)?;
            Ok((copy, changes))
        };
        let (made, changes) = keep_lyrics(&[self, next], next, |_| true, on_copy)?;
        *self = made;
        Ok(changes)
    }

    /// [`Smf::append`] without checking the lyrics.
    fn put_behind(&mut self, next: &Self, inexact: Inexact) -> Result<Vec<Change>, EditError> {
        // In steps, so that not all of them stand on the stack at one time.
        let mut joining = self.can_join(next, inexact)?;
        if joining.joins {
            self.lyrics_stay_apart(next)?;
            joining.state_stays(self, next)?;
        }
        self.join(next, joining)
    }

    /// Whether the next file can come after this one, and what is known of that beforehand.
    fn can_join(&self, next: &Self, inexact: Inexact) -> Result<Joining, EditError> {
        if self.format != next.format || matches!(self.format, Format::Other(_)) {
            return Err(EditError::WrongFormat);
        }
        self.ready()?;
        let (mut unsettled, unordered) = next.unready()?;
        for place in unordered {
            mem::push(&mut unsettled, At::Event(place))?;
        }
        if !unsettled.is_empty() {
            mem::sort_by_key(&mut unsettled, |at| *at)?;
            // An event can be both uncertain and out of order.
            let mut before = None;
            unsettled.retain(|at| before.replace(*at) != Some(*at));
            return Err(EditError::NextUnsettled(unsettled));
        }
        let scale = Scale::new(next.division, self.division)?;
        let mut changes = Vec::new();
        if let Some(scale) = scale {
            scale
                .check(next, inexact, &mut changes)
                .map_err(|error| match error {
                    EditError::NotesWouldChange(places) => EditError::NextNotesWouldChange(places),
                    other => other,
                })?;
        }
        if !next.header_surplus.is_empty() {
            mem::push(
                &mut changes,
                Change {
                    at: At::File,
                    kind: ChangeKind::SurplusLeftOut,
                },
            )?;
        }
        for (block, _) in next.riff.iter().flatten().numbered() {
            mem::push(
                &mut changes,
                Change {
                    at: At::RiffBlock(block),
                    kind: ChangeKind::LeftOut(LeftOut::NothingToName),
                },
            )?;
        }

        let joins = self.format != Format::Patterns && !self.tracks.is_empty();
        // Lists in memory, far below the largest number.
        let tracks = if joins {
            next.tracks.len().max(self.tracks.len())
        } else {
            self.tracks.len().saturating_add(next.tracks.len())
        };
        if tracks > MOST_TRACKS {
            return Err(EditError::TooManyTracks);
        }
        let mut chunks = copy_chunks(&next.chunks)?;
        for (number, chunk) in chunks.iter_mut().numbered() {
            if joins
                && usize::try_from(chunk.after_tracks).is_ok_and(|after| after < next.tracks.len())
            {
                mem::push(
                    &mut changes,
                    Change {
                        at: At::Chunk(number),
                        kind: ChangeKind::OrderChanged,
                    },
                )?;
            }
            chunk.after_tracks = if joins {
                u32::try_from(tracks).unwrap_or(u32::MAX)
            } else {
                // At most 65535, as checked above; a larger number means behind all tracks, as the largest does.
                chunk
                    .after_tracks
                    .saturating_add(u32::try_from(self.tracks.len()).unwrap_or(u32::MAX))
            };
        }
        if joins {
            let open = pairs::open_notes(self)?;
            if !open.is_empty() {
                return Err(EditError::OpenNotes(places(&open)?));
            }
        }
        Ok(Joining {
            joins,
            scale,
            tracks,
            chunks,
            changes,
        })
    }

    /// Puts the tracks and chunks of the next file after those of this one.
    fn join(&mut self, next: &Self, joining: Joining) -> Result<Vec<Change>, EditError> {
        let Joining {
            joins,
            scale,
            tracks,
            chunks,
            mut changes,
        } = joining;
        let start = if joins {
            self.tracks
                .iter()
                .map(|track| end_of(&track.events))
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        let bars = if joins {
            plan_bars(self, next, start, scale)?
        } else {
            BarBridge::default()
        };
        if bars.bridge.is_some() {
            mem::push(
                &mut changes,
                Change {
                    at: At::File,
                    kind: ChangeKind::StateWritten,
                },
            )?;
        }
        if bars.next_bridge.is_some() {
            mem::push(
                &mut changes,
                Change {
                    at: At::File,
                    kind: ChangeKind::StateWritten,
                },
            )?;
        }
        let mut loose = Vec::new();
        pairs::pair(self, |paired| match paired {
            Paired::LooseEnd(end) => mem::push(&mut loose, end.place),
            _ => Ok(()),
        })?;
        mem::sort_by_key(&mut loose, |place| *place)?;
        let (sent, late) = (Vec::new(), Vec::new());
        let has_first = !self.tracks.is_empty();
        let last = [
            last_with(&self.tracks, start, is_text),
            last_with(&self.tracks, start, is_key_signature),
        ];
        let mut behind = Behind {
            next,
            scale,
            start,
            joins,
            has_first,
            last,
            loose,
            sent,
            beats: [false; 2],
            late,
            changes,
            bars,
        };
        let (mut new, mut others) = (Vec::new(), Vec::new());
        mem::reserve_exact(&mut new, tracks)?;
        let mut next_tracks = next.tracks.iter().numbered();
        for (track, own) in self.tracks.iter().numbered() {
            let content = if joins { next_tracks.next() } else { None };
            let used = Used::of(&own.events);
            if content.is_some_and(|(_, content)| !used.goes_on_with(&Used::of(&content.events))) {
                mem::push(&mut others, track)?;
            }
            mem::push(&mut new, behind.track(track, Some((own, used)), content)?)?;
        }
        for content in next_tracks {
            let track = behind.track(new.len(), None, Some(content))?;
            mem::push(&mut new, track)?;
        }
        let Behind {
            late, mut changes, ..
        } = behind;
        if !others.is_empty() {
            return Err(EditError::SeveralPorts(others));
        }
        if !late.is_empty() {
            return Err(EditError::OrderWouldChange(late));
        }
        self.notes_stay(&new, &Ends::of(self)?)?;
        self.next_notes_stay(next, &new, scale, start)?;
        mem::sort_by_key(&mut changes, |change| change.at)?;
        // Rounding can turn an event round among those of `next`, and joining among those of this file.
        let mut turned = None;
        changes.retain(|change| {
            change.kind != ChangeKind::OrderChanged || turned.replace(change.at) != Some(change.at)
        });
        mem::reserve(&mut self.chunks, chunks.len())?;
        let before = self.tracks.len();
        put(&mut self.tracks, new)?;
        // What stood behind all tracks of this file stays behind all of them.
        for chunk in self.chunks.iter_mut().filter(|_| joins) {
            if usize::try_from(chunk.after_tracks).is_ok_and(|after| after >= before) {
                chunk.after_tracks = u32::try_from(tracks).unwrap_or(u32::MAX);
            }
        }
        // There is room for them.
        for chunk in chunks {
            mem::push(&mut self.chunks, chunk)?;
        }
        Ok(changes)
    }

    /// Refuses tracks in which a note of the next file, which begins at `start`, would end at another time than it did there.
    fn next_notes_stay(
        &self,
        next: &Self,
        new: &NewTracks,
        scale: Option<Scale>,
        start: u64,
    ) -> Result<(), EditError> {
        let ends = Ends::of(next)?;
        let end_of = |note| {
            Some(
                start.saturating_add(
                    ends.at(note)
                        .map(|end| scale.map_or(end, |scale| scale.checked_tick(end)))?,
                ),
            )
        };
        let mut lost = Vec::new();
        notes_now(self, new, |note, end| match note {
            NoteStart::Next(note) if end_of(note) != end => mem::push(&mut lost, note),
            _ => Ok(()),
        })?;
        if lost.is_empty() {
            return Ok(());
        }
        mem::sort_by_key(&mut lost, |note| *note)?;
        Err(EditError::NextNotesWouldChange(lost))
    }

    /// Refuses to append a file if a bracket that is not closed in a track of this file would reach into it.
    fn lyrics_stay_apart(&self, next: &Self) -> Result<(), EditError> {
        if !self.has_brackets() {
            return Ok(());
        }
        let mut lyrics = placed_lyrics(self)?;
        let before = self.tracks.len();
        // Counts in memory, here and below.
        for mut lyric in placed_lyrics(next)? {
            lyric.spot.track = lyric.spot.track.saturating_add(before);
            mem::push(&mut lyrics, lyric)?;
        }
        let events = |track: usize| self.tracks.get(track).map_or(0, |track| track.events.len());
        let mut parted = parted(lyrics, |_, lyric| {
            let music::Spot { track, event } = lyric.spot;
            let behind = track.checked_sub(before).map(|track| music::Spot {
                track,
                event: events(track).saturating_add(event),
            });
            behind.or(Some(lyric.spot))
        })?;
        // The lyric with the bracket is always among them.
        parted.retain(|spot| spot.track < before);
        lyrics_stay(&parted)
    }
}

/// A file that is being put after another one.
struct Behind<'a> {
    next: &'a Smf,
    scale: Option<Scale>,
    /// Where it begins.
    start: u64,
    /// Whether its tracks continue those of the first file, and whether that has a track.
    joins: bool,
    has_first: bool,
    /// The last track of the first file that has a text at its end, and the last that has a key signature there.
    last: [usize; 2],
    /// The note ends of the first file that end no note.
    loose: Vec<EventPlace>,
    /// By port and channel: whether the tracks so far send something there at the start of the next file, whether they send a
    /// pedal, whether the start of a note, and whether a controller 88 that waits for its note. Then whether they set a tempo, and
    /// a time signature.
    sent: Vec<[bool; 4]>,
    beats: [bool; 2],
    /// What the first file has at that tick in a later track, and what would therefore come too late.
    late: Vec<EventPlace>,
    changes: Vec<Change>,
    /// Planned bar-preserving time signatures across the join.
    bars: BarBridge,
}

impl<'a> Behind<'a> {
    /// Where a time of the next file is in the whole.
    fn time(&self, tick: u64) -> Result<u64, EditError> {
        let tick = match self.scale {
            Some(scale) => scale.tick(tick)?.0,
            None => tick,
        };
        self.start
            .checked_add(tick)
            .filter(|tick| *tick <= Tick::MAX)
            .ok_or(EditError::TimeTooLarge)
    }

    /// The track with this number: the events of the first file, whose track comes with what it uses, and after them those of the
    /// next one, whose track comes with its own number. `None` if it stays as it is.
    fn track(
        &mut self,
        number: usize,
        own: Option<(&Track, Used<'_>)>,
        content: Option<(usize, &'a Track)>,
    ) -> Result<Option<NewTrack>, EditError> {
        let used = own.map(|(_, used)| used);
        let front = self.front(number, used, content)?;
        if !self.joins && content.is_none() && front.is_empty() {
            return Ok(None);
        }

        let own_events = own
            .map(|(own, _)| own.events.as_slice())
            .unwrap_or_default();
        let next_events = content
            .map(|(_, content)| content.events.as_slice())
            .unwrap_or_default();
        let mut made = NewTrack::default();
        mem::reserve_exact(
            &mut made.events,
            own_events.len().saturating_add(next_events.len()),
        )?;
        self.add_all_own(&mut made, number, own_events, front)?;
        if number == 0 && self.joins {
            self.defaults(&mut made)?;
        }
        if let Some((from, content)) = content {
            self.add_next(&mut made, number, used, from, &content.events)?;
        }
        if number == 0 && self.joins {
            if let Some(bridge) = self.bars.bridge.filter(|bridge| !bridge.has_at_tick) {
                insert_meter(&mut made.events, bridge.tick, bridge.meter)?;
            }
            if let Some((tick, meter)) = self.bars.next_bridge {
                insert_meter(&mut made.events, tick, meter)?;
            }
        }

        let end = |events: &[Event]| {
            events
                .last()
                .filter(|last| is_end(&last.what))
                .map(|end| end.tick().at)
        };
        let ends = [
            end(own_events),
            end(next_events).map(|end| self.time(end)).transpose()?,
        ];
        let old = own_events.last().filter(|last| is_end(&last.what));
        let last = end_of(&made.events);
        if let Some(end) =
            end_event(old, ends.into_iter().flatten().max(), last).map_err(not_remade)?
        {
            mem::push(&mut made.events, end)?;
        }
        Ok(Some(made))
    }

    /// What becomes of an event of the next file that names something: it goes to a start, or is left out. `None` for all others.
    /// `own` is what the track of the first file uses, if there is one.
    fn becomes(&self, what: &What, own: Option<Used<'_>>) -> Option<Option<LeftOut>> {
        match Opening::of(what)? {
            Opening::Copyright => self.has_first.then_some(None),
            _ if !self.joins => None,
            Opening::Number | Opening::Offset => Some(Some(LeftOut::NothingToName)),
            Opening::Name if own.is_some() => Some(Some(LeftOut::NothingToName)),
            // It has its device: it is the same, or nothing here is for another one.
            Opening::Device if own.is_some_and(|own| own.is_bound()) => {
                let is_same = matches!(what, What::Text(_, name) if own.and_then(|own| own.device) == Some(name.as_slice()));
                Some(Some(if is_same {
                    LeftOut::Repeated
                } else {
                    LeftOut::NothingToName
                }))
            }
            Opening::Name | Opening::Device => Some(None),
        }
    }

    /// What goes from the next file to the start of a track.
    fn front(
        &mut self,
        number: usize,
        own: Option<Used<'_>>,
        content: Option<(usize, &'a Track)>,
    ) -> Result<Vec<(&'a Event, Holds, At)>, OutOfMemory> {
        let mut front = Vec::new();
        let next = self.next;
        for (track, content) in next
            .tracks
            .iter()
            .numbered()
            .filter(|_| number == 0 && self.has_first)
        {
            let mut holds = Holds::default();
            for (event, content) in content.events.iter().numbered() {
                let held = holds.step(&content.what);
                if Opening::of(&content.what) == Some(Opening::Copyright) {
                    let at = At::Event(EventPlace { track, event });
                    mem::push(&mut front, (content, held, at))?;
                    mem::push(
                        &mut self.changes,
                        Change {
                            at,
                            kind: ChangeKind::Moved { track: 0, tick: 0 },
                        },
                    )?;
                }
            }
        }
        let Some((from, content)) = content else {
            return Ok(front);
        };
        let (mut holds, mut sent) = (Holds::default(), false);
        for (event, content) in content.events.iter().numbered() {
            let held = holds.step(&content.what);
            sent |= is_sent(&content.what);
            if self.becomes(&content.what, own) == Some(None)
                && Opening::of(&content.what) != Some(Opening::Copyright)
            {
                let at = At::Event(EventPlace { track: from, event });
                mem::push(&mut front, (content, held, at))?;
                if own.is_some() || sent || content.tick().at > 0 {
                    mem::push(
                        &mut self.changes,
                        Change {
                            at,
                            kind: ChangeKind::Moved {
                                track: number,
                                tick: 0,
                            },
                        },
                    )?;
                }
            }
        }
        Ok(front)
    }

    /// Adds the events of the first file, and `front` at the start, behind the copyright.
    fn add_all_own(
        &mut self,
        made: &mut NewTrack,
        number: usize,
        own_events: &[Event],
        front: Vec<(&Event, Holds, At)>,
    ) -> Result<(), EditError> {
        let mut holds = Holds::default();
        let is_first = |event: &Event| {
            event.tick().at == 0 && Opening::of(&event.what) == Some(Opening::Copyright)
        };
        let mut own_ones = own_events.iter().numbered().peekable();
        // Ends: each round takes an event out of `own_ones`.
        while let Some((event, content)) = own_ones.next_if(|(_, event)| is_first(event)) {
            self.add_own(
                made,
                &mut holds,
                EventPlace {
                    track: number,
                    event,
                },
                content,
            )?;
        }
        for (event, held, at) in front {
            made.add(
                copy_at(event, 0)?,
                held,
                at,
                NoteStart::Free,
                &mut self.changes,
            )?;
        }
        for (event, content) in own_ones {
            self.add_own(
                made,
                &mut holds,
                EventPlace {
                    track: number,
                    event,
                },
                content,
            )?;
        }
        Ok(())
    }

    /// Adds the events of the next file from its track `from`, without its end and without what goes to a start.
    fn add_next(
        &mut self,
        made: &mut NewTrack,
        number: usize,
        own: Option<Used<'_>>,
        from: usize,
        next_events: &[Event],
    ) -> Result<(), EditError> {
        let mut holds = Holds::default();
        for (event, content) in next_events
            .iter()
            .numbered()
            .filter(|(_, event)| !is_end(&event.what))
        {
            let held = holds.step(&content.what);
            let at = At::Event(EventPlace { track: from, event });
            match self.becomes(&content.what, own) {
                Some(None) => continue,
                Some(Some(why)) => {
                    mem::push(
                        &mut self.changes,
                        Change {
                            at,
                            kind: ChangeKind::LeftOut(why),
                        },
                    )?;
                    continue;
                }
                None => {}
            }
            let time = self.time(content.tick().at)?;
            if time == self.start {
                self.remember(held.port, &content.what)?;
                let [last_text, last_key] = self.last;
                let is_first = (number < last_text && is_text(&content.what))
                    || (number < last_key && is_key_signature(&content.what));
                if self.joins && is_first {
                    mem::push(
                        &mut self.changes,
                        Change {
                            at,
                            kind: ChangeKind::OrderChanged,
                        },
                    )?;
                }
            }
            let start = NoteStart::Next(EventPlace { track: from, event });
            made.add(copy_at(content, time)?, held, at, start, &mut self.changes)?;
        }
        Ok(())
    }

    /// Adds an event of the first file as it was.
    fn add_own(
        &mut self,
        made: &mut NewTrack,
        holds: &mut Holds,
        place: EventPlace,
        event: &Event,
    ) -> Result<(), EditError> {
        let held = holds.step(&event.what);
        if is_end(&event.what) {
            return Ok(());
        }
        if self.joins
            && event.tick().at == self.start
            && self.is_late(held.port, place, &event.what)
        {
            mem::push(&mut self.late, place)?;
        }
        let mut copy = event.try_clone()?;
        if let Some(bridge) = self.bars.bridge
            && event.tick().at >= bridge.tick
            && event.tick().at < self.start
            && let What::Meta(Meta::TimeSignature(meter))
            | What::MetaLonger(Meta::TimeSignature(meter), _) = &mut copy.what
            && (meter.numerator, meter.denominator_power) == bridge.active
        {
            meter.numerator = bridge.meter.numerator;
        }
        Ok(made.add(
            copy,
            held,
            At::File,
            NoteStart::From(place),
            &mut self.changes,
        )?)
    }

    /// Whether an event of the first file at the joining tick would come after something in an earlier track of the next file
    /// that it must come before. The end of a note may come after everything but a pedal, which would hold the note, and a
    /// controller 88, which is for the next start or end. An end without a note only has to come before a start, since it would
    /// end that note, and before an 88.
    fn is_late(&self, port: u8, place: EventPlace, what: &What) -> bool {
        let [tempo, meter] = self.beats;
        let is_end = matches!(what, What::Channel(message) if message.is_note_end());
        let is_loose = self.loose.binary_search(&place).is_ok();
        let is_late = |[sent, pedal, note, fine]: &[bool; 4]| match (is_end, is_loose) {
            (false, _) => *sent,
            (true, false) => *pedal || *fine,
            (true, true) => *note || *fine,
        };
        (tempo && tempo_of(what).is_some())
            || (meter && meter_of(what).is_some())
            || channels_of(port, what).any(|channel| self.sent.get(channel).is_some_and(is_late))
    }

    /// Remembers what the next file sends or sets at its start.
    fn remember(&mut self, port: u8, what: &What) -> Result<(), OutOfMemory> {
        let [tempo, meter] = &mut self.beats;
        *tempo |= tempo_of(what).is_some();
        *meter |= meter_of(what).is_some();
        let is_note = matches!(what, What::Channel(message) if message.is_note_start() || message.is_note_end());
        for channel in channels_of(port, what) {
            let [sent, pedal, note, fine] = entry(&mut self.sent, channel, [false; 4])?;
            *sent = true;
            *pedal |= is_pedal(what);
            *note |= matches!(what, What::Channel(message) if message.is_note_start());
            *fine = is_fine(what) || (*fine && !is_note);
        }
        Ok(())
    }

    /// Adds the tempo and the time signature that the standard sets, if the next file states none at its start.
    fn defaults(&mut self, made: &mut NewTrack) -> Result<(), EditError> {
        let scale = self.scale;
        let is_at_0 = |event: &&Event| {
            scale.map_or(event.tick().at, |scale| scale.checked_tick(event.tick().at)) == 0
        };
        let has_tempo = self
            .next
            .tracks
            .iter()
            .flat_map(|track| track.events.iter().take_while(is_at_0))
            .any(|event| tempo_of(&event.what).is_some());
        for meta in [
            (!has_tempo).then_some(Meta::Tempo(Tempo::DEFAULT)),
            self.bars.default_meter.map(Meta::TimeSignature),
        ]
        .into_iter()
        .flatten()
        {
            let event = new_event(self.start, What::Meta(meta))?;
            self.remember(0, &event.what)?;
            made.add(
                event,
                Holds::default(),
                At::File,
                NoteStart::Free,
                &mut self.changes,
            )?;
            mem::push(
                &mut self.changes,
                Change {
                    at: At::File,
                    kind: ChangeKind::StateWritten,
                },
            )?;
        }
        Ok(())
    }
}

/// Inserts a time signature at `tick` in tick order without shifting earlier events of the same tick.
fn insert_meter(events: &mut Vec<Event>, tick: u64, meter: TimeSignature) -> Result<(), EditError> {
    let pos = events.partition_point(|event| event.tick().at <= tick);
    mem::push(
        events,
        new_event(tick, What::Meta(Meta::TimeSignature(meter)))?,
    )?;
    if let Some(tail) = events.get_mut(pos..) {
        mem::reverse(tail);
        if let Some((_, rest)) = tail.split_first_mut() {
            mem::reverse(rest);
        }
    }
    Ok(())
}

/// How bar boundaries across the join are kept exact.
#[derive(Default)]
struct BarBridge {
    default_meter: Option<TimeSignature>,
    bridge: Option<Bridge>,
    next_bridge: Option<(u64, TimeSignature)>,
}

const DEFAULT_METER: TimeSignature = TimeSignature {
    numerator: 4,
    denominator_power: 2,
    clocks_in_click: 24,
    thirty_seconds: 8,
};

#[derive(Clone, Copy)]
struct Bridge {
    tick: u64,
    meter: TimeSignature,
    active: (u8, u8),
    has_at_tick: bool,
}

/// Plans bar-preserving time signatures for joining `next` onto `own` at `start`.
fn plan_bars(
    own: &Smf,
    next: &Smf,
    start: u64,
    scale: Option<Scale>,
) -> Result<BarBridge, EditError> {
    let mut result = BarBridge {
        default_meter: None,
        bridge: None,
        next_bridge: None,
    };
    let usable = |meter: TimeSignature| match own.division {
        Division::Quarter(_) => begins_bar(own.division, meter, 0, 0),
        Division::Frames(..) | Division::Unknown(_) => {
            meter.numerator > 0 && meter.denominator_power <= 16
        }
    };
    let mut next_at_0 = None;
    let mut first_after_0: Option<(u64, TimeSignature)> = None;
    for track in &next.tracks {
        for event in &track.events {
            let Some(meter) = meter_of(&event.what) else {
                continue;
            };
            if !usable(meter) {
                continue;
            }
            let tick = match scale {
                Some(scale) => scale.tick(event.tick().at)?.0,
                None => event.tick().at,
            };
            if tick == 0 {
                next_at_0 = Some(meter);
            } else if first_after_0.is_none_or(|(best, _)| tick <= best) {
                first_after_0 = Some((tick, meter));
            }
        }
    }
    let mut default_meter = DEFAULT_METER;
    let Division::Quarter(quarter) = own.division else {
        result.default_meter = next_at_0.is_none().then_some(default_meter);
        return Ok(result);
    };
    if next_at_0.is_none()
        && let Some((gap, first)) = first_after_0
        && (first.numerator, first.denominator_power) == (4, 2)
        && let Some((last_bar, numerator)) = bridge_meter(quarter, default_meter, 0, gap, None)
    {
        if last_bar == 0 {
            default_meter.numerator = numerator;
        } else {
            let bridge_tick = start
                .checked_add(last_bar)
                .filter(|t| *t <= Tick::MAX)
                .ok_or(EditError::TimeTooLarge)?;
            result.next_bridge = Some((
                bridge_tick,
                TimeSignature {
                    numerator,
                    ..default_meter
                },
            ));
        }
    }
    result.default_meter = next_at_0.is_none().then_some(default_meter);
    if start == 0 {
        return Ok(result);
    }
    let meter_at_start = next_at_0.unwrap_or(default_meter);
    let own_bars = BarMap::of_tracks(&own.tracks, own.division)?;
    let Some(OpenBar {
        start: tick,
        origin,
        active,
        prev,
        min_beats,
    }) = own_bars.last_bar_before(start)
    else {
        return Ok(result);
    };
    if (active.numerator, active.denominator_power)
        != (meter_at_start.numerator, meter_at_start.denominator_power)
    {
        return Ok(result);
    }
    let avoid = prev
        .filter(|prev| prev.denominator_power == active.denominator_power)
        .map(|prev| prev.numerator);
    let numerator = beats_at_least(min_beats, active.numerator, avoid);
    let active_pair = (active.numerator, active.denominator_power);
    let has_at_tick = own
        .tracks
        .iter()
        .flat_map(|track| &track.events)
        .any(|event| {
            event.tick().at == tick
                && meter_of(&event.what).is_some_and(|meter| {
                    (meter.numerator, meter.denominator_power) == active_pair && usable(meter)
                })
        });
    result.bridge = Some(Bridge {
        tick,
        meter: TimeSignature {
            numerator,
            ..origin
        },
        active: active_pair,
        has_at_tick,
    });
    Ok(result)
}

/// Whether it is a pedal that holds notes: hold, sostenuto, hold 2.
const fn is_pedal(what: &What) -> bool {
    let What::Channel(ChannelMessage {
        kind: ChannelKind::Control { controller, .. },
        ..
    }) = what
    else {
        return false;
    };
    matches!(controller.get(), 64 | 66 | 69)
}

/// Whether it is controller 88, the fine part of the velocity of the next note.
const fn is_fine(what: &What) -> bool {
    matches!(what, What::Channel(ChannelMessage { kind: ChannelKind::Control { controller, .. }, .. }) if controller.get() == 88)
}

/// What is known before a file is put after another one.
struct Joining {
    /// Whether its tracks continue those of the first one. Otherwise they are added after them.
    joins: bool,
    /// How its times are scaled, if they are.
    scale: Option<Scale>,
    /// How many tracks there will be.
    tracks: usize,
    /// Its chunks, for their new places.
    chunks: Vec<Chunk>,
    changes: Vec<Change>,
}

impl Joining {
    /// Lists the notes of the next file to which something applies that the first one has left set.
    fn state_stays(&mut self, first: &Smf, next: &Smf) -> Result<(), OutOfMemory> {
        for note in held::left_set(first, next)? {
            mem::push(
                &mut self.changes,
                Change {
                    at: At::Event(note),
                    kind: ChangeKind::StateStays,
                },
            )?;
        }
        Ok(())
    }
}

/// The last track that has such an event at tick `end`, at or before which all of them end; 0 if none has.
fn last_with(tracks: &[Track], end: u64, is_one: fn(&What) -> bool) -> usize {
    let mut found = 0;
    for (number, track) in tracks.iter().numbered() {
        let mut last = track
            .events
            .iter()
            .rev()
            .take_while(|event| event.tick().at == end);
        if last.any(|event| is_one(&event.what)) {
            found = number;
        }
    }
    found
}
