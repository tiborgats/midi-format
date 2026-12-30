//! Pairs the starts and ends of the notes.

use alloc::vec::Vec;

use super::{Spot, TimedEvent, filled, later, port_number, set};
use crate::{
    mem::{Limit, OutOfMemory, size},
    message::ChannelKind,
    report::Level,
    smf::{DamageReason, Event, Tick, What},
    value::{Channel, U7, U14},
};

/// How hard a key was struck, or how fast it was released.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Velocity {
    /// The value in the note message, 0 to 127.
    pub high: U7,
    /// Seven more bits, for finer steps, if controller 88 came before the note (CA-031). `None` if it did not, or if its value is
    /// damaged.
    pub low: Option<U7>,
}

impl Velocity {
    /// The value in 14 bits, 0 to 16,383. If [`Self::low`] is `None`, the low bits are 0.
    #[must_use]
    pub const fn bits14(self) -> U14 {
        match self.low {
            Some(low) => U14::from_parts(self.high, low),
            None => U14::from_parts(self.high, U7::MIN),
        }
    }
}

/// What ended a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EndedBy {
    /// A Note Off.
    NoteOff,
    /// A Note On with velocity 0. It counts as a Note Off, but has no release velocity.
    VelocityZero,
    /// A channel mode message that ends all notes of its channel: controller 120, or 123 to 127. The note has no Note Off of its
    /// own.
    Mode(U7),
}

/// The end of a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct NoteEnd {
    /// When it ends.
    pub tick: Tick,
    /// The event that ends it.
    pub spot: Spot,
    /// What kind of event that is.
    pub by: EndedBy,
    /// How fast the key was released. `None` if a Note On with velocity 0 or a channel mode message ended the note, since these do
    /// not say it, and if the value in the Note Off is damaged.
    pub release: Option<Velocity>,
}

/// A note: a start with the end that belongs to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Note {
    /// When it begins. [`TempoMap::time_at`](super::TempoMap::time_at) converts it to seconds.
    pub start: Tick,
    /// The event that begins it.
    pub spot: Spot,
    /// The port of its track, from 0: a file with more than 16 channels spreads them over several ports. `None` if the track names
    /// none; it then plays on port 0.
    pub port: Option<u8>,
    /// Its channel.
    pub channel: Channel,
    /// The key; 60 is middle C. `None` if the byte that holds it is damaged. Such a note has no end either.
    pub key: Option<U7>,
    /// How hard it was struck. `None` if the byte that holds it is damaged.
    pub velocity: Option<Velocity>,
    /// When and by what it ends. `None` if the file has no end for it, or if [`Self::key`] is `None`. Your program then has to
    /// decide how long it sounds, for example until the end of its track.
    pub end: Option<NoteEnd>,
    /// Whether another note of the same key began in this track before this one ended; both are marked. The file does not say which
    /// end belongs to which start. The first start gets the first end, so the lengths of the two may be exchanged.
    pub overlaps: bool,
    /// How far the note can be trusted: the worst level of its start, its end, and the pairing of the two (at least `Uncertain`
    /// for notes after End of Track).
    pub level: Level,
}

impl Note {
    /// Its length in ticks, which can be 0. `None` if the end is not known. For seconds see
    /// [`TempoMap::time_between`](super::TempoMap::time_between).
    #[must_use]
    pub fn length(&self) -> Option<u64> {
        self.end?.tick.at.checked_sub(self.start.at)
    }

    /// Whether its Note Off is in another track than its start. Always `false` if a channel mode message ended it.
    #[must_use]
    pub fn ends_in_other_track(&self) -> bool {
        self.end.is_some_and(|end| {
            end.spot.track != self.spot.track && !matches!(end.by, EndedBy::Mode(_))
        })
    }

    fn worsen(&mut self, level: Level) {
        self.level = self.level.max(level);
    }
}

/// A Note Off, or a Note On with velocity 0, that belongs to no note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct UnmatchedEnd {
    /// When it comes.
    pub tick: Tick,
    /// The event.
    pub spot: Spot,
    /// The port of its track. `None` if the track names none.
    pub port: Option<u8>,
    /// Its channel.
    pub channel: Channel,
    /// The key. `None` if its byte is damaged.
    pub key: Option<U7>,
    /// Whether it is a Note Off or a Note On with velocity 0.
    pub by: EndedBy,
    /// The release velocity, `None` in the same cases as [`NoteEnd::release`].
    pub release: Option<Velocity>,
    /// `true` for a Note On with velocity 0 if an unmatched Note Off for the same key follows in the same track with no other start
    /// or end of that key between them. By the standard it is an end, but perhaps it was meant as a note.
    pub perhaps_note: bool,
    /// How far the event can be trusted.
    pub level: Level,
}

