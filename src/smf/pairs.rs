//! Which note end belongs to which note start, for the writer and the edits.
//!
//! The first start gets the first end, by port, channel and key (E4 in `docs/research/faults.md`): inside each track first, then
//! across the tracks that sound together (E6). A note without an end of its own ends at the next message of its channel, in
//! whatever track, that ends all notes: controller 120, or 123 to 127. It ends there even if its key starts again after that
//! message: the end that follows belongs to the new note. An end in another track before that message still belongs to the older
//! one.

use alloc::vec::Vec;

use super::{Event, Format, Meta, Smf, What, write::EventPlace};
use crate::{
    mem::{self, OutOfMemory},
    message::ChannelKind,
    numbered::Numbering,
    value::ordered,
};

/// An event and its time. The order is that of playing: tick, track, place (F16 in `docs/specification.md`, section 2.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Spot {
    pub tick: u64,
    pub place: EventPlace,
}

ordered!(Spot, |one| (one.tick, one.place));

/// What became of one note start, or of an end that found none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Paired {
    /// A note with an end of its own.
    Note { start: Spot, end: Spot },
    /// A note without one, which a channel mode message ends.
    EndedByMode { start: Spot, by: Spot },
    /// A note whose end is not known.
    Open(Spot),
    /// An end without a note.
    LooseEnd(Spot),
}

/// No entry: a place that no list has.
pub(super) const NONE: usize = usize::MAX;

/// The ports that occur, each with a small number, so that tables by port stay small.
#[derive(Default)]
pub(super) struct Ports(Vec<u8>);

impl Ports {
    /// The number of `port`, below 256.
    pub fn slot(&mut self, port: u8) -> Result<usize, OutOfMemory> {
        if let Some(slot) = self.0.iter().place_of(|known| *known == port) {
            return Ok(slot);
        }
        let slot = self.0.len();
        mem::push(&mut self.0, port)?;
        Ok(slot)
    }

    /// The port with this number.
    pub fn port(&self, slot: usize) -> Option<u8> {
        self.0.get(slot).copied()
    }
}

/// The port that an event chooses, if it is `FF 21`.
pub(super) const fn port_of(what: &What) -> Option<u8> {
    match what.meta() {
        Some(Meta::Port(port)) => Some(port),
        _ => None,
    }
}

/// Every choice of a port in a file, in the order of the file.
pub(super) struct PortMap(Vec<(Spot, u8)>);

impl PortMap {
    pub fn new(smf: &Smf) -> Result<Self, OutOfMemory> {
        let mut choices = Vec::new();
        for (track, content) in smf.tracks.iter().numbered() {
            for (event, content) in content.events.iter().numbered() {
                if let Some(port) = port_of(&content.what) {
                    mem::push(&mut choices, (Spot { tick: content.tick().at, place: EventPlace { track, event } }, port))?;
                }
            }
        }
        Ok(Self(choices))
    }

    /// The port that holds for the event at a place; 0 if none was chosen.
    pub fn at(&self, place: EventPlace) -> u8 {
        let last = self.0.partition_point(|(spot, _)| spot.place < place).checked_sub(1).and_then(|last| self.0.get(last));
        last.filter(|(spot, _)| spot.place.track == place.track).map_or(0, |(_, port)| *port)
    }
}

/// Lengthens a table with `empty` until it has the entry `at`, and gives that entry.
pub(super) fn entry<T: Copy>(table: &mut Vec<T>, at: usize, empty: T) -> Result<&mut T, OutOfMemory> {
    if let Some(more) = at.checked_sub(table.len()) {
        // All at once: a table can begin with an entry far behind its end. Both are sizes of tables, far below the largest number.
        mem::reserve(table, more.saturating_add(1))?;
    }
    // Ends: each round makes the table longer, or leaves for want of memory.
    while table.len() <= at {
        mem::push(table, empty)?;
    }
    table.get_mut(at).ok_or(OutOfMemory)
}

/// Whether a message ends all notes of its channel.
pub(super) const fn ends_all(kind: ChannelKind) -> bool {
    matches!(kind, ChannelKind::Control { controller, .. } if matches!(controller.get(), 120 | 123..=127))
}

/// Whether a message begins or ends a note, or all.
pub(super) const fn counts_for_notes(kind: ChannelKind) -> bool {
    matches!(kind, ChannelKind::NoteOn { .. } | ChannelKind::NoteOff { .. }) || ends_all(kind)
}

/// A mode message that ends all notes of a channel. The order is by port and channel, then that of playing.
type Mode = (usize, Spot);

/// The first mode message for this port and channel behind a place.
fn next_mode(modes: &[Mode], channel: usize, behind: Spot) -> Option<Spot> {
    let next = modes.get(modes.partition_point(|mode| *mode <= (channel, behind)))?;
    (next.0 == channel).then_some(next.1)
}

