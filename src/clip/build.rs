//! Building a clip: create one, add events to it, and decide about what a reader found uncertain or damaged.
//!
//! Values that the format cannot hold are refused when you add them. The places of tempos and time signatures depend on everything
//! before them, so [`Clip::write`] checks these; [`Clip::settle_places`] corrects them.

use alloc::vec::Vec;
use core::{
    fmt,
    num::{NonZeroU8, NonZeroU16, NonZeroU32},
};

use super::{
    Clip, ClipEvent, ClipMessage, ClipPlace,
    parts::Shape,
    plan::{Begun, End, NO_RELEASE, counts_for_notes, notes_in, notes_of, release_of},
    rules::{Beat, Grid, check, is_profile, is_right_profile, look},
};
use crate::{
    mem::{self, Limit, OutOfMemory},
    message::{
        ChannelKind, ChannelMessage,
        packet::{
            Address, Attribute, CutFault, Denominator, Flex, FlexKind, FlexText, FlexTimeSignature,
            Packet, PacketMessage, Stream, SysEx7, SysEx8, Utility, Voice1, Voice2, Voice2Kind,
        },
        sysex::{Frame, SysExFault},
        universal::{Muid, SetProfileOn, Universal, UniversalMessage},
    },
    music::print::Digits,
    numbered::Numbering,
    report::Level,
    smf::{
        Tick,
        build::{BuildError, Rounded, divide_rounded},
        edit::{EditError, OpenEnd},
        write::{At, Change, ChangeKind, LeftOut},
    },
    value::{Channel, Group, U7, U14, ordered},
};

impl From<CutFault> for BuildError {
    fn from(fault: CutFault) -> Self {
        match fault {
            CutFault::TooLong => Self::TooLong,
            CutFault::NoManufacturer
            | CutFault::Byte
            | CutFault::Zero
            | CutFault::ByteOrderMark => Self::Impossible,
        }
    }
}

impl From<SysExFault> for BuildError {
    fn from(fault: SysExFault) -> Self {
        match fault {
            SysExFault::Memory => Self::Memory,
            SysExFault::StatusByte | SysExFault::Count | SysExFault::NotDefined => Self::Impossible,
        }
    }
}

const fn certain(at: u64) -> Tick {
    Tick { at, certain: true }
}

impl ClipMessage {
    /// Makes a message from all its packets.
    ///
    /// Refused are incomplete and damaged messages, Property Exchange, a tempo, time signature, or metronome that is not for its
    /// whole group, System Exclusive without a full manufacturer number, a text that is not UTF-8, too long, contains a zero byte,
    /// or begins with a byte order mark, and packets that the writer adds by itself: clockstamps, NOOP, ticks per quarter note,
    /// Start and End of Clip.
    pub fn new(packets: &[Packet]) -> Result<Self, BuildError> {
        Self::whole(packets.iter().copied())
    }

    fn checked(self) -> Result<Self, BuildError> {
        match look(&self, &self.message())? {
            (_, Shape::NoEnd | Shape::Broken) => Err(BuildError::Impossible),
            (Some(why), Shape::Whole) => Err(why.into()),
            (None, Shape::Whole) => Ok(self),
        }
    }

    /// The message of these packets. `None` if there are none.
    pub(super) fn joined(
        mut packets: impl Iterator<Item = Packet>,
    ) -> Result<Option<Self>, OutOfMemory> {
        let Some(first) = packets.next() else {
            return Ok(None);
        };
        let mut message = Self::read(first);
        for packet in packets {
            message.add(&Limit::new(None), packet)?;
        }
        Ok(Some(message))
    }

    /// The same, if it is allowed in a clip.
    fn whole(packets: impl Iterator<Item = Packet>) -> Result<Self, BuildError> {
        Self::joined(packets)?
            .ok_or(BuildError::Impossible)?
            .checked()
    }

    /// A System Exclusive message of MIDI 1.0. `message` begins with the manufacturer number and has neither `F0` nor `F7`.
    pub fn sysex7(group: Group, message: &[u8]) -> Result<Self, BuildError> {
        Self::whole(SysEx7::cut(group, message)?)
    }

    /// A System Exclusive 8 message, whose bytes can have all 8 bits. `message` begins with the two bytes of
    /// [`Manufacturer16`](crate::message::packet::Manufacturer16). `stream` tells apart messages that are sent at the same time;
    /// use 0 if there is only one.
    pub fn sysex8(group: Group, stream: u8, message: &[u8]) -> Result<Self, BuildError> {
        Self::whole(SysEx8::cut(group, stream, message)?)
    }

    /// A text, such as a name or a lyric, for a whole group or for one channel.
    ///
    /// The standard wants a letter and its accent as one character (NFC). If the text has them apart, [`Clip::write`] joins them
    /// and lists that as a change.
    pub fn text(
        group: Group,
        address: Address,
        kind: FlexText,
        text: &str,
    ) -> Result<Self, BuildError> {
        Self::whole(Flex::cut(group, address, kind, text)?)
    }
}

/// A note for [`AddingToClip::note`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct NewClipNote {
    /// When it begins, in ticks from the beginning of the clip.
    pub start: u64,
    /// How long it lasts, in ticks.
    pub length: u64,
    /// Its group.
    pub group: Group,
    /// Its channel in that group.
    pub channel: Channel,
    /// The key; 60 is middle C.
    pub key: U7,
    /// How hard it is struck, 0 to 65,535.
    pub velocity: u16,
    /// How fast it is released, 0 to 65,535. `None` if you do not know: 32,768 is then written, as the standard sets it.
    pub release: Option<u16>,
}