/// What was found while starts and ends were paired.
///
/// Chapter E of `docs/research/faults.md` describes these cases, and which programs write such files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NoteFindingKind {
    /// A Note On with velocity 0 that was perhaps meant as a note: see [`UnmatchedEnd::perhaps_note`].
    PerhapsNote,
    /// The file has no end for the note.
    NoEnd,
    /// Another note of the same key began before this one ended: see [`Note::overlaps`].
    Overlap,
    /// An end that belongs to no note.
    NoStart,
    /// The end of the note is in another track.
    EndInOtherTrack,
    /// The note has no Note Off and ends at a channel mode message, which the standard does not allow as a replacement.
    EndedByMode,
}

impl NoteFindingKind {
    /// The level that this finding alone gives to a paired note (unmatched ends keep their event's own level).
    #[must_use]
    pub const fn level(self) -> Level {
        match self {
            Self::NoStart | Self::EndedByMode => Level::Repaired,
            Self::PerhapsNote | Self::NoEnd | Self::Overlap | Self::EndInOtherTrack => {
                Level::Uncertain
            }
        }
    }
}

/// What a finding is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum About {
    /// The note at this index of [`Notes::all`].
    Note(usize),
    /// The end at this index of [`Notes::unmatched_ends`].
    End(usize),
}

/// One finding about one note or end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NoteFinding {
    /// What was found.
    pub kind: NoteFindingKind,
    /// The note or end.
    pub about: About,
}

/// A stretch in which a note perhaps sounded: from a Note On with velocity 0 to the Note Off that follows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Perhaps {
    pub from: u64,
    pub to: u64,
}

/// All notes of a piece, and what was found while they were paired. [`Music::notes`](super::Music::notes) gives it.
///
/// A MIDI file stores no notes, only the events Note On and Note Off. The crate pairs them: the first start of a key gets the first
/// end of the same key, on the same channel and port, looked for first in the same track and then in the others. No note is left
/// out. If the file has no end for a note, its [`Note::end`] is `None`.
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # use midi_format::read::{ReadOptions, read};
/// # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
/// # let smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
/// // A file with one note of a quarter, C4, on channel 1.
/// for music in smf.music()? {
///     let notes = music.notes();
///     for note in notes.all().iter().filter(|note| note.end.is_none()) {
///         println!("the end of the note at tick {} is not known", note.start.at);
///     }
///     // Those that sound between the ticks 48 and 60.
///     assert_eq!(notes.in_window(48, 60).count(), 1);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Notes {
    list: Vec<Note>,
    unmatched: Vec<UnmatchedEnd>,
    /// In the order of `from`.
    perhaps: Vec<Perhaps>,
    findings: Vec<NoteFinding>,
}

impl Notes {
    /// All notes in the order of their starts: by tick, then by track, then by place in the track.
    #[must_use]
    pub fn all(&self) -> &[Note] {
        &self.list
    }

    /// The ends that belong to no note, in the same order.
    #[must_use]
    pub fn unmatched_ends(&self) -> &[UnmatchedEnd] {
        &self.unmatched
    }

    /// One for each of the unmatched ends that was perhaps a note, in the same order.
    pub(super) fn perhaps(&self) -> &[Perhaps] {
        &self.perhaps
    }

    /// What was unusual about the notes, such as a missing end or an overlap, in the same order. This is separate from the
    /// [`report`](crate::report) of the reader, and does not make the file less certain.
    #[must_use]
    pub fn findings(&self) -> &[NoteFinding] {
        &self.findings
    }

    /// The notes that sound between tick `from` and tick `to`, `to` not included, even if they began before `from`. Every note
    /// without a known end that began before `to` is included. A note that ends exactly at `from` is not, unless it has length 0.
    /// There are none if `to` is not after `from`.
    pub fn in_window(&self, from: u64, to: u64) -> impl Iterator<Item = &Note> {
        let count = if from < to {
            self.list.partition_point(|note| note.start.at < to)
        } else {
            0
        };
        self.list.iter().take(count).filter(move |note| {
            note.start.at >= from || note.end.is_none_or(|end| end.tick.at > from)
        })
    }