/// A note that waits for its end.
struct Open {
    start: Spot,
    key: usize,
    next: usize,
    waits: bool,
    /// As in [`Left`].
    closed: bool,
}

/// For each key a queue of the notes that wait. A place that is no longer used is used again.
struct Queues {
    notes: Vec<Open>,
    unused: usize,
    /// For each key the first and the last of its queue.
    ends: Vec<(usize, usize)>,
    /// Whether two notes of a key ever waited at one time.
    overlap: bool,
}

impl Queues {
    const fn new() -> Self {
        Self { notes: Vec::new(), unused: NONE, ends: Vec::new(), overlap: false }
    }

    /// Lets a note wait for its end. Those that wait already, and that a mode message has ended since, wait no longer.
    fn start(
        &mut self, key: usize, start: Spot, closed: bool, modes: &[Mode], tell: &mut impl FnMut(Paired) -> Result<(), OutOfMemory>,
    ) -> Result<(), OutOfMemory> {
        let (_, last) = *entry(&mut self.ends, key, (NONE, NONE))?;
        // No mode message stands between those that wait, so the next one is the same for all of them.
        let by = self.notes.get(last).and_then(|last| next_mode(modes, key >> 7, last.start));
        if let Some(by) = by.filter(|by| *by < start) {
            // Ends: each round takes a note out of the queue of this key, and none comes in.
            while let Some(start) = self.end(key) {
                tell(Paired::EndedByMode { start, by })?;
            }
        }
        let (first, last) = *entry(&mut self.ends, key, (NONE, NONE))?;
        let note = Open { start, key, next: NONE, waits: true, closed };
        let at = if let Some(unused) = self.notes.get_mut(self.unused) {
            let at = self.unused;
            self.unused = unused.next;
            *unused = note;
            at
        } else {
            let at = self.notes.len();
            mem::push(&mut self.notes, note)?;
            at
        };
        if let Some(last) = self.notes.get_mut(last) {
            last.next = at;
            self.overlap = true;
        }
        *entry(&mut self.ends, key, (NONE, NONE))? = (if first == NONE { at } else { first }, at);
        Ok(())
    }

    /// Takes those that a mode message closed before the place `by` out of the front of the queue: an end there is not for them.
    fn leave_closed(
        &mut self, key: usize, by: Spot, modes: &[Mode], tell: &mut impl FnMut(Paired) -> Result<(), OutOfMemory>,
    ) -> Result<(), OutOfMemory> {
        // Ends: each round takes a note out of the queue of this key, or leaves.
        while let Some(first) = self.ends.get(key).and_then(|ends| self.notes.get(ends.0)).filter(|first| first.closed) {
            let start = first.start;
            let Some(mode) = next_mode(modes, key >> 7, start).filter(|mode| *mode < by) else { break };
            self.end(key);
            tell(Paired::EndedByMode { start, by: mode })?;
        }
        Ok(())
    }

    /// Takes the first note that waits on this key.
    fn end(&mut self, key: usize) -> Option<Spot> {
        let ends = self.ends.get_mut(key)?;
        let at = ends.0;
        let note = self.notes.get_mut(at)?;
        *ends = if note.next == NONE { (NONE, NONE) } else { (note.next, ends.1) };
        note.waits = false;
        note.next = self.unused;
        self.unused = at;
        Some(note.start)
    }

    /// Moves all notes that still wait into `left` and is empty again.
    fn empty_into(&mut self, left: &mut Vec<Left>) -> Result<(), OutOfMemory> {
        for note in self.notes.iter().filter(|note| note.waits) {
            mem::push(left, Left { spot: note.start, key: note.key, is_start: true, closed: note.closed })?;
            if let Some(ends) = self.ends.get_mut(note.key) {
                *ends = (NONE, NONE);
            }
        }
        self.notes.clear();
        self.unused = NONE;
        Ok(())
    }
}

/// A start or an end that found no partner inside its track.
#[derive(Clone, Copy)]
struct Left {
    spot: Spot,
    key: usize,
    is_start: bool,
    /// A start whose note a mode message ended before its key began again in the same track. Only an end before that message can
    /// still belong to it.
    closed: bool,
}

/// Tells of every note start and every loose end of a file exactly once, in no particular order.
pub(super) fn pair(smf: &Smf, tell: impl FnMut(Paired) -> Result<(), OutOfMemory>) -> Result<(), OutOfMemory> {
    pair_tracks(smf.format, 0, || smf.tracks.iter().map(|track| &track.events), |tick| tick, tell).map(|_| ())
}

