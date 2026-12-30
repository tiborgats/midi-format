//! A part of a file, which sounds as it did in the whole.

use alloc::vec::Vec;

use super::{
    AtEdge, Edges, EditError, Passage, copy_at, copy_chunks, is_key_signature, lyrics_stay,
    meter_of, new_event, not_remade, prefix_of, tempo_of,
};
use crate::{
    mem::{self, OutOfMemory},
    message::{ChannelKind, ChannelMessage},
    music::texts::{parted, placed_lyrics},
    numbered::{Numbering, count_of},
    smf::{
        Event, Format, Smf, Tick, Track, What,
        build::note_end,
        event::is_closed,
        held::{self, AtStart, Edge},
        pairs::{self, Ends, Paired, PortMap, Spot, port_of},
        remake::{Holds, NewTracks, Pending, Rank, Source, message_at, put},
        texts::{hangs_on_code_set, keep_lyrics},
        write::{At, Change, ChangeKind, EventPlace, LeftOut, Opening, is_end, take},
    },
    value::ordered,
};

impl Smf {
    /// Copies the part from tick `from` up to `to` into a new file; what is exactly at `to` is not in it. This file stays as it
    /// is. `edges` says whether a note that sounds across the start or the end is cut there or left out.
    ///
    /// **The passage sounds as it did in the whole file.** What was set before `from` is written at its start: tempo, time
    /// signature, the port and channel prefix of each track, and each track's latest key signature (separately for unprefixed and
    /// each channel prefix; unprefixed is written first); for each channel the program with its bank, controllers and pedals,
    /// parameters, pitch bend and pressure, in the first track that sends something on that channel. Names, copyright and device
    /// names are kept. Bar counting restarts at bar 1 at tick 0 of the passage.
    ///
    /// **Refused** are:
    ///
    /// - [`EditError::WrongRange`]: `to` is not after `from`.
    /// - [`EditError::TimeTooLarge`]: `to - from` exceeds [`Tick::MAX`](crate::smf::Tick::MAX).
    /// - [`EditError::OpenNotes`]: a note that starts before `to` has no end.
    /// - [`EditError::NotesWouldChange`]: a note would end at another time than it should.
    /// - [Lyrics](crate::smf::edit#lyrics) whose meaning cannot be kept.
    ///
    /// **In the list:**
    ///
    /// - [`ChangeKind::NoteBegunLater`], [`ChangeKind::NoteEnded`]: a note was cut at the start or at the end.
    /// - [`ChangeKind::StateWritten`]: a channel message (or channel prefix for a carried key signature) was written at the start,
    ///   for a track or for a single note. A note that is cut at the start gets its own program if another one was chosen later,
    ///   the fine part of its velocity (controller 88), and the pressure on its key.
    /// - [`ChangeKind::SurplusLeftOut`]: surplus header bytes of the file.
    /// - [`LeftOut::OverEdge`], for:
    ///   - notes across an edge, if `edges` says so;
    ///   - System Exclusive messages with parts on both sides of an edge;
    ///   - System Exclusive messages and escapes before the start, because it is not known what they have set;
    ///   - notes that ended before the start and sound on only because of a pedal (controller 64, 66 or 69);
    ///   - controllers 84 and 88, which are for one note, if that note is not in the passage, or if another note would now take
    ///     them;
    ///   - steps of a parameter (controllers 96 and 97), if its value is not known.
    /// - [`LeftOut::NothingToName`]: an SMPTE offset, which would be wrong for a later start.
    /// - [`ChangeKind::OrderChanged`]: a note that is cut at the start now comes after something that it came before (what an
    ///   earlier track sends exactly at the start, the sostenuto pedal, or a program change if the note's own program is not
    ///   known); or a carried key signature changed order when unprefixed keys were written before channel-prefixed ones.
    pub fn passage(&self, from: u64, to: u64, edges: Edges) -> Result<Passage, EditError> {
        let cut = |smf: &Self| {
            let mut made = (Self::empty(smf.format, smf.division), Vec::new());
            smf.cut_out(from, to, edges, &mut made.0, &mut made.1)?;
            Ok(made)
        };
        let made = if hangs_on_code_set(self) {
            keep_lyrics(&[self], self, |tick| (from..to).contains(&tick), cut)
        } else {
            cut(self)
        };
        made.map(|(smf, changes)| Passage { smf, changes })
    }