impl NewClipNote {
    /// Creates a note with unknown release velocity (`release: None`, written as 32,768).
    #[must_use]
    pub const fn new(
        start: u64,
        length: u64,
        group: Group,
        channel: Channel,
        key: U7,
        velocity: u16,
    ) -> Self {
        Self {
            start,
            length,
            group,
            channel,
            key,
            velocity,
            release: None,
        }
    }

    /// Returns a copy with [`Self::release`] set to `Some(release)`.
    #[must_use]
    pub const fn with_release(self, release: u16) -> Self {
        Self {
            release: Some(release),
            ..self
        }
    }
}

/// A tempo or time signature that [`Clip::settle_places`] has moved.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct MovedBeat {
    /// Its place in the clip before the move.
    pub at: ClipPlace,
    /// Its tick before.
    pub from: u64,
    /// Its tick now.
    pub to: u64,
    /// How much later everything after it now comes; below 0, how much earlier. The unit is 10 ns divided by the ticks in a quarter
    /// note. 0 for a time signature. `None` for the first tempo of a group, since the length of the time before it is not known.
    pub later: Option<i128>,
}

impl fmt::Debug for MovedBeat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            at,
            from,
            to,
            later,
        } = self;
        write!(
            f,
            "MovedBeat {{ at: {at:?}, from: {from}, to: {to}, later: "
        )?;
        match later {
            Some(later) => write!(
                f,
                "{}{} }}",
                if *later < 0 { "-" } else { "" },
                Digits(later.unsigned_abs())
            ),
            None => f.write_str("None }"),
        }
    }
}

/// The order of events at the same tick. Within one rank it is the order in which they were added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rank {
    /// A tempo, then a time signature, at the front of a part.
    Tempo,
    Meter,
    /// The end of an earlier note.
    End,
    Any,
}

ordered!(Rank, |one| one.number());

impl Rank {
    const fn number(self) -> u8 {
        match self {
            Self::Tempo => 0,
            Self::Meter => 1,
            Self::End => 2,
            Self::Any => 3,
        }
    }

    /// The rank of an event that is no end of a new note. `front` is the tick at which the part begins.
    fn of(tick: u64, front: u64, message: &ClipMessage) -> Self {
        if tick > front {
            return Self::Any;
        }
        match Beat::of(&message.message()) {
            Some(Beat::Tempo(_)) => Self::Tempo,
            Some(Beat::Meter(..)) => Self::Meter,
            None => Self::Any,
        }
    }

    /// The tick and the rank of an event that is in the clip.
    fn key_of(event: &ClipEvent, front: u64) -> (u64, Self) {
        let tick = event.tick().at;
        (tick, Self::of(tick, front, &event.message))
    }
}

#[derive(Clone, Copy)]
struct Order {
    tick: u64,
    rank: Rank,
    /// The place in the list of the new events.
    new: usize,
    /// If a note begins with it whose end is new too, when that is.
    until: Option<u64>,
}

/// Where an event comes from, once the new ones are among the others.
#[derive(Clone, Copy)]
enum Origin {
    Old,
    /// With [`Order::until`].
    New(Option<u64>),
}

impl Order {
    const fn key(&self) -> (u64, Rank) {
        (self.tick, self.rank)
    }
}

/// Events that wait to be put into a part of a clip, in any order.
#[derive(Default)]
struct Pending {
    events: Vec<Option<ClipEvent>>,
    order: Vec<Order>,
}

impl Pending {
    fn reserve(&mut self, more: usize) -> Result<(), OutOfMemory> {
        mem::reserve(&mut self.events, more)?;
        mem::reserve(&mut self.order, more)
    }

    fn add(&mut self, rank: Rank, event: ClipEvent, until: Option<u64>) -> Result<(), OutOfMemory> {
        // Room for both first, so that the two lists stay equally long.
        self.reserve(1)?;
        mem::push(
            &mut self.order,
            Order {
                tick: event.tick().at,
                rank,
                new: self.events.len(),
                until,
            },
        )?;
        mem::push(&mut self.events, Some(event))
    }

    /// Takes all memory that [`Self::put`] needs. Gives the list for all events, or `None` if the new ones come after those that are
    /// there.
    fn make_room(
        &mut self,
        list: &mut Vec<ClipEvent>,
        front: u64,
    ) -> Result<Option<Vec<ClipEvent>>, OutOfMemory> {
        // An old tempo or meter at `front` may stand after a note (e.g. after `settle_places`). Keep new ones of its kind behind it.
        let (mut seen, mut late_tempo, mut late_meter) = (Rank::Tempo, false, false);
        for event in list.iter().take_while(|event| event.tick().at == front) {
            let rank = Rank::of(front, front, &event.message);
            late_tempo |= rank == Rank::Tempo && seen > Rank::Tempo;
            late_meter |= rank == Rank::Meter && seen > Rank::Meter;
            seen = seen.max(rank);
        }
        if late_tempo || late_meter {
            for one in &mut self.order {
                if one.tick == front
                    && ((one.rank == Rank::Tempo && late_tempo)
                        || (one.rank == Rank::Meter && late_meter))
                {
                    one.rank = seen;
                }
            }
        }
        mem::sort_by_key(&mut self.order, Order::key)?;
        let last_key = list.last().map(|last| {
            let key = Rank::key_of(last, front);
            if key.0 == front { (front, seen) } else { key }
        });
        let is_behind_all = |first: &Order| last_key.is_none_or(|last| last <= first.key());
        if self.order.first().is_none_or(is_behind_all) {
            mem::reserve(list, self.order.len())?;
            return Ok(None);
        }
        let mut joined = Vec::new();
        mem::reserve_exact(&mut joined, list.len().saturating_add(self.order.len()))?;
        Ok(Some(joined))
    }