    /// When the last note ends. It is certain only if the ends of all notes are. `None` if there is no note, or if one of them has no
    /// known end.
    #[must_use]
    pub fn last_end(&self) -> Option<Tick> {
        if self.list.iter().any(|note| note.end.is_none()) {
            return None;
        }
        self.list
            .iter()
            .filter_map(|note| note.end)
            .map(|end| end.tick)
            .reduce(later)
    }
}

/// No place in any list: [`number_of`] gives only smaller ones. Places take four bytes, because the slots of a port are many.
const NONE: u32 = u32::MAX;

/// A mark in a slot, no place in a list either.
const DAMAGED: u32 = NONE.saturating_sub(1);

/// The number that the next entry of a list gets. A list that is too long for such numbers takes some hundred gigabytes: it counts as
/// too little memory.
fn number_of<T>(list: &[T]) -> Result<u32, OutOfMemory> {
    u32::try_from(list.len())
        .ok()
        .filter(|number| *number < DAMAGED)
        .ok_or(OutOfMemory)
}

/// The place in a list that a number means. [`NONE`] and [`DAMAGED`] are behind the end of every list.
fn place(number: u32) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

/// A queue of open notes for each port, channel and key. Used again for every piece of a file, and
/// never cleared as a whole: an entry of an earlier round counts as empty.
#[derive(Debug)]
pub(super) struct Keys {
    round: u32,
    /// The place in `opened` of each port that was met, by [`port_number`], up to the highest of them.
    ports: Vec<Option<u8>>,
    opened: Vec<Port>,
}

/// What is kept for a port. Each has its own list, so that none is copied when a further port comes.
#[derive(Debug)]
struct Port {
    /// For each channel and key.
    slots: Vec<Slot>,
    /// What controller 88 gave for the next velocity, for each channel.
    prefixes: [LowBits; 16],
}

/// Low bits of a velocity that wait for their note.
#[derive(Clone, Copy, Debug)]
struct LowBits {
    round: u32,
    /// `None` if they were sent, but cannot be read.
    low: Option<U7>,
    level: Level,
}

impl LowBits {
    const NONE: Self = Self {
        round: 0,
        low: None,
        level: Level::Exact,
    };
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    round: u32,
    first: u32,
    last: u32,
}

impl Slot {
    /// Of a round that never is: the first one is 1.
    const NEW: Self = Self {
        round: 0,
        first: NONE,
        last: NONE,
    };
}

impl Keys {
    pub(super) const fn new() -> Self {
        Self {
            round: 0,
            ports: Vec::new(),
            opened: Vec::new(),
        }
    }

    /// Begins a round with every queue empty.
    fn begin(&mut self) {
        self.round = self.round.checked_add(1).unwrap_or_else(|| {
            // After 2^32 rounds, some for each track, their numbers begin again: nothing of an earlier one may stay.
            for port in &mut self.opened {
                port.slots.fill(Slot::NEW);
                port.prefixes = [LowBits::NONE; 16];
            }
            1
        });
    }

    /// Makes room for a port that was not met before.
    fn open(&mut self, port: Option<u8>, limit: &Limit) -> Result<(), OutOfMemory> {
        let at = port_number(port);
        // Ends: each round adds one of the at most 256 ports.
        while self.ports.len() <= at {
            limit.push(&mut self.ports, None)?;
        }
        if let Some(number @ None) = self.ports.get_mut(at) {
            let slots = filled(16 * 128, Slot::NEW, limit)?;
            // There are at most 256 ports, so the number of those before this one fits.
            *number = u8::try_from(self.opened.len()).ok();
            limit.push(
                &mut self.opened,
                Port {
                    slots,
                    prefixes: [LowBits::NONE; 16],
                },
            )?;
        }
        Ok(())
    }

    fn port(&mut self, port: Option<u8>) -> Option<&mut Port> {
        let number = (*self.ports.get(port_number(port))?)?;
        self.opened.get_mut(usize::from(number))
    }

    fn slot(&mut self, port: Option<u8>, channel: Channel, key: U7) -> Option<&mut Slot> {
        let round = self.round;
        let slot = self
            .port(port)?
            .slots
            .get_mut(usize::from(channel.get()) << 7 | usize::from(key.get()))?;
        if slot.round != round {
            *slot = Slot {
                round,
                first: NONE,
                last: NONE,
            };
        }
        Some(slot)
    }