/// The same for the tracks that `tracks` gives each time, the first of which has the number `first`; `time` gives the tick at
/// which an event is to stand. Gives whether two notes of a key ever waited for their ends at one time.
///
/// Takes memory for the notes that sound at one time, for the mode messages and for what is left over, not for every note.
pub(super) fn pair_tracks<'a, T: IntoIterator<Item = &'a Event>, I: Iterator<Item = T>>(
    format: Format, first: usize, tracks: impl Fn() -> I, time: impl Fn(u64) -> u64,
    tell: impl FnMut(Paired) -> Result<(), OutOfMemory>,
) -> Result<bool, OutOfMemory> {
    pair_with(true, format, first, tracks, time, tell)
}

/// [`pair_tracks`] for a caller that may know that no event [ends all notes](ends_all): `modes` is then `false`, and nothing looks
/// for one.
fn pair_with<'a, T: IntoIterator<Item = &'a Event>, I: Iterator<Item = T>>(
    modes: bool, format: Format, first: usize, tracks: impl Fn() -> I, time: impl Fn(u64) -> u64,
    mut tell: impl FnMut(Paired) -> Result<(), OutOfMemory>,
) -> Result<bool, OutOfMemory> {
    let before = || modes.then(&tracks).into_iter().flatten();
    let mut queues = Queues::new();
    if format == Format::Patterns {
        let mut before = before();
        for (number, track) in tracks().numbered() {
            pair_piece(first.saturating_add(number), before.next().into_iter(), core::iter::once(track), &time, &mut queues, &mut tell)?;
        }
    } else {
        pair_piece(first, before(), tracks(), &time, &mut queues, &mut tell)?;
    }
    Ok(queues.overlap)
}

/// Pairs what sounds together. The tracks come twice, since the mode messages of all of them must be known first. `tracks` gives
/// none if they have no such message.
fn pair_piece<'a, T: IntoIterator<Item = &'a Event>>(
    first: usize, tracks: impl Iterator<Item = T>, again: impl Iterator<Item = T>, time: &impl Fn(u64) -> u64, queues: &mut Queues,
    tell: &mut impl FnMut(Paired) -> Result<(), OutOfMemory>,
) -> Result<(), OutOfMemory> {
    let mut ports = Ports::default();
    let mut modes = Vec::new();
    for (track, events) in tracks.numbered() {
        channel_events(first.saturating_add(track), events, &mut ports, time, |spot, channel, kind| {
            if ends_all(kind) { mem::push(&mut modes, (channel, spot)) } else { Ok(()) }
        })?;
    }
    mem::sort_by_key(&mut modes, |mode| *mode)?;

    let mut left = Vec::new();
    for (track, events) in again.numbered() {
        channel_events(first.saturating_add(track), events, &mut ports, time, |spot, channel, kind| match kind {
            ChannelKind::NoteOn { key, velocity } if velocity.get() > 0 => {
                let key = channel << 7 | usize::from(key.get());
                queues.start(key, spot, false, &modes, &mut |ended| match ended {
                    // Perhaps it ends in another track, before the message.
                    Paired::EndedByMode { start, .. } => mem::push(&mut left, Left { spot: start, key, is_start: true, closed: true }),
                    _ => Ok(()),
                })
            }
            ChannelKind::NoteOn { key, .. } | ChannelKind::NoteOff { key, .. } => {
                let key = channel << 7 | usize::from(key.get());
                match queues.end(key) {
                    Some(start) => tell(Paired::Note { start, end: spot }),
                    None => mem::push(&mut left, Left { spot, key, is_start: false, closed: false }),
                }
            }
            _ => Ok(()),
        })?;
        queues.empty_into(&mut left)?;
    }

    // What is left over, across the tracks.
    mem::sort_by_key(&mut left, |left| left.spot)?;
    for one in &left {
        if one.is_start {
            queues.start(one.key, one.spot, one.closed, &modes, tell)?;
        } else {
            queues.leave_closed(one.key, one.spot, &modes, tell)?;
            match queues.end(one.key) {
                Some(start) => tell(Paired::Note { start, end: one.spot })?,
                None => tell(Paired::LooseEnd(one.spot))?,
            }
        }
    }
    left.clear();
    queues.empty_into(&mut left)?;
    for Left { spot: start, key, .. } in left {
        tell(next_mode(&modes, key >> 7, start).map_or(Paired::Open(start), |by| Paired::EndedByMode { start, by }))?;
    }
    Ok(())
}

/// Goes through the channel events of a track: when and where each stands, and its port and channel as one number.
fn channel_events<'a>(
    track: usize, events: impl IntoIterator<Item = &'a Event>, ports: &mut Ports, time: &impl Fn(u64) -> u64,
    mut tell: impl FnMut(Spot, usize, ChannelKind) -> Result<(), OutOfMemory>,
) -> Result<(), OutOfMemory> {
    let mut slot = ports.slot(0)?;
    for (event, content) in events.into_iter().numbered() {
        if let Some(port) = port_of(&content.what) {
            slot = ports.slot(port)?;
        }
        if let What::Channel(message) = &content.what {
            let spot = Spot { tick: time(content.tick().at), place: EventPlace { track, event } };
            tell(spot, slot << 4 | usize::from(message.channel.get()), message.kind)?;
        }
    }
    Ok(())
}