    /// [`Smf::passage`] without checking the lyrics. The new file and the list of changes go into `made` and `changes`.
    fn cut_out(
        &self,
        from: u64,
        to: u64,
        edges: Edges,
        made: &mut Self,
        changes: &mut Vec<Change>,
    ) -> Result<(), EditError> {
        // Each step apart, so that not all of them stand on the stack at one time.
        self.ready()?;
        let length = to
            .checked_sub(from)
            .filter(|length| *length > 0)
            .ok_or(EditError::WrongRange)?;
        if length > Tick::MAX {
            return Err(EditError::TimeTooLarge);
        }
        self.lyrics_stay_whole(from, to)?;
        let mut cut = Cut {
            from,
            to,
            length,
            edges,
            ports: PortMap::new(self)?,
            gone: Vec::new(),
            over: Vec::new(),
            new: Vec::new(),
            open: Vec::new(),
            ends: Ends::default(),
            changes: Vec::new(),
        };
        self.look_at_edges(&mut cut)?;
        cut.controllers(self)?;
        // In two steps, so that not all of it stands on the stack at one time.
        let held = cut.at_start(self)?;
        cut.state(held)?;
        let tracks = self.cut_tracks(&mut cut)?;
        self.notes_stay(&tracks, &cut.ends)?;
        mem::sort_by_key(&mut cut.changes, |change| change.at)?;
        made.chunks = copy_chunks(&self.chunks)?;
        made.riff = self.riff.as_deref().map(copy_chunks).transpose()?;
        put(&mut made.tracks, tracks)?;
        *changes = cut.changes;
        Ok(())
    }

    /// Refuses a passage at whose edges a ruby or a detail of the song would be cut in two.
    fn lyrics_stay_whole(&self, from: u64, to: u64) -> Result<(), EditError> {
        if !self.has_brackets() {
            return Ok(());
        }
        lyrics_stay(&parted(placed_lyrics(self)?, |_, lyric| {
            (from..to).contains(&lyric.tick.at).then_some(lyric.spot)
        })?)
    }

    /// Finds out what has to be done at the edges.
    fn look_at_edges(&self, cut: &mut Cut) -> Result<(), EditError> {
        if !self.header_surplus.is_empty() {
            mem::push(
                &mut cut.changes,
                Change {
                    at: At::File,
                    kind: ChangeKind::SurplusLeftOut,
                },
            )?;
        }
        pairs::pair(self, |paired| cut.note(self, paired))?;
        if !cut.open.is_empty() {
            mem::sort_by_key(&mut cut.open, |place| *place)?;
            return Err(EditError::OpenNotes(core::mem::take(&mut cut.open)));
        }
        for (track, content) in self.tracks.iter().numbered() {
            cut.exclusive(track, &content.events)?;
        }
        mem::sort_by_key(&mut cut.gone, |place| *place)?;
        mem::sort_by_key(&mut cut.over, |note| *note)?;
        Ok(cut.ends.sort()?)
    }