    fn set_prefix(&mut self, port: Option<u8>, channel: Channel, low: Option<U7>, level: Level) {
        let round = self.round;
        if let Some(port) = self.port(port) {
            set(
                &mut port.prefixes,
                usize::from(channel.get()),
                LowBits { round, low, level },
            );
        }
    }

    /// The low bits for this note, and how far they can be trusted. They hold for one note only.
    fn take_prefix(&mut self, port: Option<u8>, channel: Channel) -> (Option<U7>, Level) {
        let prefix = self
            .port(port)
            .and_then(|port| port.prefixes.get_mut(usize::from(channel.get())));
        let prefix = prefix.map_or(LowBits::NONE, |prefix| {
            core::mem::replace(prefix, LowBits::NONE)
        });
        if prefix.round == self.round {
            (prefix.low, prefix.level)
        } else {
            (None, Level::Exact)
        }
    }
}

/// What a channel event means for the notes.
enum Sound {
    Start {
        key: Option<U7>,
        velocity: Option<U7>,
    },
    End {
        key: Option<U7>,
        by: EndedBy,
        release: Option<U7>,
    },
    /// `None` if they are damaged.
    LowBits(Option<U7>),
    Mode(U7),
    /// A damaged controller that was perhaps a channel mode message. If even its number cannot be read, it
    /// was perhaps controller 88 too.
    PerhapsMode {
        perhaps_bits: bool,
    },
}

fn sound(event: &Event) -> Option<(Channel, Sound)> {
    match &event.what {
        What::Channel(message) => {
            let sound = match message.kind {
                ChannelKind::NoteOn { key, .. } if message.is_note_end() => Sound::End {
                    key: Some(key),
                    by: EndedBy::VelocityZero,
                    release: None,
                },
                ChannelKind::NoteOn { key, velocity } => Sound::Start {
                    key: Some(key),
                    velocity: Some(velocity),
                },
                ChannelKind::NoteOff { key, velocity } => Sound::End {
                    key: Some(key),
                    by: EndedBy::NoteOff,
                    release: Some(velocity),
                },
                ChannelKind::Control { controller, value } => match controller.get() {
                    88 => Sound::LowBits(Some(value)),
                    120 | 123..=127 => Sound::Mode(controller),
                    _ => return None,
                },
                _ => return None,
            };
            Some((message.channel, sound))
        }
        What::Damaged(DamageReason::DataByteAbove127, bytes) => {
            let status = *bytes.first()?;
            // Of a controller message these are the controller and its value.
            let key = bytes.get(1).copied().and_then(U7::new);
            let velocity = bytes.get(2).copied().and_then(U7::new);
            let sound = match status & 0xF0 {
                0x80 => Sound::End {
                    key,
                    by: EndedBy::NoteOff,
                    release: velocity,
                },
                0x90 if velocity == Some(U7::MIN) => Sound::End {
                    key,
                    by: EndedBy::VelocityZero,
                    release: None,
                },
                0x90 => Sound::Start { key, velocity },
                0xB0 => match key.map(U7::get) {
                    Some(88) => Sound::LowBits(None),
                    None => Sound::PerhapsMode { perhaps_bits: true },
                    Some(120 | 123..=127) => Sound::PerhapsMode {
                        perhaps_bits: false,
                    },
                    _ => return None,
                },
                _ => return None,
            };
            Some((Channel::low_bits(status), sound))
        }
        What::SysEx(_)
        | What::Escape(_)
        | What::Meta(_)
        | What::MetaLonger(..)
        | What::Text(..)
        | What::NewLyric(_)
        | What::Sequencer(_)
        | What::UnknownMeta(..)
        | What::Damaged(..) => None,
    }
}

/// One note event in the order of the whole piece.
#[derive(Clone, Copy, Debug)]
struct Step {
    what: StepKind,
    /// The next step of the same track.
    next: u32,
}

/// What it is, with its number in the list of its kind.
#[derive(Clone, Copy, Debug)]
enum StepKind {
    Start(u32),
    End(u32),
    Mode(u32),
    PerhapsMode { port: Option<u8>, channel: Channel },
}

#[derive(Clone, Copy, Debug)]
struct Chain {
    first: u32,
    last: u32,
}

