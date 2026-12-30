//! Tracks written anew, in which every event still means what it meant.
//!
//! What an event means depends on what comes before it: the port that its track has chosen, the channel prefix, and whether an
//! exclusive message waits for its next part. So each event comes with a [`Holds`] that says what applied to it. What no longer
//! applies is written again, and listed. When a note ends depends on all tracks together; [`notes_now`] and [`strays`] check that
//! when the tracks are done.

use alloc::vec::Vec;

use super::{
    DamageReason, Event, Meta, Smf, Tick, Track, What,
    build::BuildError,
    edit::{heeds_prefix, prefix_of},
    event::is_closed,
    pairs::{self, Ends, port_of},
    write::{At, Change, ChangeKind, EventPlace, Opening, is_end, is_sent, take},
};
use crate::{
    mem::{self, OutOfMemory},
    message::ChannelMessage,
    numbered::Numbering,
    report::Level,
    value::{Channel, ordered},
};

/// What applies to an event at its place in a track.
#[derive(Clone, Copy, Default)]
pub(super) struct Holds {
    /// The port: 0 if none was chosen.
    pub port: u8,
    /// The channel of the prefix, if no channel event has ended it.
    pub prefix: Option<Channel>,
    /// Whether an exclusive message waits for its next part.
    pub open: bool,
}

impl Holds {
    /// Steps over an event: changes this to what applies after it.
    pub fn pass(&mut self, what: &What) {
        match what {
            What::Channel(_) => self.prefix = None,
            What::SysEx(bytes) => self.open = !is_closed(bytes),
            What::Escape(bytes) => self.open &= !is_closed(bytes),
            // A damaged event with a channel ends it too, and so does a prefix whose channel is impossible or missing.
            What::Damaged(DamageReason::DataByteAbove127 | DamageReason::ChannelPrefix, _) => self.prefix = None,
            What::Damaged(DamageReason::MetaTooShort, bytes) if bytes.get(1) == Some(&0x20) => self.prefix = None,
            _ => {
                self.port = port_of(what).unwrap_or(self.port);
                self.prefix = prefix_of(what).or(self.prefix);
            }
        }
    }

    /// Steps over an event, and returns what applied to it.
    pub fn step(&mut self, what: &What) -> Self {
        let held = *self;
        self.pass(what);
        held
    }
}

/// When a note that begins in a new track is to end.
#[derive(Clone, Copy)]
pub(super) enum NoteStart {
    /// As the note that started at this place.
    From(EventPlace),
    /// The same for a place in the file that is appended to this one.
    Next(EventPlace),
    /// At this tick.
    Until(u64),
    /// Its end is not checked.
    Free,
}

/// A track that is written anew.
#[derive(Default)]
pub(super) struct NewTrack {
    pub events: Vec<Event>,
    /// What applies after all of them.
    pub now: Holds,
    /// Whether an exclusive message has a channel event between its parts that was not there before.
    pub is_parted: bool,
    /// The notes of the file whose new ends are between those parts.
    pub parting: Vec<EventPlace>,
    /// What to expect for each note start among the events, in their order.
    starts: Vec<NoteStart>,
    /// The place of the last exclusive event.
    exclusive: usize,
}

impl NewTrack {
    /// Adds an event to which `held` applied before. What has to be written so that it still does is listed at `at`.
    pub fn add(
        &mut self, event: Event, held: Holds, at: At, start: NoteStart, changes: &mut Vec<Change>,
    ) -> Result<(), OutOfMemory> {
        let mut change = |kind| mem::push(changes, Change { at, kind });
        let tick = event.tick().at;
        if is_sent(&event.what) && held.port != self.now.port {
            self.choose_port(tick, held.port)?;
            change(ChangeKind::StateWritten)?;
        }
        if heeds_prefix(&event.what) && held.prefix != self.now.prefix {
            if let Some(channel) = held.prefix {
                self.write(tick, Meta::ChannelPrefix(channel))?;
                change(ChangeKind::StateWritten)?;
            } else {
                change(ChangeKind::BehindPrefix)?;
            }
        }
        if matches!(event.what, What::Escape(_)) && self.now.open && !held.open {
            // Else it would count as the next part of a message that it does not belong to.
            if let Some(What::SysEx(bytes) | What::Escape(bytes)) = self.events.get_mut(self.exclusive).map(|event| &mut event.what) {
                mem::push(bytes, 0xF7)?;
            }
            self.now.open = false;
            change(ChangeKind::SysExClosed)?;
        }
        if matches!(event.what, What::SysEx(_)) || (self.now.open && matches!(event.what, What::Escape(_))) {
            self.exclusive = self.events.len();
        }
        if matches!(&event.what, What::Channel(message) if message.is_note_start()) {
            mem::push(&mut self.starts, start)?;
        }
        self.now.pass(&event.what);
        mem::push(&mut self.events, event)
    }