    /// The events of the list and the new ones, in the order in which [`Self::put`] leaves them. [`Self::make_room`] must have
    /// sorted the new ones.
    fn among<'a>(
        &'a self,
        list: &'a [ClipEvent],
        front: u64,
    ) -> impl Iterator<Item = (Origin, &'a ClipEvent)> {
        let (mut old, mut new) = (list.iter().peekable(), self.order.iter().peekable());
        // Ends: each round takes an event out of one of the two lists.
        core::iter::from_fn(move || {
            let is_first = |one: &&Order| {
                old.peek()
                    .is_none_or(|event| one.key() < Rank::key_of(event, front))
            };
            if let Some(one) = new.next_if(is_first) {
                let event = self.events.get(one.new).and_then(Option::as_ref);
                return event.map(|event| (Origin::New(one.until), event));
            }
            old.next().map(|event| (Origin::Old, event))
        })
    }

    /// Puts them into the list, each after those of the same tick and rank. This cannot fail: there is room for all.
    fn put(
        mut self,
        list: &mut Vec<ClipEvent>,
        front: u64,
        room: Option<Vec<ClipEvent>>,
    ) -> Result<(), OutOfMemory> {
        let mut order = self.order.iter().peekable();
        if let Some(mut joined) = room {
            for event in core::mem::take(list) {
                let key_here = Rank::key_of(&event, front);
                // Ends: each round takes one of the new events.
                while let Some(one) = order.next_if(|one| one.key() < key_here) {
                    if let Some(event) = self.events.get_mut(one.new).and_then(Option::take) {
                        mem::push(&mut joined, event)?;
                    }
                }
                mem::push(&mut joined, event)?;
            }
            *list = joined;
        }
        for one in order {
            if let Some(event) = self.events.get_mut(one.new).and_then(Option::take) {
                mem::push(list, event)?;
            }
        }
        Ok(())
    }
}

impl Clip {
    /// An empty clip that starts and ends at tick 0.
    #[must_use]
    pub const fn new(ticks_per_quarter: NonZeroU16) -> Self {
        Self {
            ticks_per_quarter: Some(ticks_per_quarter),
            profiles: Vec::new(),
            before: Vec::new(),
            start: Some(certain(0)),
            after: Vec::new(),
            end: Some(certain(0)),
            after_end: Vec::new(),
            timing_certain: true,
        }
    }

    /// Sets the tick at which the music and its first bar begin.
    ///
    /// No event of [`Clip::before`] may be after it and none of [`Clip::after`] before it; otherwise the error is
    /// [`BuildError::WrongSideOfStart`]. If the clip ends before the new start, its end moves there.
    pub fn set_start(&mut self, tick: u64) -> Result<(), BuildError> {
        if tick > Tick::MAX {
            return Err(BuildError::TimeTooLarge);
        }
        let too_early = self.before.last().is_some_and(|last| last.tick().at > tick);
        if too_early
            || self
                .after
                .first()
                .is_some_and(|first| first.tick().at < tick)
        {
            return Err(BuildError::WrongSideOfStart);
        }
        self.start = Some(certain(tick));
        if let Some(end) = &mut self.end {
            end.at = end.at.max(tick);
        }
        Ok(())
    }

    /// Sets the tick at which the clip ends, for example the end of its last bar. It cannot be before the start or the last event
    /// ([`BuildError::EndBeforeLastEvent`]).
    pub fn set_end(&mut self, tick: u64) -> Result<(), BuildError> {
        if tick > Tick::MAX {
            return Err(BuildError::TimeTooLarge);
        }
        let start = self.start.map_or_else(
            || self.before.last().map_or(0, |last| last.tick().at),
            |start| start.at,
        );
        if tick
            < self
                .after
                .last()
                .map_or(0, |last| last.tick().at)
                .max(start)
        {
            return Err(BuildError::EndBeforeLastEvent);
        }
        self.end = Some(certain(tick));
        Ok(())
    }

    /// Adds a Set Profile On message, which asks all receivers to switch on a profile of MIDI-CI. It comes after those that are
    /// there.
    ///
    /// `device` says where: a channel, 0 to 15, `7E` for the whole group, or `7F` for the function block. `channels` is the number
    /// of channels that are requested.
    pub fn add_profile(
        &mut self,
        group: Group,
        device: U7,
        profile: [U7; 5],
        channels: U14,
    ) -> Result<(), BuildError> {
        // The form of version 2, the first with the number of channels.
        let version = U7::low_bits(2);
        let (source, destination) = (Muid::BROADCAST, Muid::BROADCAST);
        let said = SetProfileOn {
            version,
            source,
            destination,
            profile,
            channels: Some(channels),
            more: &[],
        };
        let mut bytes = Vec::new();
        Universal::new(device, UniversalMessage::SetProfileOn(said))
            .write(Frame::Bare, &mut bytes)?;
        let message = ClipMessage::sysex7(group, &bytes)?;
        let event = ClipEvent::new(certain(0), 0..0, Level::Exact, message)
            .ok_or(BuildError::TimeTooLarge)?;
        Ok(mem::push(&mut self.profiles, event)?)
    }

