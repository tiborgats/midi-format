//! What [`Clip::write`] looks at before it writes: all reasons against it, and what will differ from the model.

use alloc::vec::Vec;

use super::{
    Clip, ClipEvent, ClipPlace,
    parts::Shape,
    rules::{Beat, ByBeat, Grid, Protocols, composed, is_profile, is_right_profile, look},
};
use crate::{
    mem::{self, OutOfMemory},
    message::{
        ChannelKind, ChannelMessage,
        packet::{PacketMessage, Voice1, Voice2, Voice2Kind},
    },
    numbered::Numbering,
    report::Level,
    scale::up_7_to_16,
    smf::write::{At, Change, ChangeKind, LeftOut, Refusal, Why},
    value::{Channel, Group, U7},
};

/// What differs between the model and the file, and the reasons against writing.
#[derive(Default)]
pub(super) struct Plan {
    pub refusals: Vec<Refusal>,
    pub changes: Vec<Change>,
    pub start: u64,
    pub end: u64,
    /// Set Profile On messages in [`Clip::before`], which go to the front.
    pub late_profiles: Vec<usize>,
    /// Tempos and time signatures that are written directly after the ticks per quarter note, and after Start of Clip.
    pub before_beats: Vec<usize>,
    pub start_beats: Vec<usize>,
    /// Events of the two lists that are not written at their place, sorted.
    pub before_gone: Vec<usize>,
    pub after_gone: Vec<usize>,
}

/// A tempo or a time signature in a list.
#[derive(Clone, Copy)]
struct Placed {
    event: usize,
    beat: Beat,
    tick: u64,
}

impl Plan {
    pub fn new(clip: &Clip) -> Result<Self, OutOfMemory> {
        let last = |events: &[ClipEvent]| events.last().map_or(0, |event| event.tick().at);
        let start = clip.start.map_or(last(&clip.before), |start| start.at);
        let end = clip.end.map_or(last(&clip.after).max(start), |end| end.at);
        let mut plan = Self {
            start,
            end,
            ..Self::default()
        };
        if clip.ticks_per_quarter.is_none() {
            plan.refuse(At::File, Why::DivisionUnknown)?;
        }
        if !clip.timing_certain {
            plan.refuse(At::File, Why::Uncertain)?;
        }
        for (place, tick, added) in [
            (ClipPlace::Start, clip.start, ChangeKind::StartOfClipAdded),
            (ClipPlace::End, clip.end, ChangeKind::EndOfTrackAdded),
        ] {
            match tick {
                Some(tick) if !tick.certain => plan.refuse(At::Clip(place), Why::Uncertain)?,
                Some(_) => {}
                None => plan.change(At::Clip(place), added)?,
            }
        }
        plan.look_at_profiles(clip)?;
        let mut sounds = Sounds::default();
        let before =
            plan.look_at_events(&clip.before, ClipPlace::Before, (0, start), &mut sounds)?;
        let after = plan.look_at_events(
            &clip.after,
            ClipPlace::After,
            (start, u64::MAX),
            &mut sounds,
        )?;
        if end < start || end < last(&clip.after) {
            plan.refuse(At::Clip(ClipPlace::End), Why::OutOfOrder)?;
        }
        for (event, _) in clip.after_end.iter().numbered() {
            plan.refuse(At::Clip(ClipPlace::AfterEnd(event)), Why::BehindEndOfTrack)?;
        }
        plan.place_beats(clip, before, after)?;
        if sounds.open.all > 0 {
            plan.look_at_notes(clip)?;
        }
        Ok(plan)
    }

    pub fn refuse(&mut self, at: At, why: Why) -> Result<(), OutOfMemory> {
        mem::push(&mut self.refusals, Refusal { at, why })
    }

    fn change(&mut self, at: At, kind: ChangeKind) -> Result<(), OutOfMemory> {
        mem::push(&mut self.changes, Change { at, kind })
    }