    /// Chooses a port for what follows.
    pub fn choose_port(&mut self, tick: u64, port: u8) -> Result<(), OutOfMemory> {
        self.write(tick, Meta::Port(port))
    }

    fn write(&mut self, tick: u64, meta: Meta) -> Result<(), OutOfMemory> {
        // The time comes from an event, so it is never too large.
        let event = Event::new(Tick { at: tick, certain: true }, 0..0, Level::Exact, What::Meta(meta)).ok_or(OutOfMemory)?;
        self.now.pass(&event.what);
        mem::push(&mut self.events, event)
    }

    /// The notes that begin in it, each with its end among `ends`, which are those of this track alone.
    pub(super) fn with_ends<'a>(&'a self, ends: &'a Ends) -> impl Iterator<Item = (NoteStart, Option<u64>)> + 'a {
        self.starts.iter().zip(&ends.list).map(|(start, (_, end))| (*start, *end))
    }
}

/// The tracks as an edit would leave them, by number; `None` stays as it is.
pub(super) type NewTracks = Vec<Option<NewTrack>>;

/// Writes the tracks anew for which `is_meant` says so, event by event. `make` gives the new event, or `None` to leave it out.
pub(super) fn made_anew(
    smf: &Smf, is_meant: impl Fn(usize) -> bool, changes: &mut Vec<Change>,
    mut make: impl FnMut(EventPlace, &Event, &mut Vec<Change>) -> Result<Option<Event>, OutOfMemory>,
) -> Result<NewTracks, OutOfMemory> {
    let mut new = Vec::new();
    mem::reserve_exact(&mut new, smf.tracks.len())?;
    for (track, content) in smf.tracks.iter().numbered() {
        if !is_meant(track) {
            mem::push(&mut new, None)?;
            continue;
        }
        let mut made = NewTrack::default();
        mem::reserve_exact(&mut made.events, content.events.len())?;
        let mut holds = Holds::default();
        for (event, content) in content.events.iter().numbered() {
            let place = EventPlace { track, event };
            let held = holds.step(&content.what);
            if let Some(event) = make(place, content, changes)? {
                made.add(event, held, At::Event(place), NoteStart::From(place), changes)?;
            }
        }
        mem::push(&mut new, Some(made))?;
    }
    Ok(new)
}

/// The events of a new track, or those of the old one if it stays.
fn events_of<'a>((new, old): (&'a Option<NewTrack>, Option<&'a Track>)) -> &'a [Event] {
    let new = new.as_ref().map(|new| new.events.as_slice());
    new.or(old.map(|old| old.events.as_slice())).unwrap_or_default()
}

/// Calls `tell` for every note of the new tracks, with the time when it ends there. A note in a track that stays is told as
/// [`NoteStart::From`] its own place.
pub(super) fn notes_now(
    smf: &Smf, new: &[Option<NewTrack>], mut tell: impl FnMut(NoteStart, Option<u64>) -> Result<(), OutOfMemory>,
) -> Result<(), OutOfMemory> {
    // Ends: with `new`, however long the other one is.
    let tracks = || new.iter().zip(smf.tracks.iter().map(Some).chain(core::iter::repeat(None))).map(events_of);
    let ends = Ends::of_tracks(smf.format, 0, tracks, |tick| tick)?;
    let mut starts = new.iter().flatten().flat_map(|track| &track.starts);
    for (place, end) in ends.list {
        let is_new = new.get(place.track).is_some_and(Option::is_some);
        let start = if is_new { starts.next().copied().unwrap_or(NoteStart::Free) } else { NoteStart::From(place) };
        tell(start, end)?;
    }
    Ok(())
}

/// The notes that would end at another time than `wanted` says, by the places where they begin now.
pub(super) fn strays(smf: &Smf, new: &[Option<NewTrack>], wanted: &Ends) -> Result<Vec<EventPlace>, OutOfMemory> {
    let mut strays = Vec::new();
    notes_now(smf, new, |start, end| match start {
        NoteStart::From(place) if wanted.at(place) != end => mem::push(&mut strays, place),
        _ => Ok(()),
    })?;
    mem::sort_by_key(&mut strays, |place| *place)?;
    Ok(strays)
}