    /// Begins to add settings that the receiver gets before the music: tempo, time signature, instruments and so on. End with
    /// [`AddingToClip::done`].
    pub fn add_before(&mut self) -> AddingToClip<'_> {
        AddingToClip {
            clip: self,
            is_music: false,
            new: Pending::default(),
            has_notes: false,
            has_own_ends: false,
        }
    }

    /// Begins to add music. End with [`AddingToClip::done`].
    pub fn add_after(&mut self) -> AddingToClip<'_> {
        AddingToClip {
            clip: self,
            is_music: true,
            new: Pending::default(),
            has_notes: false,
            has_own_ends: false,
        }
    }

    /// Accepts all that the reader marked as uncertain: events, their times, the start and the end of the clip, and the tempos.
    /// Returns how many things that were. [`Clip::write`] refuses uncertain content until you do this.
    ///
    /// Damaged events stay damaged: see [`Clip::leave_out_damaged`].
    #[must_use = "the number says how much was not certain; with `let _ =` you say that you do not want it"]
    pub fn settle(&mut self) -> usize {
        let mut settled = usize::from(!self.timing_certain);
        self.timing_certain = true;
        for tick in [&mut self.start, &mut self.end].into_iter().flatten() {
            if !tick.certain {
                tick.certain = true;
                settled = settled.saturating_add(1);
            }
        }
        let events = self
            .profiles
            .iter_mut()
            .chain(&mut self.before)
            .chain(&mut self.after)
            .chain(&mut self.after_end);
        for event in events {
            let (tick, level) = (event.tick(), event.level());
            if !tick.certain || level > Level::Repaired {
                event.set_marks(certain(tick.at), level.min(Level::Repaired));
                // At most the number of events in memory.
                settled = settled.saturating_add(1);
            }
        }
        settled
    }

    /// Removes all events that are not allowed in a clip, whatever their time is, and lists them:
    ///
    /// - damaged packets, and long messages of which parts are missing; if only the end is missing (except for a Mixed Data Set,
    ///   which is removed), the message stays, and [`Clip::write`] adds the end
    /// - a tempo, time signature, or metronome that is invalid or not for its whole group
    /// - texts that are not UTF-8, begin with a byte order mark, contain a zero byte, or are too long
    /// - System Exclusive without a manufacturer number, and Property Exchange
    /// - before the start, a Set Profile On that is not from all to all
    /// - Start of Clip, End of Clip and ticks per quarter note as events; after the end they stay, see
    ///   [`Clip::take_in_after_end`] and [`Clip::leave_out_after_end`]
    #[must_use = "the list says what was changed"]
    pub fn leave_out_damaged(&mut self) -> Result<Vec<Change>, OutOfMemory> {
        let mut changes = Vec::new();
        let lists: [List<'_>; 4] = [
            (&self.profiles, ClipPlace::Profile),
            (&self.before, ClipPlace::Before),
            (&self.after, ClipPlace::After),
            (&self.after_end, ClipPlace::AfterEnd),
        ];
        for (events, place) in lists {
            for (event, content) in events.iter().numbered() {
                let must_be_profile = match place(event) {
                    // There the marks of a frame may stand too.
                    ClipPlace::AfterEnd(_) if is_frame(&content.message) => continue,
                    ClipPlace::Profile(_) => true,
                    ClipPlace::Before(_) => is_profile(&content.message),
                    _ => false,
                };
                if check(&content.message)?.is_some()
                    || (must_be_profile && !is_right_profile(&content.message)?)
                {
                    mem::push(
                        &mut changes,
                        Change {
                            at: At::Clip(place(event)),
                            kind: ChangeKind::LeftOut(LeftOut::Damaged),
                        },
                    )?;
                }
            }
        }
        let mut gone = changes.as_slice();
        leave_out(&mut self.profiles, ClipPlace::Profile, &mut gone);
        leave_out(&mut self.before, ClipPlace::Before, &mut gone);
        leave_out(&mut self.after, ClipPlace::After, &mut gone);
        leave_out(&mut self.after_end, ClipPlace::AfterEnd, &mut gone);
        Ok(changes)
    }

    /// Moves the events after End of Clip into the music, and the end after them. A second End of Clip, Start of Clip or ticks per
    /// quarter note among them is removed. The list names all of them.
    #[must_use = "the list says what was changed"]
    pub fn take_in_after_end(&mut self) -> Result<Vec<Change>, OutOfMemory> {
        let mut changes = Vec::new();
        for (event, content) in self.after_end.iter().numbered() {
            let kind = if is_frame(&content.message) {
                ChangeKind::LeftOut(LeftOut::SecondEndOfTrack)
            } else {
                ChangeKind::TakenIn
            };
            mem::push(
                &mut changes,
                Change {
                    at: At::Clip(ClipPlace::AfterEnd(event)),
                    kind,
                },
            )?;
        }
        mem::reserve(&mut self.after, self.after_end.len())?;
        let mut last = None;
        for event in core::mem::take(&mut self.after_end) {
            if !is_frame(&event.message) {
                last = Some(event.tick());
                mem::push(&mut self.after, event)?;
            }
        }
        if let (Some(end), Some(last)) = (&mut self.end, last) {
            *end = Tick {
                at: end.at.max(last.at),
                certain: end.certain && last.certain,
            };
        }
        Ok(changes)
    }

    /// Removes everything after End of Clip, and lists it.
    #[must_use = "the list says what was changed"]
    pub fn leave_out_after_end(&mut self) -> Result<Vec<Change>, OutOfMemory> {
        let mut changes = Vec::new();
        for (event, _) in self.after_end.iter().numbered() {
            let kind = ChangeKind::LeftOut(LeftOut::BehindEndOfTrack);
            mem::push(
                &mut changes,
                Change {
                    at: At::Clip(ClipPlace::AfterEnd(event)),
                    kind,
                },
            )?;
        }
        self.after_end.clear();
        Ok(changes)
    }

    /// Ends all notes that have no end, by one rule: like [`Smf::end_open_notes`](crate::smf::Smf::end_open_notes), with the end of
    /// the clip in place of the end of the track. The end of a note of MIDI 2.0 is a Note Off with a release velocity of 32,768,
    /// that of a note of MIDI 1.0 a Note On with velocity 0. If the last one is after the end of the clip, the end moves there.
    ///
    /// **Refused** are [`EditError::Unsettled`] (these places are uncertain, after End of Clip, or not in order of time) and
    /// [`EditError::TimeTooLarge`]. If this fails, the clip is unchanged.
    ///
    /// **In the list** (using places from before the call) is each of these notes as [`ChangeKind::NoteEnded`], and also any
    /// other note on the same key whose end tick or release velocity changed because earlier starts pair with earlier ends.
    #[must_use = "inspect the returned list of changes"]
    pub fn end_open_notes(&mut self, rule: OpenEnd) -> Result<Vec<Change>, EditError> {
        let unsettled = self.unsettled()?;
        if !unsettled.is_empty() {
            return Err(EditError::Unsettled(unsettled));
        }
        let mut changes = Vec::new();
        let notes = notes_of(self)?;
        if notes.iter().all(|note| note.end.is_some()) {
            return Ok(changes);
        }
        let last_of = |events: &[ClipEvent]| events.last().map_or(0, |last| last.tick().at);
        let start = self.start.map_or(last_of(&self.before), |start| start.at);
        let last = self
            .end
            .map_or(last_of(&self.after).max(start), |end| end.at);

        let (mut before, mut after) = (Pending::default(), Pending::default());
        // All ends, the new ones too, each with its rank among those of its tick.
        let mut ends = Vec::new();
        mem::reserve_exact(&mut ends, notes.len())?;
        let mut rest = notes.iter().peekable();
        // Ends: each round takes a note.
        while let Some(note) = rest.next() {
            if let Some(end) = note.end {
                mem::push(&mut ends, (Rank::Any, end))?;
                continue;
            }
            let tick = match rule {
                OpenEnd::AtEndOfTrack => last,
                OpenEnd::AtNextStart => rest
                    .peek()
                    .filter(|next| next.key == note.key)
                    .map_or(last, |next| next.tick),
                OpenEnd::After(ticks) => note
                    .tick
                    .checked_add(ticks)
                    .ok_or(EditError::TimeTooLarge)?,
            };
            // There always is one: the place is that of a note.
            let Some(message) = self
                .event(note.place)
                .and_then(|event| end_of(&event.message))
            else {
                continue;
            };
            let release = release_of(&message.message());
            let event = ClipEvent::new(certain(tick), 0..0, Level::Exact, message)
                .ok_or(EditError::TimeTooLarge)?;
            // Before all others at its tick, unless the note has no length; then after them.
            let rank = if tick > note.tick {
                Rank::End
            } else {
                Rank::Any
            };
            let is_setting = matches!(note.place, ClipPlace::Before(_)) && tick < start;
            mem::push(
                &mut ends,
                (
                    rank,
                    End {
                        key: note.key,
                        tick,
                        release,
                        is_setting,
                    },
                ),
            )?;
            if is_setting { &mut before } else { &mut after }.add(rank, event, None)?;
        }
        // Of each key the first start has the first end. No end is left over: a new one comes after the start of its note, and since
        // then at least that note was open.
        mem::sort_by_key(&mut ends, |(rank, end)| {
            (end.key, end.tick, !end.is_setting, *rank)
        })?;
        for (note, (_, end)) in notes.iter().zip(&ends) {
            if note
                .end
                .is_none_or(|old| (old.tick, old.release) != (end.tick, end.release))
            {
                mem::push(
                    &mut changes,
                    Change {
                        at: At::Clip(note.place),
                        kind: ChangeKind::NoteEnded { tick: end.tick },
                    },
                )?;
            }
        }
        mem::sort_by_key(&mut changes, |change| change.at)?;

        let (for_before, for_after) = (
            before.make_room(&mut self.before, 0)?,
            after.make_room(&mut self.after, start)?,
        );
        // Nothing can fail from here on.
        before.put(&mut self.before, 0, for_before)?;
        after.put(&mut self.after, start, for_after)?;
        if let Some(end) = &mut self.end {
            end.at = end.at.max(last_of(&self.after));
        }
        Ok(changes)
    }

    /// The places that are uncertain, after End of Clip, or not in order of time.
    fn unsettled(&self) -> Result<Vec<At>, OutOfMemory> {
        fn of(
            events: &[ClipEvent],
            place: fn(usize) -> ClipPlace,
        ) -> impl Iterator<Item = (ClipPlace, Tick, Level)> {
            events
                .iter()
                .numbered()
                .map(move |(event, content)| (place(event), content.tick(), content.level()))
        }
        let mark =
            |place, tick: Option<Tick>| tick.map(|tick| (place, tick, Level::Exact)).into_iter();
        let settings =
            of(&self.profiles, ClipPlace::Profile).chain(of(&self.before, ClipPlace::Before));
        let music = mark(ClipPlace::Start, self.start)
            .chain(of(&self.after, ClipPlace::After))
            .chain(mark(ClipPlace::End, self.end));
        let mut unsettled = Vec::new();
        let mut latest = 0;
        for (place, tick, level) in settings.chain(music) {
            if !tick.certain || level > Level::Repaired || tick.at < latest {
                mem::push(&mut unsettled, At::Clip(place))?;
            }
            latest = latest.max(tick.at);
        }
        for (event, _) in self.after_end.iter().numbered() {
            mem::push(&mut unsettled, At::Clip(ClipPlace::AfterEnd(event)))?;
        }
        Ok(unsettled)
    }

    /// Moves tempos and time signatures to places where the standard allows them. A tempo that is not on a MIDI clock (a 24th of a
    /// quarter note, counted from the start) goes to the clock before it, a time signature that is not at the start of a bar to the
    /// bar before it. Returns the moved ones, and how much each shifts the time after it.
    ///
    /// At its new tick a moved event comes after all others, so that it counts there. If a time signature moves, the bars after it
    /// move too. If the clip does not state the ticks per quarter note, nothing is moved.
    #[must_use = "the list says what was changed"]
    pub fn settle_places(&mut self) -> Result<Vec<MovedBeat>, OutOfMemory> {
        let mut moved = Vec::new();
        let Some(quarter) = self.ticks_per_quarter else {
            return Ok(moved);
        };
        let start = self.start.map_or_else(
            || self.before.last().map_or(0, |last| last.tick().at),
            |start| start.at,
        );
        let mut grid = Grid::new(quarter, start);
        let mut tempos: [Option<u32>; 16] = [None; 16];
        for event in &self.before {
            match Beat::of(&event.message.message()) {
                Some(Beat::Meter(group, meter)) => grid.set(group, meter, start),
                Some(Beat::Tempo(_)) => {
                    set_tempo(&mut tempos, &event.message);
                }
                None => {}
            }
        }
        for (at, event) in self.after.iter().numbered() {
            let Some(beat) = Beat::of(&event.message.message()) else {
                continue;
            };
            let from = event.tick().at;
            let to = grid.last_place(beat, from);
            let before = set_tempo(&mut tempos, &event.message);
            let later = match beat {
                Beat::Meter(group, meter) => {
                    grid.set(group, meter, to);
                    Some(0)
                }
                // 61 bits of ticks times 33 of tempo.
                Beat::Tempo(_) => before.map(|(old, new)| {
                    let slower = i128::from(new).saturating_sub(i128::from(old));
                    i128::from(from.saturating_sub(to)).saturating_mul(slower)
                }),
            };
            if to != from {
                mem::push(
                    &mut moved,
                    MovedBeat {
                        at: ClipPlace::After(at),
                        from,
                        to,
                        later,
                    },
                )?;
            }
        }
        if moved.is_empty() {
            return Ok(moved);
        }

        // By time; at one tick the moved ones last, and else the order that there was.
        let mut order = Vec::new();
        mem::reserve_exact(&mut order, self.after.len())?;
        let mut next = moved.iter().peekable();
        let mut latest = 0;
        for (at, event) in self.after.iter().numbered() {
            if let Some(one) = next.next_if(|one| one.at == ClipPlace::After(at)) {
                mem::push(&mut order, (one.to, true, at))?;
            } else {
                latest = event.tick().at.max(latest);
                mem::push(&mut order, (latest, false, at))?;
            }
        }
        mem::sort_by_key(&mut order, |(tick, is_moved, _)| (*tick, *is_moved))?;
        let (mut apart, mut joined) = (Vec::new(), Vec::new());
        mem::reserve_exact(&mut apart, self.after.len())?;
        mem::reserve_exact(&mut joined, self.after.len())?;
        // Nothing can fail from here on: there is room for all.
        for event in core::mem::take(&mut self.after) {
            mem::push(&mut apart, Some(event))?;
        }
        for (tick, is_moved, at) in order {
            let Some(mut event) = apart.get_mut(at).and_then(Option::take) else {
                continue;
            };
            if is_moved {
                event.set_marks(
                    Tick {
                        at: tick,
                        certain: event.tick().certain,
                    },
                    event.level(),
                );
            }
            mem::push(&mut joined, event)?;
        }
        self.after = joined;
        Ok(moved)
    }
}