    fn look_at_profiles(&mut self, clip: &Clip) -> Result<(), OutOfMemory> {
        for (event, content) in clip.profiles.iter().numbered() {
            let at = At::Clip(ClipPlace::Profile(event));
            self.look_at_event(content, &content.message.message(), at)?;
            if !is_right_profile(&content.message)? {
                self.refuse(at, Why::Impossible)?;
            }
            if content.tick().at > 0 {
                self.change(at, ChangeKind::Moved { track: 0, tick: 0 })?;
            }
        }
        for (event, content) in clip.before.iter().numbered() {
            if is_profile(&content.message) {
                let at = At::Clip(ClipPlace::Before(event));
                if !is_right_profile(&content.message)? {
                    self.refuse(at, Why::Impossible)?;
                }
                self.change(at, ChangeKind::Moved { track: 0, tick: 0 })?;
                mem::push(&mut self.late_profiles, event)?;
                mem::push(&mut self.before_gone, event)?;
            }
        }
        Ok(())
    }

    /// Checks each event by itself, and its time, which must be from `from` to `to`. Refuses channel messages of both protocols in
    /// one group, where the second begins. Gives the tempos and time signatures.
    fn look_at_events(
        &mut self,
        events: &[ClipEvent],
        place: fn(usize) -> ClipPlace,
        (from, to): (u64, u64),
        sounds: &mut Sounds,
    ) -> Result<Vec<Placed>, OutOfMemory> {
        let mut beats = Vec::new();
        let mut latest = from;
        for (event, content) in events.iter().numbered() {
            let at = At::Clip(place(event));
            let tick = content.tick().at;
            if tick < latest || tick > to {
                self.refuse(at, Why::OutOfOrder)?;
            }
            latest = latest.max(tick);
            let first = content.message.message();
            self.look_at_event(content, &first, at)?;
            if let Some(beat) = Beat::of(&first) {
                mem::push(&mut beats, Placed { event, beat, tick })?;
            }
            if let Some(group) = content.message.group()
                && let Some(protocols) = sounds.protocols.get_mut(usize::from(group.get()))
                && protocols.gets_second(&first)
            {
                self.refuse(at, Why::BothProtocols(group))?;
            }
            sounds.open.take(&first, |_| Ok(()))?;
        }
        Ok(beats)
    }

    /// Checks an event by itself. `first` is what the first packet of its message says.
    fn look_at_event(
        &mut self,
        event: &ClipEvent,
        first: &PacketMessage,
        at: At,
    ) -> Result<(), OutOfMemory> {
        if event.level() >= Level::Uncertain || !event.tick().certain {
            self.refuse(at, Why::Uncertain)?;
        }
        let (why, shape) = look(&event.message, first)?;
        if let Some(why) = why {
            return self.refuse(at, why);
        }
        if shape == Shape::NoEnd {
            self.change(at, ChangeKind::SysExClosed)?;
        }
        if event.message.has_reserved_bits(first) {
            self.change(at, ChangeKind::SurplusLeftOut)?;
        }
        if composed(&event.message, first)?.is_some() {
            self.change(at, ChangeKind::TextComposed)?;
        }
        Ok(())
    }

    /// Decides which tempos and time signatures count, which come at the front of the two parts, and whether all of them are at an
    /// allowed place.
    fn place_beats(
        &mut self,
        clip: &Clip,
        mut before: Vec<Placed>,
        mut after: Vec<Placed>,
    ) -> Result<(), OutOfMemory> {
        // Before Start of Clip all of them hold from the start on.
        for beat in before.iter_mut().filter(|beat| beat.tick > 0) {
            beat.tick = 0;
        }
        let mut gone = core::mem::take(&mut self.before_gone);
        self.leave_out_overridden(&mut before, &mut gone, ClipPlace::Before)?;
        self.before_beats = self.lead(&clip.before, &before, 0, &mut gone, ClipPlace::Before)?;
        self.before_gone = gone;
        // At most one tempo and one meter of each group are left.
        for placed in &before {
            let Beat::Meter(group, _) = placed.beat else {
                continue;
            };
            if !before.iter().any(|other| other.beat == Beat::Tempo(group)) {
                self.refuse(
                    At::Clip(ClipPlace::Before(placed.event)),
                    Why::MeterWithoutTempo,
                )?;
            }
        }

        let mut gone = Vec::new();
        self.leave_out_overridden(&mut after, &mut gone, ClipPlace::After)?;
        self.start_beats =
            self.lead(&clip.after, &after, self.start, &mut gone, ClipPlace::After)?;
        self.after_gone = gone;

        let Some(quarter) = clip.ticks_per_quarter else {
            return Ok(());
        };
        let mut grid = Grid::new(quarter, self.start);
        for placed in before {
            if let Beat::Meter(group, meter) = placed.beat {
                grid.set(group, meter, self.start);
            }
        }
        for Placed { event, beat, tick } in after {
            // At the start of the first bar everything may stand.
            let is_right = tick <= self.start || grid.last_place(beat, tick) == tick;
            let why = match beat {
                Beat::Tempo(_) => Why::TempoOffClock,
                Beat::Meter(group, meter) => {
                    grid.set(group, meter, tick);
                    Why::MeterOffBar
                }
            };
            if !is_right {
                self.refuse(At::Clip(ClipPlace::After(event)), why)?;
            }
        }
        Ok(())
    }

