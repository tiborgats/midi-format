//! All tracks as one stream of events in the order of time.

use alloc::vec::Vec;
use core::{fmt, time::Duration};

use super::{TempoMap, print::Seconds, set, time::Clock};
use crate::{
    mem::{Limit, OutOfMemory, size},
    numbered::{Numbering, count_of},
    smf::{DamageReason, Event, Meta, Tick, Track, What},
    value::{Channel, ordered},
};

/// The place of an event in the file: its track, and its number in that track. [`Music::event`](super::Music::event) gives the
/// event.
///
/// The functions that change a file take an [`EventPlace`](crate::smf::write::EventPlace), which differs only for events after End
/// of Track; its page shows how to convert one to the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Spot {
    /// The number of the track in the file, from 0.
    pub track: usize,
    /// The number of the event in that track, from 0. Events after End of Track count on from the last one before it.
    pub event: usize,
}

ordered!(Spot, |one| (one.track, one.event));

/// An event with its time and its place in the file.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct TimedEvent<'a> {
    /// The event as stored in its track.
    pub event: &'a Event,
    /// When it happens. If the ticks in a track that you built yourself go backwards, an event gets the tick of the one before it,
    /// marked as not certain. The order of a track is never changed.
    pub tick: Tick,
    /// Its time from the start of the piece. `None` if [`TempoMap::time_at`] gives `None`.
    pub time: Option<Duration>,
    /// Its place in the file.
    pub spot: Spot,
    /// Whether it comes after End of Track.
    pub after_end: bool,
    /// The port of its track at this point, set by a [`Meta::Port`] before the event or by the event itself. `None` if none was
    /// set; the track then plays on port 0.
    pub port: Option<u8>,
    /// The channel that a [`Meta::ChannelPrefix`] before it names, for example to give a text to a channel. `None` without one, and
    /// for channel messages: see [`Self::channel`].
    pub prefix: Option<Channel>,
}

impl fmt::Debug for TimedEvent<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { event, tick, time, spot, after_end, port, prefix } = self;
        let end = if *after_end { ", after End of Track" } else { "" };
        write!(f, "TimedEvent({spot:?}, {tick:?}, {}{end}, port: {port:?}, prefix: {prefix:?}, {event:?})", Seconds(*time))
    }
}

impl TimedEvent<'_> {
    /// The channel that the event is for: its own, or that of [`Self::prefix`]. `None` if it has neither.
    #[must_use]
    pub fn channel(&self) -> Option<Channel> {
        match &self.event.what {
            What::Channel(message) => Some(message.channel),
            What::Damaged(DamageReason::DataByteAbove127, bytes) => bytes.first().map(|status| Channel::low_bits(*status)),
            What::SysEx(_)
            | What::Escape(_)
            | What::Meta(_)
            | What::MetaLonger(..)
            | What::Text(..)
            | What::NewLyric(_)
            | What::Sequencer(_)
            | What::UnknownMeta(..)
            | What::Damaged(..) => self.prefix,
        }
    }

    /// The meta event, if it is one with fixed fields, such as a tempo or a time signature; bytes after these fields are ignored.
    /// `None` for texts, unknown meta events, and all other events.
    #[must_use]
    pub const fn meta(&self) -> Option<Meta> {
        self.event.what.meta()
    }

    /// Whether it is a meta event of this type that was too short to be read.
    pub(super) fn is_short_meta(&self, kind: u8) -> bool {
        is_short_meta(&self.event.what, kind)
    }
}

fn is_short_meta(what: &What, kind: u8) -> bool {
    matches!(what, What::Damaged(DamageReason::MetaTooShort, bytes) if bytes.get(1) == Some(&kind))
}

/// The next event of one track.
#[derive(Clone, Copy, Debug)]
struct Head {
    tick: u64,
    track: usize,
    event: usize,
    port: Option<u8>,
    prefix: Option<Channel>,
}

impl Head {
    const fn is_before(&self, other: &Self) -> bool {
        self.tick < other.tick || self.tick == other.tick && self.track < other.track
    }
}

/// The events given by [`Music::events`](super::Music::events). All memory is taken when it is made, so going through it cannot
/// fail.
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # use midi_format::read::{ReadOptions, read};
/// # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
/// # let smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
/// // A file with one note of a quarter, C4, on channel 1.
/// for music in smf.music()? {
///     for timed in music.events()? {
///         // "track 0, event 0, tick 0: channel 1: Note On, key 60, velocity 64"
///         println!("{}, {}: {}", timed.spot, timed.tick, timed.event.what);
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Events<'a> {
    tracks: &'a [Track],
    /// The number of the first of `tracks` in the file.
    first: usize,
    /// A heap with the earliest event in front; one entry for each track that has events left.
    heads: Vec<Head>,
    /// For the times; the view reads the events without them while it is being made.
    clock: Option<Clock<'a>>,
}