#[derive(Clone, Copy, Debug)]
struct End {
    end: UnmatchedEnd,
    matched: bool,
    /// The last channel mode message before the end, in whatever track.
    mode: u32,
    /// If it was perhaps a note, the place of the Note Off that follows it.
    perhaps_until: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
struct Mode {
    end: NoteEnd,
    port: Option<u8>,
    channel: Channel,
    level: Level,
}

/// All note events of a piece, sorted by kind. Give it each event with [`Self::take`], then call [`Self::pair`].
///
/// The time grows with the number of note events alone, however many notes of one key are open: they are gone through at most six
/// times, each time with a queue for every key.
pub(super) struct Heard {
    notes: Vec<Note>,
    ends: Vec<End>,
    modes: Vec<Mode>,
    steps: Vec<Step>,
    /// The steps of each track.
    chains: Vec<Chain>,
    /// For each note how it waits for its end.
    waiting: Vec<Waiting>,
    /// How many notes have got an end that is an event of their own, and so how many ends belong to a note.
    paired: usize,
}

#[derive(Clone, Copy, Debug)]
struct Waiting {
    /// The next open note of its key.
    next: u32,
    /// Whether a mode message ended the note before its key began again in the same track. Only an end before that message can
    /// still belong to it, and only one in another track.
    closed: bool,
    /// The last channel mode message before the note, in whatever track, and how far it can be trusted.
    mode: u32,
    mode_level: Level,
}

impl Waiting {
    const NEW: Self = Self {
        next: NONE,
        closed: false,
        mode: NONE,
        mode_level: Level::Exact,
    };
}

impl Heard {
    pub(super) fn new(tracks: usize, keys: &mut Keys, limit: &Limit) -> Result<Self, OutOfMemory> {
        keys.begin();
        let chains = filled(
            tracks,
            Chain {
                first: NONE,
                last: NONE,
            },
            limit,
        )?;
        let (notes, ends, modes, steps, waiting) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        Ok(Self {
            notes,
            ends,
            modes,
            steps,
            chains,
            waiting,
            paired: 0,
        })
    }

    /// Takes the next event of the piece. `track` counts from the first track of the piece.
    pub(super) fn take(
        &mut self,
        timed: &TimedEvent<'_>,
        track: usize,
        keys: &mut Keys,
        limit: &Limit,
    ) -> Result<(), OutOfMemory> {
        let Some((channel, sound)) = sound(timed.event) else {
            return Ok(());
        };
        let (port, tick, spot) = (timed.port, timed.tick, timed.spot);
        keys.open(port, limit)?;
        // B7 (c): what stands behind End of Track counts for the notes, but not for certain.
        let level = timed.event.level().max(if timed.after_end {
            Level::Uncertain
        } else {
            Level::Exact
        });
        let what = match sound {
            Sound::LowBits(low) => {
                // Bits were sent that nobody can read.
                let level = if low.is_none() {
                    level.max(Level::Repaired)
                } else {
                    level
                };
                keys.set_prefix(port, channel, low, level);
                None
            }
            Sound::Start { key, velocity } => {
                let (low, prefix) = keys.take_prefix(port, channel);
                let level = level.max(prefix);
                let velocity = velocity.map(|high| Velocity { high, low });
                let note = Note {
                    start: tick,
                    spot,
                    port,
                    channel,
                    key,
                    velocity,
                    end: None,
                    overlaps: false,
                    level,
                };
                let number = number_of(&self.notes)?;
                limit.push(&mut self.notes, note)?;
                limit.push(&mut self.waiting, Waiting::NEW)?;
                Some(StepKind::Start(number))
            }
            Sound::End { key, by, release } => {
                let (low, prefix) = keys.take_prefix(port, channel);
                let level = level.max(prefix);
                let release = release.map(|high| Velocity { high, low });
                let end = UnmatchedEnd {
                    tick,
                    spot,
                    port,
                    channel,
                    key,
                    by,
                    release,
                    perhaps_note: false,
                    level,
                };
                let number = number_of(&self.ends)?;
                limit.push(
                    &mut self.ends,
                    End {
                        end,
                        matched: false,
                        mode: NONE,
                        perhaps_until: None,
                    },
                )?;
                Some(StepKind::End(number))
            }
            Sound::Mode(controller) => {
                let end = NoteEnd {
                    tick,
                    spot,
                    by: EndedBy::Mode(controller),
                    release: None,
                };
                let number = number_of(&self.modes)?;
                limit.push(
                    &mut self.modes,
                    Mode {
                        end,
                        port,
                        channel,
                        level,
                    },
                )?;
                Some(StepKind::Mode(number))
            }
            Sound::PerhapsMode { perhaps_bits } => {
                if perhaps_bits {
                    let (low, _) = keys.take_prefix(port, channel);
                    keys.set_prefix(port, channel, low, Level::Uncertain);
                }
                Some(StepKind::PerhapsMode { port, channel })
            }
        };
        what.map_or(Ok(()), |what| self.add(what, track, limit))
    }