    /// Of two tempos or two time signatures of a group at one tick only the last counts. The others are put into `gone`.
    fn leave_out_overridden(
        &mut self,
        beats: &mut Vec<Placed>,
        gone: &mut Vec<usize>,
        place: fn(usize) -> ClipPlace,
    ) -> Result<(), OutOfMemory> {
        let mut counting = ByBeat::<u64>::new();
        // Backwards: the last one at a tick is met first.
        let mut overridden = Vec::new();
        for placed in beats.iter().rev() {
            let Some(entry) = counting.entry(placed.beat) else {
                continue;
            };
            if entry.replace(placed.tick) == Some(placed.tick) {
                mem::push(&mut overridden, placed.event)?;
                self.change(
                    At::Clip(place(placed.event)),
                    ChangeKind::LeftOut(LeftOut::Overridden),
                )?;
            }
        }
        mem::extend(gone, &overridden)?;
        mem::sort_by_key(gone, |event| *event)?;
        // The first of them in the list of beats stands last here.
        beats.retain(|placed| overridden.pop_if(|event| *event == placed.event).is_none());
        Ok(())
    }

    /// The order in which the tempos and time signatures at `tick` are written before all other events: that of the list, but in
    /// each group the tempo before the time signature. They are put into `gone` too.
    fn lead(
        &mut self,
        events: &[ClipEvent],
        beats: &[Placed],
        tick: u64,
        gone: &mut Vec<usize>,
        place: fn(usize) -> ClipPlace,
    ) -> Result<Vec<usize>, OutOfMemory> {
        let mut last = ByBeat::<usize>::new();
        let here = || beats.iter().filter(|placed| placed.tick == tick);
        for placed in here() {
            if let Some(entry) = last.entry(placed.beat) {
                *entry = Some(placed.event);
            }
        }
        let mut order = Vec::new();
        for placed in here() {
            match placed.beat {
                Beat::Tempo(group) => {
                    // It was written already if the meter came first.
                    if last
                        .of_group(group)
                        .1
                        .is_none_or(|meter| meter > placed.event)
                    {
                        mem::push(&mut order, placed.event)?;
                    }
                }
                Beat::Meter(group, _) => {
                    if let Some(tempo) =
                        last.of_group(group).0.filter(|tempo| *tempo > placed.event)
                    {
                        mem::push(&mut order, tempo)?;
                    }
                    mem::push(&mut order, placed.event)?;
                }
            }
        }
        for (at, event) in order.iter().numbered() {
            // So many events that are written stand before it in the list.
            let passed = event.saturating_sub(gone.partition_point(|gone| gone < event));
            if events
                .get(*event)
                .is_some_and(|event| event.tick().at > tick)
            {
                self.change(
                    At::Clip(place(*event)),
                    ChangeKind::Moved { track: 0, tick },
                )?;
            } else if passed > at {
                self.change(At::Clip(place(*event)), ChangeKind::OrderChanged)?;
            }
        }
        mem::extend(gone, &order)?;
        mem::sort_by_key(gone, |event| *event)?;
        Ok(order)
    }

    /// Refuses the notes whose end is not known.
    fn look_at_notes(&mut self, clip: &Clip) -> Result<(), OutOfMemory> {
        for note in notes_of(clip)?.iter().filter(|note| note.end.is_none()) {
            self.refuse(At::Clip(note.place), Why::NoteWithoutEnd)?;
        }
        Ok(())
    }