/// The end for the note that this message begins, in the same protocol. `None` if it begins none.
fn end_of(start: &ClipMessage) -> Option<ClipMessage> {
    let packet = match start.message() {
        PacketMessage::Voice1(Voice1 {
            group,
            message:
                ChannelMessage {
                    channel,
                    kind: ChannelKind::NoteOn { key, .. },
                },
        }) => {
            // As in a `.mid`: with velocity 0 it says nothing of the release.
            Voice1 {
                group,
                message: ChannelMessage {
                    channel,
                    kind: ChannelKind::NoteOn {
                        key,
                        velocity: U7::MIN,
                    },
                },
            }
            .packet()
        }
        PacketMessage::Voice2(Voice2 {
            group,
            channel,
            kind: Voice2Kind::NoteOn { key, .. },
        }) => {
            let kind = Voice2Kind::NoteOff {
                key,
                velocity: NO_RELEASE,
                attribute: Attribute::None,
            };
            Voice2 {
                group,
                channel,
                kind,
            }
            .packet()
        }
        _ => return None,
    };
    Some(ClipMessage::read(packet))
}

fn tick_of_end<P>(note: &Begun<P>) -> Option<u64> {
    note.end.map(|end| end.tick)
}

/// Notes the tempo of a message, if it is one. Gives the tempo before it in its group, and the new one.
fn set_tempo(tempos: &mut [Option<u32>; 16], message: &ClipMessage) -> Option<(u32, u32)> {
    let PacketMessage::Flex(Flex {
        group,
        kind: FlexKind::Tempo(Some(tempo)),
        ..
    }) = message.message()
    else {
        return None;
    };
    let entry = tempos.get_mut(usize::from(group.get()))?;
    Some((entry.replace(tempo.get())?, tempo.get()))
}