    /// Makes the tracks between the edges.
    fn cut_tracks(&self, cut: &mut Cut) -> Result<NewTracks, EditError> {
        let Cut { from, length, .. } = *cut;
        let mut tracks = Vec::new();
        mem::reserve_exact(&mut tracks, self.tracks.len())?;
        let (gone, new) = (
            core::mem::take(&mut cut.gone),
            core::mem::take(&mut cut.new),
        );
        let (mut gone, mut new) = (gone.as_slice(), new.as_slice());
        let [tempo, meter] = held_beats(&self.tracks, from);
        // For the first track.
        let mut beats_of_all = Some([tempo, meter]);
        for (track, content) in self.tracks.iter().numbered() {
            let mut pending = Pending::default();
            let beats = if self.format == Format::Patterns {
                held_beats(core::slice::from_ref(content), from)
            } else {
                beats_of_all.take().unwrap_or([None; 2])
            };
            for event in beats.into_iter().flatten() {
                pending.add_event(Rank::State, copy_at(event, 0)?, Source::Here)?;
            }
            let mut latest_key = 0_usize;
            for (place, prefix, event) in held_keys(track, content, from) {
                if place.event < latest_key {
                    mem::push(
                        &mut cut.changes,
                        Change {
                            at: At::Event(place),
                            kind: ChangeKind::OrderChanged,
                        },
                    )?;
                }
                latest_key = latest_key.max(place.event);
                let source = Source::Of(
                    At::Event(place),
                    Holds {
                        prefix,
                        ..Holds::default()
                    },
                );
                pending.add_event(Rank::State, copy_at(event, 0)?, source)?;
            }
            // The messages are sorted by their tracks.
            let (own, others) = new
                .split_at_checked(new.partition_point(|new| new.track == track))
                .unwrap_or_default();
            new = others;
            cut.take_over(track, &content.events, &mut gone, own, &mut pending)?;
            let made = pending
                .remake(
                    track,
                    &[],
                    &mut [].as_slice(),
                    Some(length),
                    &mut cut.changes,
                )
                .map_err(not_remade)?;
            mem::push(&mut tracks, Some(made))?;
        }
        Ok(tracks)
    }
}

/// The last tempo and time signature of these tracks before a tick, unless there is another exactly at it.
fn held_beats(tracks: &[Track], from: u64) -> [Option<&Event>; 2] {
    let mut held: [Option<&Event>; 2] = [None; 2];
    for event in tracks.iter().flat_map(|track| {
        track
            .events
            .iter()
            .take_while(|event| event.tick().at <= from)
    }) {
        let [tempo, meter] = &mut held;
        let held = match &event.what {
            what if tempo_of(what).is_some() => tempo,
            what if meter_of(what).is_some() => meter,
            _ => continue,
        };
        // Of two at one tick that of the later track counts, and in a track the later one.
        if held.is_none_or(|held| held.tick().at <= event.tick().at) {
            *held = Some(event);
        }
    }
    held.map(|held| held.filter(|event| event.tick().at < from))
}

/// The last key signature of `track` before `from` for no prefix and for each channel prefix, unless another with the same
/// prefix stands exactly at `from`. Returned with the unprefixed key signature first, then the channel-prefixed ones in their
/// original event order.
fn held_keys(track: usize, content: &Track, from: u64) -> HeldKeys<'_> {
    let mut holds = Holds::default();
    let mut unprefixed = None;
    let mut prefixed = [None; 16];
    for (index, event) in content
        .events
        .iter()
        .numbered()
        .take_while(|(_, event)| event.tick().at <= from)
    {
        let state = holds.step(&event.what);
        if is_key_signature(&event.what) {
            match state.prefix {
                None => unprefixed = Some((index, event)),
                Some(ch) => {
                    if let Some(entry) = prefixed.get_mut(usize::from(ch.get())) {
                        *entry = Some((index, event));
                    }
                }
            }
        }
    }
    unprefixed = unprefixed.filter(|(_, event)| event.tick().at < from);
    for entry in &mut prefixed {
        *entry = entry.filter(|(_, event)| event.tick().at < from);
    }
    HeldKeys {
        track,
        unprefixed,
        prefixed,
    }
}