    /// Whether the message of the event at this place is written otherwise than it is in the model. The changes must be sorted.
    pub fn rewrites(&self, place: ClipPlace) -> bool {
        let at = At::Clip(place);
        let from = self.changes.partition_point(|change| change.at < at);
        let here = self
            .changes
            .get(from..)
            .unwrap_or(&[])
            .iter()
            .take_while(|change| change.at == at);
        let mut kinds = here.map(|change| change.kind);
        kinds.any(|kind| {
            matches!(
                kind,
                ChangeKind::SysExClosed | ChangeKind::SurplusLeftOut | ChangeKind::TextComposed
            )
        })
    }
}

/// What the channel messages up to one place have been.
#[derive(Default)]
struct Sounds {
    /// Of each group.
    protocols: [Protocols; 16],
    open: OpenKeys,
}

/// How many keys a channel has.
const KEYS: usize = 0x80;

/// How many notes wait for their end, for each key of each group and channel in which a note began. The first start gets the first
/// end. A message that ends all notes of its channel, controller 120 or 123 to 127, ends them too.
#[derive(Default)]
struct OpenKeys {
    /// The place among the channels in `counts` of each group and channel, up to the highest one that was met.
    index: Vec<Option<u8>>,
    /// For each channel that was met, one number for each key.
    counts: Vec<u32>,
    /// All of them together.
    all: usize,
}

impl OpenKeys {
    /// Takes the next message. If it begins a note, gives its number, which stands for group, channel and key. `ended` gets that of
    /// each note that it ends.
    fn take(
        &mut self,
        message: &PacketMessage,
        mut ended: impl FnMut(u16) -> Result<(), OutOfMemory>,
    ) -> Result<Option<u16>, OutOfMemory> {
        let Some((group, channel, mark)) = note_mark(message) else {
            return Ok(None);
        };
        let address = group.get() << 4 | channel.get();
        let number = |key: u8| u16::from(address) << 7 | u16::from(key);
        match mark {
            Mark::Start(key) => {
                self.make_room(address)?;
                if let Some(count) = self.keys(address).get_mut(usize::from(key.get())) {
                    // So many notes would be far too long for a file. All of them stand in memory.
                    *count = count.saturating_add(1);
                    self.all = self.all.saturating_add(1);
                }
                return Ok(Some(number(key.get())));
            }
            Mark::End(key) => {
                if let Some(count) = self.keys(address).get_mut(usize::from(key.get()))
                    && let Some(left) = count.checked_sub(1)
                {
                    *count = left;
                    self.all = self.all.saturating_sub(1);
                    ended(number(key.get()))?;
                }
            }
            Mark::EndsAll => {
                let mut gone = 0_usize;
                for (key, count) in (0..0x80_u8).zip(self.keys(address)) {
                    // Ends: at the number of notes that wait; each of them began once.
                    for _ in 0..core::mem::take(count) {
                        ended(number(key))?;
                        gone = gone.saturating_add(1);
                    }
                }
                self.all = self.all.saturating_sub(gone);
            }
        }
        Ok(None)
    }

    /// The counts of a channel, none if no note began there.
    fn keys(&mut self, address: u8) -> &mut [u32] {
        let Some(at) = self.index.get(usize::from(address)).copied().flatten() else {
            return &mut [];
        };
        // At most 256 channels with 128 keys each.
        let from = usize::from(at).saturating_mul(KEYS);
        self.counts
            .get_mut(from..from.saturating_add(KEYS))
            .unwrap_or_default()
    }

    /// Makes room for a channel that was not met before.
    fn make_room(&mut self, address: u8) -> Result<(), OutOfMemory> {
        let address = usize::from(address);
        // Ends: each round adds one of at most 256.
        while self.index.len() <= address {
            mem::push(&mut self.index, None)?;
        }
        if let Some(at @ None) = self.index.get_mut(address) {
            // One of 256 channels, so the number of those before it fits.
            *at = u8::try_from(self.counts.len() >> 7).ok();
            mem::extend(&mut self.counts, &[0; KEYS])?;
        }
        Ok(())
    }
}

/// A note of a clip.
#[derive(Copy)]
pub(super) struct Begun<P> {
    /// Stands for group, channel and key.
    pub key: u16,
    pub place: P,
    pub tick: u64,
    /// `None` if the clip has no end for it.
    pub end: Option<End>,
}

impl<P: Copy> Clone for Begun<P> {
    fn clone(&self) -> Self {
        *self
    }
}