impl<'a> Events<'a> {
    pub(super) fn new(tracks: &'a [Track], first: usize, limit: &Limit) -> Result<Self, OutOfMemory> {
        let mut heads = Vec::new();
        limit.reserve_exact(&mut heads, tracks.len())?;
        for (track, content) in tracks.iter().numbered() {
            if let Some((event, _)) = event_at(content, 0) {
                limit.push(&mut heads, Head { tick: event.tick().at, track, event: 0, port: None, prefix: None })?;
                rise(&mut heads);
            }
        }
        Ok(Self { tracks, first, heads, clock: None })
    }

    pub(super) fn with_times(self, tempo: &'a TempoMap) -> Self {
        Self { clock: Some(tempo.clock()), ..self }
    }

    /// How many bytes it holds, the same from its beginning to its end.
    pub(super) fn size(&self) -> u64 {
        size(&self.heads)
    }

    /// The tick of the next event.
    pub(super) fn next_tick(&self) -> Option<u64> {
        self.heads.first().map(|head| head.tick)
    }
}

impl<'a> Iterator for Events<'a> {
    type Item = TimedEvent<'a>;

    // Ends: each call goes on by an event in one track, or takes the track out.
    fn next(&mut self) -> Option<TimedEvent<'a>> {
        let mut head = *self.heads.first()?;
        let track = self.tracks.get(head.track)?;
        let (event, after_end) = event_at(track, head.event)?;
        match (event.what.meta(), &event.what) {
            (Some(Meta::Port(port)), _) => head.port = Some(port),
            (Some(Meta::ChannelPrefix(channel)), _) => head.prefix = Some(channel),
            // F10: the next event with a channel ends the prefix, and so does a further prefix, even
            // one whose channel is impossible or missing.
            (_, What::Channel(_) | What::Damaged(DamageReason::DataByteAbove127 | DamageReason::ChannelPrefix, _)) => {
                head.prefix = None;
            }
            (_, what) if is_short_meta(what, 0x20) => head.prefix = None,
            _ => {}
        }
        let own = event.tick();
        let timed = TimedEvent {
            event,
            tick: Tick { at: head.tick, certain: own.certain && own.at == head.tick },
            time: self.clock.as_mut().and_then(|clock| clock.time_at(head.tick)),
            // Both are places in lists in memory, far below the largest number.
            spot: Spot { track: self.first.saturating_add(head.track), event: head.event },
            after_end,
            port: head.port,
            prefix: head.prefix,
        };
        // At most the number of events in memory.
        head.event = head.event.saturating_add(1);
        if let Some((following, _)) = event_at(track, head.event) {
            head.tick = head.tick.max(following.tick().at);
            set(&mut self.heads, 0, head);
        } else if let Some(last) = self.heads.pop() {
            set(&mut self.heads, 0, last);
        }
        // A single track is in order by itself.
        if self.heads.len() > 1 {
            sink(&mut self.heads);
        }
        Some(timed)
    }

    fn count(self) -> usize {
        count_of(self)
    }
}

/// The event with this number, and whether it comes after End of Track.
pub(super) fn event_at(track: &Track, number: usize) -> Option<(&Event, bool)> {
    match track.events.get(number) {
        Some(event) => Some((event, false)),
        None => track.after_end.get(number.checked_sub(track.events.len())?).map(|event| (event, true)),
    }
}

/// Moves the last entry of the heap forward to its place.
fn rise(heads: &mut [Head]) {
    let Some(mut at) = heads.len().checked_sub(1) else { return };
    let Some(moving) = heads.get(at).copied() else { return };
    // Ends: `parent` lies before `at`.
    while let Some(parent) = at.checked_sub(1).map(|before| before >> 1) {
        match heads.get(parent).copied() {
            Some(above) if moving.is_before(&above) => set(heads, at, above),
            _ => break,
        }
        at = parent;
    }
    set(heads, at, moving);
}

/// Moves the first entry of the heap back to its place.
fn sink(heads: &mut [Head]) {
    let Some(moving) = heads.first().copied() else { return };
    let mut at = 0_usize;
    // Ends: `child` lies behind `at`.
    loop {
        // An entry takes more than two bytes, so twice a place in the list is no overflow.
        let left = at.saturating_mul(2).saturating_add(1);
        let right = left.saturating_add(1);
        let (child, below) = match (heads.get(left).copied(), heads.get(right).copied()) {
            (Some(one), Some(other)) if other.is_before(&one) => (right, other),
            (Some(one), _) => (left, one),
            (None, _) => break,
        };
        if !below.is_before(&moving) {
            break;
        }
        set(heads, at, below);
        at = child;
    }
    set(heads, at, moving);
}