struct HeldKeys<'a> {
    track: usize,
    unprefixed: Option<(usize, &'a Event)>,
    prefixed: [Option<(usize, &'a Event)>; 16],
}

impl<'a> Iterator for HeldKeys<'a> {
    type Item = (EventPlace, Option<crate::value::Channel>, &'a Event);

    // Ends: each call takes one of at most 17 stored entries.
    fn next(&mut self) -> Option<Self::Item> {
        if let Some((event_index, event)) = self.unprefixed.take() {
            return Some((
                EventPlace {
                    track: self.track,
                    event: event_index,
                },
                None,
                event,
            ));
        }
        let mut best: Option<(usize, usize)> = None;
        for (slot, entry) in self.prefixed.iter().numbered() {
            if let Some((event_index, _)) = *entry
                && best.is_none_or(|(_, best_index)| event_index < best_index)
            {
                best = Some((slot, event_index));
            }
        }
        let (slot, _) = best?;
        let (event_index, event) = self.prefixed.get_mut(slot)?.take()?;
        let prefix = u8::try_from(slot).ok().and_then(crate::value::Channel::new);
        Some((
            EventPlace {
                track: self.track,
                event: event_index,
            },
            prefix,
            event,
        ))
    }

    fn count(self) -> usize {
        count_of(self)
    }
}

/// The order of what is sent for a note that is cut at the start.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::smf) enum Turn {
    Before,
    Itself,
    Behind,
}

ordered!(Turn, |one| one.number());

impl Turn {
    const fn number(self) -> u8 {
        match self {
            Self::Before => 0,
            Self::Itself => 1,
            Self::Behind => 2,
        }
    }
}

/// A channel message that a passage gets in addition to those that are in it.
#[derive(Clone, Copy)]
pub(in crate::smf) struct NewMessage {
    pub track: usize,
    pub tick: u64,
    pub rank: Rank,
    /// What it is listed for.
    pub at: At,
    pub turn: Turn,
    /// For the end of a note: what ended it in the whole file.
    pub end: Option<Spot>,
    /// The port that it is for.
    pub port: u8,
    pub message: ChannelMessage,
}

/// A passage while its edges are looked at.
struct Cut {
    from: u64,
    to: u64,
    length: u64,
    edges: Edges,
    ports: PortMap,
    /// Events inside that are not taken along.
    gone: Vec<EventPlace>,
    /// The notes that are over at the start: the event that ended each, and its start.
    over: Vec<(EventPlace, Spot)>,
    new: Vec<NewMessage>,
    /// Notes in the passage whose end is not known.
    open: Vec<EventPlace>,
    /// When each note that is in the passage ends there.
    ends: Ends,
    changes: Vec<Change>,
}

impl Cut {
    fn note(&mut self, smf: &Smf, paired: Paired) -> Result<(), OutOfMemory> {
        let (start, end, by_mode) = match paired {
            Paired::Note { start, end } => (start, end, false),
            Paired::EndedByMode { start, by } => (start, by, true),
            Paired::Open(start) if start.tick < self.to => {
                return mem::push(&mut self.open, start.place);
            }
            Paired::LooseEnd(end) if end.tick >= self.to => {
                return mem::push(&mut self.gone, end.place);
            }
            Paired::Open(_) | Paired::LooseEnd(_) => return Ok(()),
        };
        if start.tick >= self.to {
            return if by_mode {
                Ok(())
            } else {
                mem::push(&mut self.gone, end.place)
            };
        }
        let over_start = start.tick < self.from;
        if over_start && end.tick <= self.from {
            // It is over; its end may stand exactly at the edge.
            mem::push(&mut self.over, (end.place, start))?;
            return if by_mode {
                Ok(())
            } else {
                mem::push(&mut self.gone, end.place)
            };
        }
        let over_end = end.tick > self.to;
        let at = At::Event(start.place);
        if (over_start && self.edges.start == AtEdge::LeaveOut)
            || (over_end && self.edges.end == AtEdge::LeaveOut)
        {
            mem::push(&mut self.gone, start.place)?;
            if !by_mode {
                mem::push(&mut self.gone, end.place)?;
            }
            return mem::push(
                &mut self.changes,
                Change {
                    at,
                    kind: ChangeKind::LeftOut(LeftOut::OverEdge),
                },
            );
        }
        // Neither is below 0: the note ends in the passage or behind it.
        mem::push(
            &mut self.ends.list,
            (
                start.place,
                Some(end.tick.min(self.to).saturating_sub(self.from)),
            ),
        )?;
        let Some(first) = message_at(smf, start.place) else {
            return Ok(());
        };
        if over_start {
            let port = self.ports.at(start.place);
            mem::push(
                &mut self.new,
                NewMessage {
                    track: start.place.track,
                    tick: 0,
                    rank: Rank::Begun,
                    at,
                    turn: Turn::Itself,
                    end: None,
                    port,
                    message: first,
                },
            )?;
            mem::push(
                &mut self.changes,
                Change {
                    at,
                    kind: ChangeKind::NoteBegunLater,
                },
            )?;
        }
        if end.tick >= self.to {
            // Nothing that stands at the edge is taken along but the ends of the notes.
            let what = match first.kind {
                ChannelKind::NoteOn { key, .. } if by_mode => note_end(first.channel, key, None),
                _ => match message_at(smf, end.place) {
                    Some(end) => What::Channel(end),
                    None => return Ok(()),
                },
            };
            if let What::Channel(message) = what {
                let track = if by_mode {
                    start.place.track
                } else {
                    end.place.track
                };
                // Both have the same port, or they were no pair.
                let port = self.ports.at(start.place);
                mem::push(
                    &mut self.new,
                    NewMessage {
                        track,
                        tick: self.length,
                        rank: Rank::End,
                        at,
                        turn: Turn::Itself,
                        end: Some(end),
                        port,
                        message,
                    },
                )?;
            }
            if over_end || by_mode {
                mem::push(
                    &mut self.changes,
                    Change {
                        at,
                        kind: ChangeKind::NoteEnded { tick: self.length },
                    },
                )?;
            }
        }
        Ok(())
    }

    /// The starts of the notes that sound over the start of the passage, sorted.
    fn begun(&self) -> Result<Vec<EventPlace>, OutOfMemory> {
        let mut begun = Vec::new();
        for new in self.new.iter().filter(|new| new.rank == Rank::Begun) {
            if let At::Event(place) = new.at {
                mem::push(&mut begun, place)?;
            }
        }
        mem::sort_by_key(&mut begun, |place| *place)?;
        Ok(begun)
    }

    /// Leaves out the controllers for the next note whose note is not taken along.
    fn controllers(&mut self, smf: &Smf) -> Result<(), OutOfMemory> {
        // In two steps, so that not all of it stands on the stack at one time.
        let alone = held::left_alone(smf, self.edge(&self.begun()?), self.to, &self.new)?;
        for place in alone {
            mem::push(&mut self.gone, place)?;
            mem::push(
                &mut self.changes,
                Change {
                    at: At::Event(place),
                    kind: ChangeKind::LeftOut(LeftOut::OverEdge),
                },
            )?;
        }
        mem::sort_by_key(&mut self.gone, |place| *place)
    }

    const fn edge<'a>(&'a self, begun: &'a [EventPlace]) -> Edge<'a> {
        Edge {
            from: self.from,
            begun,
            over: self.over.as_slice(),
            gone: self.gone.as_slice(),
        }
    }

    fn at_start(&self, smf: &Smf) -> Result<AtStart, OutOfMemory> {
        held::at_start(smf, self.edge(&self.begun()?))
    }

    /// Adds what applies on the channels at the start, and sorts all new messages.
    fn state(&mut self, AtStart { new, turned, lost }: AtStart) -> Result<(), OutOfMemory> {
        for message in new {
            mem::push(&mut self.new, message)?;
            mem::push(
                &mut self.changes,
                Change {
                    at: message.at,
                    kind: ChangeKind::StateWritten,
                },
            )?;
        }
        for note in turned {
            mem::push(
                &mut self.changes,
                Change {
                    at: At::Event(note),
                    kind: ChangeKind::OrderChanged,
                },
            )?;
        }
        for place in lost {
            mem::push(
                &mut self.changes,
                Change {
                    at: At::Event(place),
                    kind: ChangeKind::LeftOut(LeftOut::OverEdge),
                },
            )?;
        }
        // The ends stand in the order of the old ones, since controller 88 may be for the first.
        mem::sort_by_key(&mut self.new, |new| (new.track, new.end, new.at, new.turn))
    }

    /// Collects what a track of the passage has: its own events without those in `gone`, and the new messages for it.
    fn take_over(
        &mut self,
        track: usize,
        events: &[Event],
        gone: &mut &[EventPlace],
        new: &[NewMessage],
        pending: &mut Pending,
    ) -> Result<(), EditError> {
        let mut holds = Holds::default();
        let (mut port, mut prefix) = (None, None);
        for (index, event) in events.iter().numbered() {
            let place = EventPlace {
                track,
                event: index,
            };
            let tick = event.tick().at;
            let is_gone = take(gone, place);
            let held = holds.step(&event.what);
            let source = if port_of(&event.what).is_some() {
                Source::Here
            } else {
                Source::Of(At::Event(place), held)
            };
            if tick >= self.to || is_end(&event.what) {
                continue;
            }
            let opening = Opening::of(&event.what);
            if self.from > 0 && opening == Some(Opening::Offset) {
                let kind = ChangeKind::LeftOut(LeftOut::NothingToName);
                mem::push(
                    &mut self.changes,
                    Change {
                        at: At::Event(place),
                        kind,
                    },
                )?;
            } else if let Some(tick) = tick.checked_sub(self.from) {
                if !is_gone {
                    pending.add_event(
                        Rank::of(tick, &event.what),
                        copy_at(event, tick)?,
                        source,
                    )?;
                }
            } else if opening.is_some() {
                pending.add_event(Rank::of(0, &event.what), copy_at(event, 0)?, source)?;
            } else if port_of(&event.what).is_some() {
                port = Some(event);
            } else if prefix_of(&event.what).is_some() {
                prefix = Some(event);
            } else if holds.prefix.is_none() {
                // A channel event has ended it, or a damaged one.
                prefix = None;
            }
        }
        // The port before all that is sent; the prefix behind that, since a channel event ends it.
        if let Some(port) = port {
            pending.add_event(Rank::Opening, copy_at(port, 0)?, Source::Here)?;
        }
        for new in new {
            // The port may have changed since the note began; then its own is chosen again for this one message.
            let source = Source::Of(
                new.at,
                Holds {
                    port: new.port,
                    ..Holds::default()
                },
            );
            pending.add_event(
                new.rank,
                new_event(new.tick, What::Channel(new.message))?,
                source,
            )?;
        }
        if let Some(prefix) = prefix {
            pending.add_event(Rank::Begun, copy_at(prefix, 0)?, Source::Here)?;
        }
        Ok(())
    }

    /// Finds the exclusive messages whose parts stand on both sides of an edge, and lists all that stand before the start: they
    /// may have set something.
    fn exclusive(&mut self, track: usize, events: &[Event]) -> Result<(), OutOfMemory> {
        let mut parts: Vec<usize> = Vec::new();
        for (index, event) in events.iter().numbered() {
            if event.tick().at < self.from && matches!(event.what, What::SysEx(_) | What::Escape(_))
            {
                let at = At::Event(EventPlace {
                    track,
                    event: index,
                });
                mem::push(
                    &mut self.changes,
                    Change {
                        at,
                        kind: ChangeKind::LeftOut(LeftOut::OverEdge),
                    },
                )?;
            }
            let bytes = match &event.what {
                What::SysEx(bytes) => {
                    self.exclusive_message(track, events, &parts)?;
                    parts.clear();
                    bytes
                }
                What::Escape(bytes) if !parts.is_empty() => bytes,
                _ => continue,
            };
            mem::push(&mut parts, index)?;
            if is_closed(bytes) {
                self.exclusive_message(track, events, &parts)?;
                parts.clear();
            }
        }
        self.exclusive_message(track, events, &parts)
    }

    fn exclusive_message(
        &mut self,
        track: usize,
        events: &[Event],
        parts: &[usize],
    ) -> Result<(), OutOfMemory> {
        let inside = |part: &&usize| {
            events
                .get(**part)
                .is_some_and(|event| self.from <= event.tick().at && event.tick().at < self.to)
        };
        if parts.iter().all(|part| inside(&part)) {
            return Ok(());
        }
        for part in parts {
            if inside(&part) {
                let place = EventPlace {
                    track,
                    event: *part,
                };
                mem::push(&mut self.gone, place)?;
                mem::push(
                    &mut self.changes,
                    Change {
                        at: At::Event(place),
                        kind: ChangeKind::LeftOut(LeftOut::OverEdge),
                    },
                )?;
            }
        }
        Ok(())
    }
}