/// The release velocity where nothing is known of the release (M2-104).
pub(super) const NO_RELEASE: u16 = 0x8000;

/// The end of a note.
#[derive(Clone, Copy)]
pub(super) struct End {
    pub key: u16,
    pub tick: u64,
    /// The release velocity in 16 bits. [`NO_RELEASE`] if a message ended all notes of the channel.
    pub release: u16,
    /// Whether it is in [`Clip::before`].
    pub is_setting: bool,
}

/// The release velocity of a message that ends notes, in 16 bits by M2-115.
pub(super) fn release_of(message: &PacketMessage) -> u16 {
    match message {
        PacketMessage::Voice1(Voice1 {
            message:
                ChannelMessage {
                    kind: ChannelKind::NoteOff { velocity, .. },
                    ..
                },
            ..
        }) => up_7_to_16(*velocity),
        PacketMessage::Voice2(Voice2 {
            kind: Voice2Kind::NoteOff { velocity, .. },
            ..
        }) => *velocity,
        _ => NO_RELEASE,
    }
}

/// All notes, sorted by [`Begun::key`], those of one key in the order of their starts.
pub(super) fn notes_of(clip: &Clip) -> Result<Vec<Begun<ClipPlace>>, OutOfMemory> {
    let before = clip
        .before
        .iter()
        .numbered()
        .map(|(event, content)| (ClipPlace::Before(event), true, content));
    let after = clip
        .after
        .iter()
        .numbered()
        .map(|(event, content)| (ClipPlace::After(event), false, content));
    notes_in(before.chain(after))
}

/// The same for these events, each with its place, and with whether it is before Start of Clip.
pub(super) fn notes_in<'a, P>(
    events: impl Iterator<Item = (P, bool, &'a ClipEvent)>,
) -> Result<Vec<Begun<P>>, OutOfMemory>
where
    P: Copy,
{
    let (mut notes, mut ends) = (Vec::new(), Vec::new());
    let mut open = OpenKeys::default();
    for (place, is_setting, content) in events {
        let (tick, message) = (content.tick().at, content.message.message());
        let ended = |key| {
            mem::push(
                &mut ends,
                End {
                    key,
                    tick,
                    release: release_of(&message),
                    is_setting,
                },
            )
        };
        if let Some(key) = open.take(&message, ended)? {
            mem::push(
                &mut notes,
                Begun {
                    key,
                    place,
                    tick,
                    end: None,
                },
            )?;
        }
    }
    mem::sort_by_key(&mut notes, |note| note.key)?;
    mem::sort_by_key(&mut ends, |end| end.key)?;
    // Each end belongs to a note of its key, the first to the first. Those that are left over at the end of a key have none.
    let mut ends = ends.iter().peekable();
    for note in &mut notes {
        note.end = ends.next_if(|end| end.key == note.key).copied();
    }
    Ok(notes)
}

enum Mark {
    Start(U7),
    End(U7),
    EndsAll,
}

/// Whether a message begins or ends a note, or all of its channel.
pub(super) fn counts_for_notes(message: &PacketMessage) -> bool {
    note_mark(message).is_some()
}

/// What a message does to the notes of a channel.
fn note_mark(message: &PacketMessage) -> Option<(Group, Channel, Mark)> {
    let ends_all =
        |controller: U7| matches!(controller.get(), 120 | 123..=127).then_some(Mark::EndsAll);
    match *message {
        PacketMessage::Voice1(Voice1 { group, message }) => {
            let mark = match message.kind {
                ChannelKind::NoteOn { key, velocity } if velocity > U7::MIN => Mark::Start(key),
                ChannelKind::NoteOn { key, .. } | ChannelKind::NoteOff { key, .. } => {
                    Mark::End(key)
                }
                ChannelKind::Control { controller, .. } => ends_all(controller)?,
                _ => return None,
            };
            Some((group, message.channel, mark))
        }
        PacketMessage::Voice2(Voice2 {
            group,
            channel,
            kind,
        }) => {
            let mark = match kind {
                Voice2Kind::NoteOn { key, .. } => Mark::Start(key),
                Voice2Kind::NoteOff { key, .. } => Mark::End(key),
                Voice2Kind::Control { controller, .. } => ends_all(controller)?,
                _ => return None,
            };
            Some((group, channel, mark))
        }
        _ => None,
    }
}