/// A list of a clip, and how its places are named.
pub(super) type List<'a> = (&'a [ClipEvent], fn(usize) -> ClipPlace);

/// Whether it is one of the marks of which a clip has only one each.
fn is_frame(message: &ClipMessage) -> bool {
    matches!(
        message.message(),
        PacketMessage::Utility(Utility::TicksPerQuarter(_))
            | PacketMessage::Stream(Stream::StartOfClip | Stream::EndOfClip)
    )
}

/// Removes the events of one list that come first in `gone`.
fn leave_out(events: &mut Vec<ClipEvent>, place: fn(usize) -> ClipPlace, gone: &mut &[Change]) {
    let mut at = 0_usize;
    events.retain(|_| {
        let here = At::Clip(place(at));
        at = at.saturating_add(1);
        match *gone {
            [first, rest @ ..] if first.at == here => {
                *gone = rest;
                false
            }
            _ => true,
        }
    });
}

/// Adds events to one part of a clip, in any order of time. [`Clip::add_before`] and [`Clip::add_after`] give it. Nothing is in the
/// clip until you call [`Self::done`].
///
/// At the same tick the Note Offs of the new notes come first, then what was there, then the other new events in the order in which
/// you added them. At the beginning of a part, tempos and time signatures come before all of these.
#[must_use = "nothing is added before `done`"]
pub struct AddingToClip<'a> {
    clip: &'a mut Clip,
    is_music: bool,
    new: Pending,
    /// Whether a note was added with [`Self::note`], and whether the caller has added a single start or end.
    has_notes: bool,
    has_own_ends: bool,
}