/// Puts new tracks in the place of the old ones; there may be more of them. If this fails, nothing is changed.
pub(super) fn put(tracks: &mut Vec<Track>, new: NewTracks) -> Result<(), OutOfMemory> {
    mem::reserve(tracks, new.len().saturating_sub(tracks.len()))?;
    let mut new = new.into_iter();
    // The old tracks go first, so that `zip` takes no new one that has no old one.
    for (track, new) in tracks.iter_mut().zip(&mut new) {
        if let Some(new) = new {
            track.events = new.events;
        }
    }
    for new in new.flatten() {
        mem::push(tracks, Track { events: new.events, ..Track::default() })?;
    }
    Ok(())
}

/// A channel message as it stands at a place.
pub(super) fn message_at(smf: &Smf, place: EventPlace) -> Option<ChannelMessage> {
    match super::write::event_at(smf, place)?.what {
        What::Channel(message) => Some(message),
        _ => None,
    }
}

/// The position of an event among those of its tick. Events of the same rank stay in the order in which they were added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rank {
    /// The copyright, first of all.
    Copyright,
    /// What else must stand at the start.
    Opening,
    /// What applies at the start of a passage.
    State,
    /// A note that was already sounding at the start of a passage.
    Begun,
    /// The end of an earlier note.
    End,
    /// Everything else.
    Any,
}

ordered!(Rank, |one| one.number());

impl Rank {
    const fn number(self) -> u8 {
        match self {
            Self::Copyright => 0,
            Self::Opening => 1,
            Self::State => 2,
            Self::Begun => 3,
            Self::End => 4,
            Self::Any => 5,
        }
    }

    /// The rank of an event that stands in a track.
    pub fn of(tick: u64, what: &What) -> Self {
        match Opening::of(what) {
            Some(Opening::Copyright) if tick == 0 => Self::Copyright,
            Some(_) if tick == 0 => Self::Opening,
            _ => Self::Any,
        }
    }
}

#[derive(Clone, Copy)]
struct Order {
    tick: u64,
    rank: Rank,
    /// The place in the list of the new events.
    new: usize,
}

impl Order {
    const fn key(&self) -> (u64, Rank) {
        (self.tick, self.rank)
    }
}

/// What a new event is, and so which port and prefix it needs.
#[derive(Clone, Copy)]
pub(super) enum Source {
    /// It is added as it is. If it chooses a port or a prefix, that applies to the old events after it too.
    Here,
    /// The start or the end of the added note with this number, which ends at this tick. The end goes to the port of the
    /// start.
    Note(usize, u64),
    /// It was in the track before, or belongs to an event that was; this is the port and the prefix that applied there.
    Of(At, Holds),
}

/// Events that wait to be put into a track, in any order. They are sorted once, when they are put in.
#[derive(Default)]
pub(super) struct Pending {
    events: Vec<Option<(Event, Source)>>,
    order: Vec<Order>,
}

impl Pending {
    pub fn add(&mut self, tick: u64, rank: Rank, what: What, source: Source) -> Result<(), BuildError> {
        let event = Event::new(Tick { at: tick, certain: true }, 0..0, Level::Exact, what).ok_or(BuildError::TimeTooLarge)?;
        Ok(self.add_event(rank, event, source)?)
    }

    pub fn add_event(&mut self, rank: Rank, event: Event, source: Source) -> Result<(), OutOfMemory> {
        // Room for both first, so that the two lists stay equally long.
        self.reserve(1)?;
        mem::push(&mut self.order, Order { tick: event.tick().at, rank, new: self.events.len() })?;
        mem::push(&mut self.events, Some((event, source)))
    }

    pub fn reserve(&mut self, more: usize) -> Result<(), OutOfMemory> {
        mem::reserve(&mut self.events, more)?;
        mem::reserve(&mut self.order, more)
    }

    pub const fn len(&self) -> usize {
        self.order.len()
    }

    pub const fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn last_tick(&self) -> u64 {
        self.order.iter().map(|one| one.tick).max().unwrap_or(0)
    }

    pub fn sort(&mut self) -> Result<(), OutOfMemory> {
        if self.order.is_sorted_by_key(Order::key) { Ok(()) } else { mem::sort_by_key(&mut self.order, Order::key) }
    }

    /// The events, sorted before, with what they are.
    pub fn sorted(&self) -> impl Iterator<Item = &(Event, Source)> {
        self.order.iter().filter_map(|one| self.events.get(one.new)?.as_ref())
    }