    /// Pairs starts and ends.
    pub(super) fn pair(mut self, keys: &mut Keys, limit: &Limit) -> Result<Notes, OutOfMemory> {
        self.find_modes(keys);
        self.pair_inside(keys);
        // Without a note that is still open, neither of the two finds anything to do.
        if self.paired < self.notes.len() {
            if self.chains.len() > 1 {
                self.pair_across(keys);
            }
            self.end_by_mode(keys);
        }
        self.look_for_silent_notes(keys);
        self.finish(limit)
    }

    /// Adds a step to the piece and to its track.
    fn add(&mut self, what: StepKind, track: usize, limit: &Limit) -> Result<(), OutOfMemory> {
        let number = number_of(&self.steps)?;
        limit.push(&mut self.steps, Step { what, next: NONE })?;
        if let Some(chain) = self.chains.get_mut(track) {
            match self.steps.get_mut(place(chain.last)) {
                Some(before) => before.next = number,
                None => chain.first = number,
            }
            chain.last = number;
        }
        Ok(())
    }

    /// Notes for each start and end the last channel mode message before it. The slot of key 0 holds it for the whole channel.
    fn find_modes(&mut self, keys: &mut Keys) {
        if self.modes.is_empty() {
            return;
        }
        keys.begin();
        for step in &self.steps {
            match step.what {
                StepKind::Mode(number) => {
                    let Some(mode) = self.modes.get(place(number)) else {
                        continue;
                    };
                    if let Some(slot) = keys.slot(mode.port, mode.channel, U7::MIN) {
                        slot.first = number;
                    }
                }
                StepKind::Start(number) => {
                    let at = place(number);
                    let (Some(note), Some(waiting)) =
                        (self.notes.get(at), self.waiting.get_mut(at))
                    else {
                        continue;
                    };
                    let Some(slot) = keys.slot(note.port, note.channel, U7::MIN) else {
                        continue;
                    };
                    if let Some(mode) = self.modes.get(place(slot.first)) {
                        (waiting.mode, waiting.mode_level) = (slot.first, mode.level);
                    }
                }
                StepKind::End(number) => {
                    let Some(End { end, mode, .. }) = self.ends.get_mut(place(number)) else {
                        continue;
                    };
                    if let Some(slot) = keys.slot(end.port, end.channel, U7::MIN) {
                        *mode = slot.first;
                    }
                }
                StepKind::PerhapsMode { .. } => {}
            }
        }
    }

    /// First start with first end, each track for itself.
    fn pair_inside(&mut self, keys: &mut Keys) {
        for chain in &self.chains {
            keys.begin();
            let mut at = chain.first;
            // Ends: `next` always lies behind its step, and `NONE` behind them all.
            while let Some(step) = self.steps.get(place(at)) {
                if pair(
                    step.what,
                    true,
                    keys,
                    &mut self.notes,
                    &mut self.ends,
                    &mut self.waiting,
                ) {
                    // At most the number of notes; below too.
                    self.paired = self.paired.saturating_add(1);
                }
                at = step.next;
            }
        }
    }

    /// Pairs what is left over, over all tracks. An end that is left over in a track comes before every note that is left open
    /// there, and never between a closed one and the message that closed it, so an end and its note always come from different
    /// tracks.
    fn pair_across(&mut self, keys: &mut Keys) {
        keys.begin();
        for step in &self.steps {
            if pair(
                step.what,
                false,
                keys,
                &mut self.notes,
                &mut self.ends,
                &mut self.waiting,
            ) {
                self.paired = self.paired.saturating_add(1);
            }
        }
    }