impl fmt::Debug for AddingToClip<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let part = if self.is_music { "after" } else { "before" };
        write!(
            f,
            "AddingToClip({part} the start, {} pending)",
            self.new.order.len()
        )
    }
}

impl AddingToClip<'_> {
    /// The tick at which the part begins.
    fn front(&self) -> u64 {
        if self.is_music {
            self.clip.start.map_or_else(
                || self.clip.before.last().map_or(0, |last| last.tick().at),
                |start| start.at,
            )
        } else {
            0
        }
    }

    /// Adds any message. Before the start a tempo or time signature is allowed only at tick 0, and a Set Profile On is added with
    /// [`Clip::add_profile`] instead.
    pub fn message(&mut self, tick: u64, message: ClipMessage) -> Result<(), BuildError> {
        let first = message.message();
        self.check_side(tick)?;
        if !self.is_music && (is_profile(&message) || (tick > 0 && Beat::of(&first).is_some())) {
            // A profile is added by `Clip::add_profile`.
            return Err(BuildError::StartOnly);
        }
        let rank = Rank::of(tick, self.front(), &message);
        self.has_own_ends |= counts_for_notes(&first);
        self.add(tick, rank, message, None)
    }

    /// Refuses a time that is not in this part.
    fn check_side(&self, tick: u64) -> Result<(), BuildError> {
        let last = if self.is_music { None } else { self.clip.start };
        let is_outside = tick < self.front() || last.is_some_and(|last| tick > last.at);
        if is_outside {
            Err(BuildError::WrongSideOfStart)
        } else {
            Ok(())
        }
    }

    fn add(
        &mut self,
        tick: u64,
        rank: Rank,
        message: ClipMessage,
        until: Option<u64>,
    ) -> Result<(), BuildError> {
        let event = ClipEvent::new(certain(tick), 0..0, Level::Exact, message)
            .ok_or(BuildError::TimeTooLarge)?;
        Ok(self.new.add(rank, event, until)?)
    }

    /// Adds a message of one packet, for example `Voice2 { .. }.packet()`.
    pub fn packet(&mut self, tick: u64, packet: Packet) -> Result<(), BuildError> {
        self.message(tick, ClipMessage::new(&[packet])?)
    }

    /// Adds a note, as a Note On and a Note Off of MIDI 2.0. The Note Off comes before everything else at its tick, unless the
    /// length is 0.
    ///
    /// If it overlaps another note of its key and channel, so that one of them would get the end of the other at another time,
    /// [`Self::done`] refuses all with [`BuildError::NotesWouldChange`].
    pub fn note(&mut self, note: &NewClipNote) -> Result<(), BuildError> {
        let NewClipNote {
            start,
            length,
            group,
            channel,
            key,
            velocity,
            release,
        } = *note;
        let end = start
            .checked_add(length)
            .filter(|end| *end <= Tick::MAX)
            .ok_or(BuildError::TimeTooLarge)?;
        self.check_side(start)?;
        self.check_side(end)?;
        self.new.reserve(2)?;
        let message = |kind| {
            ClipMessage::read(
                Voice2 {
                    group,
                    channel,
                    kind,
                }
                .packet(),
            )
        };
        self.add(
            start,
            Rank::Any,
            message(Voice2Kind::NoteOn {
                key,
                velocity,
                attribute: Attribute::None,
            }),
            Some(end),
        )?;
        let rank = if length > 0 { Rank::End } else { Rank::Any };
        let velocity = release.unwrap_or(NO_RELEASE);
        self.add(
            end,
            rank,
            message(Voice2Kind::NoteOff {
                key,
                velocity,
                attribute: Attribute::None,
            }),
            None,
        )?;
        self.has_notes = true;
        Ok(())
    }

    /// Adds a tempo of so many quarter notes in so many minutes: 120 in 1, or 1205 in 10 for 120.5 a minute.
    ///
    /// Returns the length of a quarter note as it is written, in units of 10 ns, and how much it was rounded, in parts of
    /// `quarters`. A quarter note can last at most 42.9 seconds.
    pub fn tempo(
        &mut self,
        tick: u64,
        group: Group,
        quarters: NonZeroU32,
        minutes: NonZeroU32,
    ) -> Result<Rounded<NonZeroU32>, BuildError> {
        // 32 bits times 33.
        let all = u128::from(minutes.get()).saturating_mul(6_000_000_000);
        let (length, rounding) = divide_rounded(all, quarters).ok_or(BuildError::Impossible)?;
        let value = u32::try_from(length)
            .ok()
            .and_then(NonZeroU32::new)
            .ok_or(BuildError::Impossible)?;
        self.packet(
            tick,
            Flex {
                group,
                address: Address::Group,
                kind: FlexKind::Tempo(Some(value)),
            }
            .packet(),
        )?;
        Ok(Rounded { value, rounding })
    }

    /// Like [`Self::tempo`], with the tempo as a whole number of quarter notes a minute. [`BuildError::Impossible`] below 2,
    /// which is too slow for the format.
    pub fn tempo_bpm(
        &mut self,
        tick: u64,
        group: Group,
        quarters_a_minute: u32,
    ) -> Result<Rounded<NonZeroU32>, BuildError> {
        self.tempo(
            tick,
            group,
            NonZeroU32::new(quarters_a_minute).ok_or(BuildError::Impossible)?,
            NonZeroU32::MIN,
        )
    }

    /// Adds a time signature, such as 6/8. The lower number must be a power of two and more than 1, since the format cannot state a
    /// 1.
    pub fn time_signature(
        &mut self,
        tick: u64,
        group: Group,
        numerator: NonZeroU8,
        denominator: u8,
    ) -> Result<(), BuildError> {
        if !denominator.is_power_of_two() {
            return Err(BuildError::Impossible);
        }
        // 0 would mean "not a standard one", so a lower number of 1 cannot be told.
        let power = u8::try_from(denominator.trailing_zeros())
            .ok()
            .and_then(NonZeroU8::new)
            .ok_or(BuildError::Impossible)?;
        // 8 thirty-seconds in a quarter: a quarter is a quarter.
        let meter = FlexTimeSignature {
            numerator: Some(numerator),
            denominator: Denominator::Power(power),
            thirty_seconds: 8,
        };
        self.packet(
            tick,
            Flex {
                group,
                address: Address::Group,
                kind: FlexKind::TimeSignature(meter),
            }
            .packet(),
        )
    }

    /// Adds a text or a name for a whole group. For a text of one channel, such as lyrics, pass [`ClipMessage::text`] to
    /// [`Self::message`].
    pub fn text(
        &mut self,
        tick: u64,
        group: Group,
        kind: FlexText,
        text: &str,
    ) -> Result<(), BuildError> {
        self.message(tick, ClipMessage::text(group, Address::Group, kind, text)?)
    }

    /// Puts all added events into the clip. If the last of them is after the end of the clip, the end moves there. If this fails,
    /// the clip is unchanged.
    ///
    /// [`BuildError::NotesWouldChange`]: a note that was added with [`Self::note`] would not end where it should, or because of it
    /// another note of the clip would end at another time. If you have also added single starts or ends of notes with
    /// [`Self::message`], those may change the notes that were there.
    pub fn done(mut self) -> Result<(), BuildError> {
        let front = self.front();
        let list = if self.is_music {
            &mut self.clip.after
        } else {
            &mut self.clip.before
        };
        let room = self.new.make_room(list, front)?;
        if self.has_notes && !self.notes_stay(front)? {
            return Err(BuildError::NotesWouldChange);
        }
        // Nothing can fail from here on.
        let list = if self.is_music {
            &mut self.clip.after
        } else {
            &mut self.clip.before
        };
        self.new.put(list, front, room)?;
        if let (true, Some(end), Some(last)) =
            (self.is_music, &mut self.clip.end, self.clip.after.last())
        {
            end.at = end.at.max(last.tick().at);
        }
        Ok(())
    }

    /// Whether all notes will end where they should.
    fn notes_stay(&self, front: u64) -> Result<bool, OutOfMemory> {
        let Clip { before, after, .. } = &*self.clip;
        let (settings, own, music) = if self.is_music {
            (&**before, after, &[][..])
        } else {
            (&[][..], before, &**after)
        };
        let settings = settings.iter().map(|event| (Origin::Old, true, event));
        let own = self
            .new
            .among(own, front)
            .map(|(origin, event)| (origin, !self.is_music, event));
        let music = music.iter().map(|event| (Origin::Old, false, event));
        let now = notes_in(settings.chain(own).chain(music))?;
        let were = notes_of(self.clip)?;
        // Those that were there come in the same order as before, among the new ones.
        let mut were = were.iter();
        Ok(now.iter().all(|note| match note.place {
            Origin::Old => were
                .next()
                .is_some_and(|was| self.has_own_ends || tick_of_end(was) == tick_of_end(note)),
            Origin::New(until) => until.is_none() || until == tick_of_end(note),
        }))
    }
}