    /// Writes a track anew: its old events without those in `gone`, and among them the new ones, each after those of the same
    /// tick and rank. End of Track stays last: at `end` if that is given, else where it was, or at the last event if that is
    /// later.
    ///
    /// If a channel event is then between the parts of an exclusive message, because it or a part was added,
    /// [`NewTrack::is_parted`] says so.
    ///
    /// The old events keep their ports and prefixes, except where a port or a prefix was added as [`Source::Here`]. After the
    /// last event the port is again the one that the track ended with.
    pub fn remake(
        mut self, track: usize, old: &[Event], gone: &mut &[EventPlace], end: Option<u64>, changes: &mut Vec<Change>,
    ) -> Result<NewTrack, BuildError> {
        self.sort()?;
        let old_end = old.last().filter(|last| is_end(&last.what));
        let old_len = old.len().saturating_sub(usize::from(old_end.is_some()));
        let last_tick = old.iter().take(old_len).next_back().map_or(0, |last| last.tick().at).max(self.last_tick());
        let end = end_event(old_end, end, last_tick)?;

        let mut made = NewTrack::default();
        mem::reserve_exact(&mut made.events, old_len.saturating_add(self.order.len()).saturating_add(1))?;
        // What holds for the old events, and the port of each added note.
        let mut was = Holds::default();
        let mut ports: Vec<Option<u8>> = Vec::new();
        // Whether a channel event was added since the last part of an open exclusive message, and whether any stands there.
        let (mut is_between, mut is_interrupted) = (false, false);
        // Whether that message is an added one, so that an old escape was no part of it before.
        let mut is_new = false;
        // The notes whose ends are among them.
        let mut between = Vec::new();
        let mut old = old.iter().take(old_len).numbered().peekable();
        let mut order = self.order.iter().peekable();
        // Ends: each round takes an event out of `order` or out of `old`, or leaves.
        loop {
            let next = old.peek().map(|(_, event)| (event.tick().at, Rank::of(event.tick().at, &event.what)));
            if let Some(one) = order.next_if(|one| next.is_none_or(|next| one.key() < next)) {
                let Some((event, source)) = self.events.get_mut(one.new).and_then(Option::take) else { continue };
                let here = Holds { port: was.port, ..made.now };
                let (held, at, start) = match source {
                    Source::Here => {
                        // An added channel event ends no prefix for the old ones.
                        if !matches!(event.what, What::Channel(_)) {
                            was.pass(&event.what);
                        }
                        (here, At::Track(track), NoteStart::Free)
                    }
                    Source::Note(number, until) => {
                        let port = *pairs::entry(&mut ports, number, None)?.get_or_insert(was.port);
                        (Holds { port, ..here }, At::Track(track), NoteStart::Until(until))
                    }
                    Source::Of(at, held) => (held, at, if let At::Event(place) = at { NoteStart::From(place) } else { NoteStart::Free }),
                };
                match event.what {
                    What::Channel(_) if made.now.open => {
                        (is_between, is_interrupted) = (true, true);
                        if let At::Event(place) = at {
                            mem::push(&mut between, place)?;
                        }
                    }
                    // An added part can also bring a channel event into the message that was behind it before.
                    What::Escape(_) if held.open => {
                        made.is_parted |= is_interrupted;
                        (is_between, is_interrupted) = (false, false);
                    }
                    What::SysEx(_) => (is_between, is_interrupted, is_new) = (false, false, true),
                    _ => {}
                }
                made.add(event, held, at, start, changes)?;
            } else if let Some((event, content)) = old.next() {
                let place = EventPlace { track, event };
                // What it chose holds for the old events after it, even if it goes itself.
                let held = was.step(&content.what);
                if take(gone, place) {
                    continue;
                }
                match content.what {
                    What::Channel(_) => is_interrupted = true,
                    What::SysEx(_) => (is_between, is_interrupted, is_new, between) = (false, false, false, Vec::new()),
                    What::Escape(_) if held.open => {
                        made.is_parted |= is_between || is_new && is_interrupted;
                        (is_between, is_interrupted) = (false, false);
                        for place in core::mem::take(&mut between) {
                            mem::push(&mut made.parting, place)?;
                        }
                    }
                    _ => {}
                }
                made.add(content.try_clone()?, held, At::Event(place), NoteStart::From(place), changes)?;
            } else {
                break;
            }
        }
        if made.now.port != was.port {
            made.choose_port(last_tick, was.port)?;
        }
        if let Some(end) = end {
            mem::push(&mut made.events, end)?;
        }
        Ok(made)
    }

    /// Whether all new events, sorted before, come after the events of a track.
    pub fn is_behind(&self, old: &[Event]) -> bool {
        let last = old.iter().rev().find(|event| !is_end(&event.what));
        let last = last.map(|last| (last.tick().at, Rank::of(last.tick().at, &last.what)));
        self.order.first().is_none_or(|first| last.is_none_or(|last| last <= first.key()))
    }