    /// Ends what is still open at the next channel mode message of its channel, going backwards. The slot of key 0 holds that
    /// message for the whole channel as its first entry, and as its last one whether there is a damaged event before it that
    /// perhaps ended the note.
    fn end_by_mode(&mut self, keys: &mut Keys) {
        if self.modes.is_empty() {
            return;
        }
        keys.begin();
        for step in self.steps.iter().rev() {
            match step.what {
                StepKind::Mode(number) => {
                    let Some(mode) = self.modes.get(place(number)) else {
                        continue;
                    };
                    if let Some(slot) = keys.slot(mode.port, mode.channel, U7::MIN) {
                        (slot.first, slot.last) = (number, NONE);
                    }
                }
                StepKind::PerhapsMode { port, channel } => {
                    if let Some(slot) = keys.slot(port, channel, U7::MIN) {
                        slot.last = DAMAGED;
                    }
                }
                StepKind::Start(number) => {
                    let Some(note) = self.notes.get_mut(place(number)) else {
                        continue;
                    };
                    let Some(slot) = keys.slot(note.port, note.channel, U7::MIN) else {
                        continue;
                    };
                    // Where the key is not known, an end of its own may be there and go unseen.
                    let open = note.end.is_none() && note.key.is_some();
                    if let Some(mode) = self.modes.get(place(slot.first)).filter(|_| open) {
                        note.end = Some(mode.end);
                        note.worsen(mode.level);
                        if slot.last == DAMAGED {
                            note.worsen(Level::Uncertain);
                        }
                    }
                    // With a velocity of 0 it would have been an end.
                    if note.velocity.is_none() {
                        slot.last = DAMAGED;
                    }
                }
                StepKind::End(number) => {
                    let Some(End { end, .. }) = self
                        .ends
                        .get(place(number))
                        .filter(|end| end.end.key.is_none())
                    else {
                        continue;
                    };
                    if let Some(slot) = keys.slot(end.port, end.channel, U7::MIN) {
                        slot.last = DAMAGED;
                    }
                }
            }
        }
    }

    /// Finds a Note On with velocity 0 that ends nothing, and after it a Note Off that ends nothing either. The slot of the key
    /// holds the first of the two.
    fn look_for_silent_notes(&mut self, keys: &mut Keys) {
        if self.paired == self.ends.len() {
            return;
        }
        for chain in &self.chains {
            keys.begin();
            let mut at = chain.first;
            // Ends: as in `pair_inside`.
            while let Some(step) = self.steps.get(place(at)) {
                at = step.next;
                match step.what {
                    StepKind::Start(number) => {
                        let Some(note) = self.notes.get(place(number)) else {
                            continue;
                        };
                        let Some(key) = note.key else { continue };
                        if let Some(slot) = keys.slot(note.port, note.channel, key) {
                            slot.first = NONE;
                        }
                    }
                    StepKind::End(number) => {
                        let Some(End { end, matched, .. }) = self.ends.get(place(number)).copied()
                        else {
                            continue;
                        };
                        let Some(key) = end.key else { continue };
                        let Some(slot) = keys.slot(end.port, end.channel, key) else {
                            continue;
                        };
                        let before = slot.first;
                        slot.first = if !matched && end.by == EndedBy::VelocityZero {
                            number
                        } else {
                            NONE
                        };
                        if !matched
                            && end.by == EndedBy::NoteOff
                            && let Some(silent) = self.ends.get_mut(place(before))
                        {
                            silent.end.perhaps_note = true;
                            silent.perhaps_until = Some(end.tick.at);
                        }
                    }
                    StepKind::Mode(_) | StepKind::PerhapsMode { .. } => {}
                }
            }
        }
    }