/// When each note ends, by the place of its start. `None` where that is not known.
#[derive(Default)]
pub(super) struct Ends {
    /// Sorted by place.
    pub list: Vec<(EventPlace, Option<u64>)>,
    /// Whether each note has an end of its own, and no two of a key ever waited for theirs at one time. Known only for those
    /// [of tracks](Self::of_tracks).
    pub all_clear: bool,
}

impl Ends {
    /// Those of a whole file.
    pub fn of(smf: &Smf) -> Result<Self, OutOfMemory> {
        Self::of_tracks(smf.format, 0, || smf.tracks.iter().map(|track| &track.events), |tick| tick)
    }

    /// Those of some tracks: see [`pair_tracks`].
    pub(super) fn of_tracks<'a, T: IntoIterator<Item = &'a Event>, I: Iterator<Item = T>>(
        format: Format, first: usize, tracks: impl Fn() -> I, time: impl Fn(u64) -> u64,
    ) -> Result<Self, OutOfMemory> {
        let mut ends = Self::default();
        let mut all_clear = true;
        let overlap = pair_tracks(format, first, tracks, time, |paired| {
            all_clear &= matches!(paired, Paired::Note { .. } | Paired::LooseEnd(_));
            ends.add(&paired)
        })?;
        ends.sort()?;
        ends.all_clear = all_clear && !overlap;
        Ok(ends)
    }

    /// Adds a note that was found, with its end. After the last one the list has to be [sorted](Self::sort).
    pub fn add(&mut self, paired: &Paired) -> Result<(), OutOfMemory> {
        match *paired {
            Paired::Note { start, end } | Paired::EndedByMode { start, by: end } => {
                mem::push(&mut self.list, (start.place, Some(end.tick)))
            }
            Paired::Open(start) => mem::push(&mut self.list, (start.place, None)),
            Paired::LooseEnd(_) => Ok(()),
        }
    }

    pub fn sort(&mut self) -> Result<(), OutOfMemory> {
        mem::sort_by_key(&mut self.list, |note| note.0)
    }

    /// When the note that begins at this place ends.
    pub fn at(&self, start: EventPlace) -> Option<u64> {
        let at = self.list.binary_search_by_key(&start, |note| note.0).ok()?;
        self.list.get(at)?.1
    }
}

/// What ends a note, and when.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NoteStop {
    pub tick: u64,
    /// The end of its own. `None` if a mode message ends the note.
    pub own: Option<EventPlace>,
}

impl Smf {
    /// How each note ends, sorted by the place of its start; `pattern` is the only track that is looked at. `None` where that is
    /// not known.
    pub(crate) fn note_ends(&self, pattern: Option<usize>) -> Result<Vec<(EventPlace, Option<NoteStop>)>, OutOfMemory> {
        let tracks = match pattern {
            Some(pattern) => self.tracks.get(pattern).map(core::slice::from_ref).unwrap_or_default(),
            None => &self.tracks,
        };
        let mut list = Vec::new();
        let events = || tracks.iter().map(|track| &track.events);
        pair_tracks(Format::Together, pattern.unwrap_or(0), events, |tick| tick, |paired| match paired {
            Paired::Note { start, end } => mem::push(&mut list, (start.place, Some(NoteStop { tick: end.tick, own: Some(end.place) }))),
            Paired::EndedByMode { start, by } => mem::push(&mut list, (start.place, Some(NoteStop { tick: by.tick, own: None }))),
            Paired::Open(start) => mem::push(&mut list, (start.place, None)),
            Paired::LooseEnd(_) => Ok(()),
        })?;
        mem::sort_by_key(&mut list, |note| note.0)?;
        Ok(list)
    }
}

/// The starts of all notes whose end is not known, by their places.
pub(super) fn open_notes(smf: &Smf) -> Result<Vec<Spot>, OutOfMemory> {
    open_notes_with(smf, true)
}

/// The same for a caller that has seen all events: `modes` says whether one of them [ends all notes](ends_all).
pub(super) fn open_notes_with(smf: &Smf, modes: bool) -> Result<Vec<Spot>, OutOfMemory> {
    let mut open = Vec::new();
    pair_with(modes, smf.format, 0, || smf.tracks.iter().map(|track| &track.events), |tick| tick, |paired| match paired {
        Paired::Open(start) => mem::push(&mut open, start),
        _ => Ok(()),
    })?;
    mem::sort_by_key(&mut open, |start| start.place)?;
    Ok(open)
}

// The rules for tests are not those for `src/`, so it stands with the others.
#[cfg(test)]
#[path = "../../tests/unit/pairs.rs"]
mod tests;