    /// Whether, if all new events, sorted before, come after those of a track, an added part of an exclusive message has a channel
    /// event before it. Looks back into the track only as far as its last message goes, and only if a part was added.
    pub fn part_behind_channel(&self, old: &[Event]) -> bool {
        // Whether the message is open, once that is known, and whether a channel event comes after its last part.
        let (mut open, mut interrupted) = (None, None);
        for (event, _) in self.sorted() {
            match &event.what {
                What::Channel(_) => interrupted = Some(true),
                What::SysEx(bytes) => (open, interrupted) = (Some(!is_closed(bytes)), Some(false)),
                What::Escape(bytes) => {
                    let is_open = open.unwrap_or_else(|| is_open_at_end(old));
                    if is_open && interrupted.unwrap_or_else(|| ends_with_channel(old)) {
                        return true;
                    }
                    (open, interrupted) = (Some(is_open && !is_closed(bytes)), Some(false));
                }
                _ => {}
            }
        }
        false
    }

    /// Puts the new events after those of a track, without checking them against each other. If this fails, the track is as it
    /// was.
    pub fn put_behind(mut self, events: &mut Vec<Event>, end: Option<u64>) -> Result<(), BuildError> {
        let old_end = events.last().filter(|last| is_end(&last.what));
        let old_len = events.len().saturating_sub(usize::from(old_end.is_some()));
        let last = events.iter().take(old_len).next_back().map_or(0, |last| last.tick().at);
        let end = end_event(old_end, end, last.max(self.last_tick()))?;
        mem::reserve(events, self.order.len().saturating_add(1))?;
        // Nothing can fail from here on: there is room for all.
        events.truncate(old_len);
        for one in &self.order {
            if let Some((event, _)) = self.events.get_mut(one.new).and_then(Option::take) {
                mem::push(events, event)?;
            }
        }
        Ok(end.map_or(Ok(()), |end| mem::push(events, end))?)
    }
}

/// Whether an exclusive message waits for its next part after these events.
fn is_open_at_end(events: &[Event]) -> bool {
    // The last part that decides: an escape without an end only goes on with what was before it.
    let decides = |event: &&Event| match &event.what {
        What::SysEx(_) => true,
        What::Escape(bytes) => is_closed(bytes),
        _ => false,
    };
    events.iter().rev().find(decides).is_some_and(|event| matches!(&event.what, What::SysEx(bytes) if !is_closed(bytes)))
}

/// Whether a channel event comes after the last exclusive event.
fn ends_with_channel(events: &[Event]) -> bool {
    events.iter().rev().find(|event| is_sent(&event.what)).is_some_and(|event| matches!(event.what, What::Channel(_)))
}

/// The End of Track of a track that is written anew: at the wished time, else where it was, but not before the last event. `None`
/// if there was none and none is wished. Refused above [`Tick::MAX`].
pub(super) fn end_event(old: Option<&Event>, wished: Option<u64>, last_tick: u64) -> Result<Option<Event>, BuildError> {
    let Some(at) = wished.or(old.map(|old| old.tick().at)).map(|at| at.max(last_tick)) else { return Ok(None) };
    if at > Tick::MAX {
        return Err(BuildError::TimeTooLarge);
    }
    let mut end = match old {
        Some(old) => old.try_clone()?,
        None => Event::new(Tick { at, certain: true }, 0..0, Level::Exact, What::Meta(Meta::EndOfTrack)).ok_or(BuildError::TimeTooLarge)?,
    };
    let (tick, level) = (end.tick(), end.level());
    set_marks(&mut end, Tick { at, certain: tick.certain }, level);
    Ok(Some(end))
}

/// A copy of a list of events.
pub(super) fn copy_events(events: &[Event]) -> Result<Vec<Event>, OutOfMemory> {
    let mut copies = Vec::new();
    mem::reserve_exact(&mut copies, events.len())?;
    for event in events {
        mem::push(&mut copies, event.try_clone()?)?;
    }
    Ok(copies)
}

/// Gives an event another time and level, in its place and without memory. The caller must have refused a time above
/// [`Tick::MAX`] before: with one, the event loses its content.
pub(super) fn set_marks(event: &mut Event, tick: Tick, level: Level) {
    let bytes = event.bytes();
    let what = core::mem::replace(&mut event.what, What::Meta(Meta::EndOfTrack));
    if let Some(new) = Event::new(tick, bytes, level, what) {
        *event = new;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/remake.rs"]
mod tests;