    /// Sets the levels and lists what was found.
    fn finish(mut self, limit: &Limit) -> Result<Notes, OutOfMemory> {
        let (mut unmatched, mut perhaps, mut findings) = (Vec::new(), Vec::new(), Vec::new());
        for step in &self.steps {
            match step.what {
                StepKind::Start(number) => {
                    let Some(note) = self.notes.get_mut(place(number)) else {
                        continue;
                    };
                    let by_mode = note
                        .end
                        .is_some_and(|end| matches!(end.by, EndedBy::Mode(_)));
                    for (found, kind) in [
                        (note.end.is_none(), NoteFindingKind::NoEnd),
                        (note.overlaps, NoteFindingKind::Overlap),
                        (note.ends_in_other_track(), NoteFindingKind::EndInOtherTrack),
                        (by_mode, NoteFindingKind::EndedByMode),
                    ] {
                        if found {
                            note.worsen(kind.level());
                            limit.push(
                                &mut findings,
                                NoteFinding {
                                    kind,
                                    about: About::Note(place(number)),
                                },
                            )?;
                        }
                    }
                }
                StepKind::End(number) => {
                    let end = self.ends.get(place(number)).copied();
                    let Some(End {
                        end,
                        matched: false,
                        perhaps_until,
                        ..
                    }) = end
                    else {
                        continue;
                    };
                    let about = About::End(unmatched.len());
                    limit.push(&mut unmatched, end)?;
                    limit.push(
                        &mut findings,
                        NoteFinding {
                            kind: NoteFindingKind::NoStart,
                            about,
                        },
                    )?;
                    if let Some(to) = perhaps_until {
                        limit.push(
                            &mut perhaps,
                            Perhaps {
                                from: end.tick.at,
                                to,
                            },
                        )?;
                        limit.push(
                            &mut findings,
                            NoteFinding {
                                kind: NoteFindingKind::PerhapsNote,
                                about,
                            },
                        )?;
                    }
                }
                StepKind::Mode(_) | StepKind::PerhapsMode { .. } => {}
            }
        }
        let Self {
            notes,
            ends,
            modes,
            steps,
            chains,
            waiting,
            paired: _,
        } = self;
        for given_back in [
            size(&ends),
            size(&modes),
            size(&steps),
            size(&chains),
            size(&waiting),
        ] {
            limit.less(given_back);
        }
        Ok(Notes {
            list: notes,
            unmatched,
            perhaps,
            findings,
        })
    }
}

/// Puts an open note into the queue of its key, or gives an end to the first one in the queue. If there is a mode message between
/// the note and those in the queue, that message has ended them. `true` if a note has got its end.
fn pair(
    what: StepKind,
    inside: bool,
    keys: &mut Keys,
    notes: &mut [Note],
    ends: &mut [End],
    waiting: &mut [Waiting],
) -> bool {
    match what {
        StepKind::Start(number) => {
            let Some(note) = notes.get_mut(place(number)) else {
                return false;
            };
            let (None, Some(key)) = (note.end, note.key) else {
                return false;
            };
            let Some(slot) = keys.slot(note.port, note.channel, key) else {
                return false;
            };
            let Some(own) = waiting.get_mut(place(number)) else {
                return false;
            };
            own.next = NONE;
            let Waiting {
                mode, mode_level, ..
            } = *own;
            if waiting
                .get(place(slot.last))
                .is_some_and(|last| slot.first != NONE && last.mode != mode)
            {
                // Were it no mode message, the first end would not belong to this note.
                note.worsen(mode_level);
                // Ends: each round takes a note out of the queue, and behind the last one is `NONE`.
                while let Some(closed) = waiting.get_mut(place(slot.first)) {
                    closed.closed = true;
                    slot.first = closed.next;
                }
            }
            if slot.first == NONE {
                slot.first = number;
            } else {
                // Those before the last were marked when the last one came.
                note.overlaps |= inside;
                if let Some(before) = waiting.get_mut(place(slot.last)) {
                    before.next = number;
                }
                if let Some(before) = notes.get_mut(place(slot.last)) {
                    before.overlaps |= inside;
                }
            }
            slot.last = number;
            false
        }
        StepKind::End(number) => {
            let Some(End {
                end, matched, mode, ..
            }) = ends.get_mut(place(number))
            else {
                return false;
            };
            if *matched {
                return false;
            }
            let Some(key) = end.key else { return false };
            let Some(slot) = keys.slot(end.port, end.channel, key) else {
                return false;
            };
            // A mode message before this end closed them.
            // Ends: each round takes a note out of the queue.
            while let Some(closed) = waiting
                .get(place(slot.first))
                .filter(|first| first.closed && first.mode != *mode)
            {
                slot.first = closed.next;
            }
            let Some(note) = notes.get_mut(place(slot.first)) else {
                return false;
            };
            slot.first = waiting
                .get(place(slot.first))
                .map_or(NONE, |waiting| waiting.next);
            note.end = Some(NoteEnd {
                tick: end.tick,
                spot: end.spot,
                by: end.by,
                release: end.release,
            });
            note.worsen(end.level);
            *matched = true;
            true
        }
        StepKind::Mode(_) | StepKind::PerhapsMode { .. } => false,
    }
}
