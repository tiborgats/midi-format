//! Which settings apply on the channels where a passage begins, as messages for its start; and which ones a file leaves set for
//! the next one.

use alloc::vec::Vec;

use super::{
    Event, Format, Smf, TextKind, Track, What,
    edit::{NewMessage, Turn},
    pairs::{Spot, port_of},
    remake::{Rank, message_at},
    write::{At, EventPlace},
};
use crate::{
    mem::{self, OutOfMemory},
    message::{ChannelKind, ChannelMessage},
    music::state::{Bank, ChannelState, Parameter, Program, Remark},
    numbered::Numbering,
    value::{Channel, U7},
};

/// One channel of one port of one device; in format 2 each track has its own.
type Lane = (usize, u8, Channel);
/// An event with its lane.
type InLane = (Lane, Spot);
/// A device and a port.
type OfPort = (usize, u8);

/// Channel events, and the tracks that reach a lane. Sorted, the first of a lane is its first track.
type Lanes = (Vec<(Lane, Spot)>, Vec<(Lane, usize)>);

/// The edge where a passage begins, and what became of the notes there. All lists are sorted.
#[derive(Clone, Copy)]
pub(super) struct Edge<'a> {
    pub from: u64,
    /// The starts of the notes that sound over it and are taken along.
    pub begun: &'a [EventPlace],
    /// For each note that is over there the event that ended it, and its start.
    pub over: &'a [(EventPlace, Spot)],
    /// Events that are not taken along.
    pub gone: &'a [EventPlace],
}

/// A note that sounds over the start, and what applied to it alone.
#[derive(Clone, Copy)]
struct Begun {
    start: Spot,
    key: U7,
    /// The low bits of its velocity, which controller 88 sent before it.
    velocity_low: Option<U7>,
    /// The program that it sounds with.
    program: Option<Program>,
    /// The pressure on its key, unless a later note on that key has it.
    pressure: Option<U7>,
}

/// All that must be written so that the channels sound at the start of a passage as they did in the whole.
#[derive(Default)]
pub(super) struct AtStart {
    /// In the order in which they are sent for each channel and each note.
    pub new: Vec<NewMessage>,
    /// Notes that now come after something that they came before: the sostenuto pedal, which therefore does not hold them, a
    /// program where their own is not known, or what an earlier track sends at the first tick.
    pub turned: Vec<EventPlace>,
    /// Events before the start that did something which cannot be written: a step of a parameter whose value is not known, a
    /// controller for the next note that a note over the edge would take, and notes that only a pedal holds there.
    pub lost: Vec<EventPlace>,
}

/// What applies on the channels at the start of a passage because of the channel events before it.
pub(super) fn at_start(smf: &Smf, edge: Edge<'_>) -> Result<AtStart, OutOfMemory> {
    let devices = devices(smf.format, smf.tracks.iter())?;
    // Pairs do not look at devices: a note may have its end on another one, whose pedals do not hold it.
    let mut over = mem::copy(edge.over)?;
    over.retain(|(end, start)| devices.get(end.track) == devices.get(start.place.track));
    let edge = Edge { over: &over, ..edge };
    let exclusive = exclusive_at(smf, &devices, edge)?;
    let (mut before, first) = lanes(&smf.tracks, &devices, |tick, _| tick <= edge.from)?;
    mem::sort_by_key(&mut before, |one| *one)?;
    let mut all = AtStart::default();
    let mut rest = before.as_slice();
    // Ends: each round takes at least the first one from the list.
    while let Some((lane, _)) = rest.first() {
        let (here, behind) = of_lane(rest, *lane);
        rest = behind;
        let track = first.get(first.partition_point(|one| one.0 < *lane)).map_or(0, |one| one.1);
        let of_port = exclusive.get(exclusive.partition_point(|one| one.0 < (lane.0, lane.1))).filter(|one| one.0 == (lane.0, lane.1));
        all.add_lane(smf, *lane, track, here, edge, of_port.map(|one| one.1))?;
    }
    Ok(all)
}

/// The tracks that take an exclusive message or an escape along from the first tick, by device and port, sorted.
fn exclusive_at(smf: &Smf, devices: &[usize], edge: Edge<'_>) -> Result<Vec<(OfPort, usize)>, OutOfMemory> {
    let mut found = Vec::new();
    for ((track, content), device) in smf.tracks.iter().numbered().zip(devices) {
        let mut port = 0;
        for (event, content) in content.events.iter().numbered().take_while(|(_, content)| content.tick().at <= edge.from) {
            port = port_of(&content.what).unwrap_or(port);
            if content.tick().at == edge.from
                && matches!(content.what, What::SysEx(_) | What::Escape(_))
                && edge.gone.binary_search(&EventPlace { track, event }).is_err()
            {
                mem::push(&mut found, ((*device, port), track))?;
            }
        }
    }
    mem::sort_by_key(&mut found, |one| *one)?;
    Ok(found)
}

/// Splits a sorted list after the events of its first lane.
fn of_lane(events: &[InLane], lane: Lane) -> (&[InLane], &[InLane]) {
    events.split_at_checked(events.partition_point(|one| one.0 <= lane)).unwrap_or((events, &[]))
}

/// A lane while its events go by.
#[derive(Default)]
struct Passing {
    state: ChannelState,
    was_reset: bool,
    /// The last 84 and 88, if no note came since.
    glide: Option<(EventPlace, ChannelKind)>,
    low: Option<(EventPlace, ChannelKind)>,
    steps: Vec<(Parameter, EventPlace)>,
    notes: Vec<Begun>,
    pedals: Pedals,
}

impl Passing {
    /// Takes an event at the first tick of the passage. From then on `was_reset` is only about these events.
    fn step_there(&mut self, smf: &Smf, spot: Spot, over: &[(EventPlace, Spot)]) -> Result<(), OutOfMemory> {
        let Some(message) = message_at(smf, spot.place) else { return Ok(()) };
        self.was_reset |= matches!(message.kind, ChannelKind::Control { controller, .. } if controller.get() == 121);
        self.pedals.step(spot, message.kind, over)?;
        self.state.apply(message).map(|_| ())
    }

    /// Takes the next event before the passage.
    fn step(&mut self, spot: Spot, message: ChannelMessage, edge: Edge<'_>) -> Result<(), OutOfMemory> {
        match message.kind {
            ChannelKind::NoteOn { key, .. } if message.is_note_start() => {
                if edge.begun.binary_search(&spot.place).is_ok() {
                    let (velocity_low, program) = (self.state.velocity_low(), self.state.program());
                    mem::push(&mut self.notes, Begun { start: spot, key, velocity_low, program, pressure: None })?;
                }
                self.glide = None;
            }
            ChannelKind::Control { controller, .. } => match controller.get() {
                84 => self.glide = Some((spot.place, message.kind)),
                88 => self.low = Some((spot.place, message.kind)),
                121 => self.was_reset = true,
                _ => {}
            },
            _ => {}
        }
        self.pedals.step(spot, message.kind, edge.over)?;
        if self.state.apply(message)? == Some(Remark::StepFromUnknown)
            && let Some(parameter) = self.state.chosen()
        {
            mem::push(&mut self.steps, (parameter, spot.place))?;
        }
        Ok(())
    }
}

/// The pedals of a lane, and the notes that have had their end and sound on only because of them.
#[derive(Default)]
struct Pedals {
    /// Whether 64 is down, and 69, hold 2.
    hold: bool,
    hold_2: bool,
    /// When 66 was pressed, if it still is.
    sostenuto: Option<Spot>,
    /// The last 120: the notes from before it are silent, whenever their own end comes.
    silence: Option<Spot>,
    /// The starts of the notes that they hold.
    by_hold: Vec<EventPlace>,
    by_sostenuto: Vec<EventPlace>,
}

impl Pedals {
    fn step(&mut self, spot: Spot, kind: ChannelKind, over: &[(EventPlace, Spot)]) -> Result<(), OutOfMemory> {
        if let ChannelKind::Control { controller, value } = kind {
            let is_down = value.get() >= 64;
            match controller.get() {
                64 => self.hold = is_down,
                69 => self.hold_2 = is_down,
                66 if is_down => self.sostenuto = self.sostenuto.or(Some(spot)),
                66 => self.sostenuto = None,
                // It leaves hold 2 as it is.
                121 => (self.hold, self.sostenuto) = (false, None),
                // All sound off: no pedal holds against it. The other mode messages only end the notes.
                120 => {
                    self.silence = Some(spot);
                    self.by_hold.clear();
                    self.by_sostenuto.clear();
                }
                _ => {}
            }
            if self.sostenuto.is_none() {
                mem::extend(&mut self.by_hold, &self.by_sostenuto)?;
                self.by_sostenuto.clear();
            }
            if !self.hold && !self.hold_2 {
                self.by_hold.clear();
            }
        }
        let first = over.partition_point(|(end, _)| *end < spot.place);
        for (_, start) in over.iter().skip(first).take_while(|(end, _)| *end == spot.place) {
            if self.silence.is_some_and(|silence| *start < silence) {
                continue;
            }
            if self.sostenuto.is_some_and(|pressed| *start < pressed) {
                mem::push(&mut self.by_sostenuto, start.place)?;
            } else if self.hold || self.hold_2 {
                mem::push(&mut self.by_hold, start.place)?;
            }
        }
        Ok(())
    }
}

impl AtStart {
    /// Adds what applies on a lane, whose first track is `track`. `events` are those before the passage and at its first tick,
    /// and `exclusive` is the first track that sends an exclusive message there on this port.
    fn add_lane(
        &mut self, smf: &Smf, (_, port, channel): Lane, track: usize, events: &[(Lane, Spot)], edge: Edge<'_>, exclusive: Option<usize>,
    ) -> Result<(), OutOfMemory> {
        let mut lane = Passing::default();
        let (before, there) = events.split_at_checked(events.partition_point(|(_, spot)| spot.tick < edge.from)).unwrap_or((events, &[]));
        for (_, spot) in before {
            let Some(message) = message_at(smf, spot.place) else { continue };
            lane.step(*spot, message, edge)?;
        }
        let new = |kind| NewMessage {
            track, tick: 0, rank: Rank::State, at: At::Track(track), turn: Turn::Itself, end: None, port,
            message: ChannelMessage { channel, kind },
        };
        self.add_state(&mut lane, edge.gone, new)?;
        let sent = there.iter().map(|(_, spot)| spot.place).find(|place| edge.gone.binary_search(place).is_err()).map(|place| place.track);
        self.add_turned(&lane, sent.into_iter().chain(exclusive).min())?;
        let new = |track, at, turn, kind| NewMessage {
            track, tick: 0, rank: Rank::Begun, at, turn, end: None, port, message: ChannelMessage { channel, kind },
        };
        self.add_notes(smf, &mut lane, there, edge.over, new)
    }

    /// Adds what holds before the first event of the passage.
    fn add_state(&mut self, lane: &mut Passing, gone: &[EventPlace], new: impl Fn(ChannelKind) -> NewMessage) -> Result<(), OutOfMemory> {
        for (parameter, place) in &lane.steps {
            if lane.state.parameter(*parameter).is_none_or(|value| value.high.is_none()) {
                mem::push(&mut self.lost, *place)?;
            }
        }
        for kind in lane.state.as_messages(lane.was_reset)? {
            if let ChannelKind::KeyPressure { key, pressure } = kind
                && let Some(note) = lane.notes.iter_mut().filter(|note| note.key == key).max_by_key(|note| note.start.place)
            {
                note.pressure = Some(pressure);
                continue;
            }
            mem::push(&mut self.new, new(kind))?;
        }
        let low = lane.low.filter(|_| lane.state.velocity_low().is_some());
        for (place, kind) in [lane.glide, low].into_iter().flatten() {
            if gone.binary_search(&place).is_ok() {
                // It is listed already, with its note.
            } else if lane.notes.is_empty() {
                mem::push(&mut self.new, new(kind))?;
            } else {
                mem::push(&mut self.lost, place)?;
            }
        }
        Ok(())
    }

    /// Adds the notes that now come after something that they came before. `sent` is the first track that sends something at the
    /// first tick.
    fn add_turned(&mut self, lane: &Passing, sent: Option<usize>) -> Result<(), OutOfMemory> {
        for note in &lane.notes {
            let is_held_anew = lane.pedals.sostenuto.is_some_and(|pressed| note.start < pressed);
            let has_own = lane.state.program() == note.program || note.program.is_some_and(|own| can_return(own, lane.state.bank()));
            if is_held_anew || !has_own || sent.is_some_and(|first| first < note.start.place.track) {
                mem::push(&mut self.turned, note.start.place)?;
            }
        }
        Ok(())
    }

    /// Adds what belongs to each note over the edge. `there` are the events at the first tick: those of earlier tracks come
    /// before the note, so what they set applies after it.
    fn add_notes(
        &mut self, smf: &Smf, lane: &mut Passing, there: &[(Lane, Spot)], over: &[(EventPlace, Spot)],
        new: impl Fn(usize, At, Turn, ChannelKind) -> NewMessage,
    ) -> Result<(), OutOfMemory> {
        let mut notes = core::mem::take(&mut lane.notes);
        mem::sort_by_key(&mut notes, |note| note.start.place)?;
        lane.was_reset = false;
        let mut there = there.iter().map(|(_, spot)| *spot).peekable();
        for note in notes {
            let EventPlace { track, .. } = note.start.place;
            // Ends: each round takes an event out of `there`.
            while let Some(spot) = there.next_if(|spot| spot.place.track < track) {
                lane.step_there(smf, spot, over)?;
            }
            for (turn, kind) in around(&note, lane) {
                mem::push(&mut self.new, new(track, At::Event(note.start.place), turn, kind))?;
            }
        }
        for spot in there {
            lane.step_there(smf, spot, over)?;
        }
        mem::extend(&mut self.lost, &lane.pedals.by_hold)?;
        mem::extend(&mut self.lost, &lane.pedals.by_sostenuto)
    }
}

/// What is sent before and after a note that is cut at the start: its own program, if another one applies there, and afterwards
/// that one again; the low bits of its velocity; and the pressure on its key, unless controller 121 has reset it.
fn around(note: &Begun, lane: &Passing) -> impl Iterator<Item = (Turn, ChannelKind)> + use<> {
    let (waits, now) = (lane.state.bank(), lane.state.program());
    let own = note.program.filter(|own| now != Some(*own) && can_return(*own, waits));
    let [own_high, own_low, own_program] = choose(own);
    let now = now.filter(|_| own.is_some());
    let [high, low, program] = choose(now);
    let bank = now.map_or(waits, |now| now.bank);
    let velocity_low = note.velocity_low.map(|value| control(88, value));
    let pressure = note.pressure.and(lane.state.key_pressure(note.key)).filter(|now| !(lane.was_reset && *now == U7::MIN));
    let before = [own_high, own_low, own_program, velocity_low].map(|kind| Some((Turn::Before, kind?)));
    let behind = [
        high, low, program,
        // The bank that waits for the next program.
        waits.high.filter(|_| waits.high != bank.high).map(|value| control(0, value)),
        waits.low.filter(|_| waits.low != bank.low).map(|value| control(32, value)),
        pressure.map(|pressure| ChannelKind::KeyPressure { key: note.key, pressure }),
    ].map(|kind| Some((Turn::Behind, kind?)));
    before.into_iter().chain(behind).flatten()
}

const fn control(number: u8, value: U7) -> ChannelKind {
    ChannelKind::Control { controller: U7::low_bits(number), value }
}

/// The messages that choose a program: the bank as far as it is known, and the program.
fn choose(program: Option<Program>) -> [Option<ChannelKind>; 3] {
    let Some(Program { program, bank }) = program else { return [None; 3] };
    [bank.high.map(|value| control(0, value)), bank.low.map(|value| control(32, value)), Some(ChannelKind::Program { program })]
}

/// Whether a program can be chosen again where this bank is set: if the program had no known bank, no message can undo a bank
/// that was set later.
const fn can_return(own: Program, waits: Bank) -> bool {
    (own.bank.high.is_some() || waits.high.is_none()) && (own.bank.low.is_some() || waits.low.is_none())
}

/// The controllers for the next note, 84 and 88, that would not reach it in a passage up to `to`. Their note or note end is not
/// taken along: it is among those that are gone, or a note that begins at `to` or later. Or another one comes before it now:
/// a note over the start, behind an earlier track that sends the controller exactly there, or an end at `to`; those are among
/// `new`. One before the start counts only if it still waits there.
pub(super) fn left_alone(smf: &Smf, edge: Edge<'_>, to: u64, new: &[NewMessage]) -> Result<Vec<EventPlace>, OutOfMemory> {
    let mut alone = Vec::new();
    let is_one = |event: &Event| matches!(event.what, What::Channel(message) if matches!(controller_of(message), 84 | 88));
    if !smf.tracks.iter().flat_map(|track| &track.events).any(is_one) {
        return Ok(alone);
    }
    let devices = devices(smf.format, smf.tracks.iter())?;
    let counts = |tick: u64, message: ChannelMessage| match controller_of(message) {
        84 | 88 => tick < to,
        _ => message.is_note_start() || message.is_note_end(),
    };
    let (mut events, _) = lanes(&smf.tracks, &devices, counts)?;
    mem::sort_by_key(&mut events, |one| *one)?;
    // By lane, in the order in which they come.
    let mut ends = Vec::new();
    for new in new {
        if let (Some(end), Some(device)) = (new.end, devices.get(new.track)) {
            mem::push(&mut ends, ((*device, new.port, new.message.channel), new.track, end))?;
        }
    }
    mem::sort_by_key(&mut ends, |one| *one)?;
    let mut rest = events.as_slice();
    // Ends: each round takes at least the first one from the list.
    while let Some((lane, _)) = rest.first() {
        let (here, behind) = of_lane(rest, *lane);
        rest = behind;
        let end = ends.get(ends.partition_point(|one| one.0 < *lane)).filter(|one| one.0 == *lane).map(|one| one.2);
        alone_in_lane(smf, here, edge, to, end, &mut alone)?;
    }
    Ok(alone)
}

/// The number of a controller; 0 for other messages.
const fn controller_of(message: ChannelMessage) -> u8 {
    match message.kind {
        ChannelKind::Control { controller, .. } => controller.get(),
        _ => 0,
    }
}

/// The same for one lane. `end` is what ended the note in the whole whose end comes first at `to`.
fn alone_in_lane(
    smf: &Smf, events: &[(Lane, Spot)], edge: Edge<'_>, to: u64, end: Option<Spot>, alone: &mut Vec<EventPlace>,
) -> Result<(), OutOfMemory> {
    let mut begun = Vec::new();
    for (_, spot) in events.iter().filter(|(_, spot)| edge.begun.binary_search(&spot.place).is_ok()) {
        mem::push(&mut begun, spot.place.track)?;
    }
    mem::sort_by_key(&mut begun, |track| *track)?;
    // Whether a note over the start stands now between a controller and what it is for.
    let is_parted = |one: &Spot, taker: Option<Spot>| {
        let next = begun.get(begun.partition_point(|track| *track <= one.place.track)).filter(|_| one.tick == edge.from);
        next.is_some_and(|track| taker.is_none_or(|taker| taker.tick > edge.from || taker.place.track >= *track))
    };
    let (mut glides, mut lows) = (Vec::new(), Vec::new());
    for (_, spot) in events {
        let Some(message) = message_at(smf, spot.place) else { continue };
        let is_start = message.is_note_start();
        if !is_start && !message.is_note_end() {
            let waiting = if controller_of(message) == 84 { &mut glides } else { &mut lows };
            if spot.tick < edge.from {
                waiting.clear();
            }
            mem::push(waiting, *spot)?;
            continue;
        }
        let goes = spot.tick >= edge.from && (edge.gone.binary_search(&spot.place).is_ok() || (spot.tick >= to && is_start));
        let is_behind = spot.tick >= to && end.is_some_and(|end| end != *spot);
        for one in &lows {
            if goes || is_behind || is_parted(one, Some(*spot)) {
                mem::push(alone, one.place)?;
            }
        }
        lows.clear();
        if is_start {
            for one in &glides {
                if goes || is_parted(one, Some(*spot)) {
                    mem::push(alone, one.place)?;
                }
            }
            glides.clear();
        }
    }
    // No note comes for these.
    for one in &lows {
        if end.is_some() || is_parted(one, None) {
            mem::push(alone, one.place)?;
        }
    }
    for one in glides.iter().filter(|one| is_parted(one, None)) {
        mem::push(alone, one.place)?;
    }
    Ok(())
}

/// The first note on each channel of `next`, a file that is put after `first`, if something applies to it that `first` has set
/// there and `next` has not.
pub(super) fn left_set(first: &Smf, next: &Smf) -> Result<Vec<EventPlace>, OutOfMemory> {
    let devices = devices(first.format, first.tracks.iter().chain(&next.tracks))?;
    let (of_first, of_next) = devices.split_at_checked(first.tracks.len()).unwrap_or((&devices, &[]));
    let (mut before, _) = lanes(&first.tracks, of_first, |_, _| true)?;
    let (mut behind, _) = lanes(&next.tracks, of_next, |_, _| true)?;
    mem::sort_by_key(&mut before, |one| *one)?;
    mem::sort_by_key(&mut behind, |one| *one)?;
    let mut notes = Vec::new();
    let mut rest = behind.as_slice();
    // Ends: each round takes at least the first one from the list.
    while let Some((lane, _)) = rest.first() {
        let (here, others) = of_lane(rest, *lane);
        rest = others;
        let there = before.get(before.partition_point(|one| one.0 < *lane)..).unwrap_or_default();
        let (there, _) = of_lane(there, *lane);
        if !there.is_empty()
            && let Some(note) = first_with_more((first, there), (next, here))?
        {
            mem::push(&mut notes, note)?;
        }
    }
    Ok(notes)
}

/// The first note of the second list, if something applies to it that the first list has set.
fn first_with_more(first: (&Smf, &[(Lane, Spot)]), next: (&Smf, &[(Lane, Spot)])) -> Result<Option<EventPlace>, OutOfMemory> {
    let mut all = ChannelState::new();
    let mut own = ChannelState::new();
    // Whether an 84 of the first list waits for its note. The state does not tell whether one came since.
    let mut glides = false;
    // The parameters that a step left at a value that is not known, and that differs from the one of the second list alone.
    let mut stepped = Vec::new();
    for ((smf, events), is_next) in [(first, false), (next, true)] {
        for (_, spot) in events {
            let Some(message) = message_at(smf, spot.place) else { continue };
            if message.is_note_start() {
                if is_next {
                    let is_unknown = |parameter: &Parameter| all.parameter(*parameter).is_none_or(|value| value.high.is_none());
                    return Ok((glides || !all.is_like(&own) || stepped.iter().any(is_unknown)).then_some(spot.place));
                }
                glides = false;
            }
            if matches!(message.kind, ChannelKind::Control { controller, .. } if controller.get() == 84) {
                glides = !is_next;
            }
            let value = |state: &ChannelState| state.chosen().map(|parameter| (parameter, state.parameter(parameter)));
            let differs = !is_next || value(&all) != value(&own);
            if all.apply(message)? == Some(Remark::StepFromUnknown)
                && differs
                && let Some(parameter) = all.chosen()
            {
                mem::push(&mut stepped, parameter)?;
            }
            if is_next {
                own.apply(message)?;
            }
        }
    }
    Ok(None)
}

/// The lanes of some tracks with the numbers of their devices, and the events that count; only the second list is sorted.
fn lanes(tracks: &[Track], devices: &[usize], counts: impl Fn(u64, ChannelMessage) -> bool) -> Result<Lanes, OutOfMemory> {
    let (mut events, mut reach) = (Vec::new(), Vec::new());
    for ((track, content), device) in tracks.iter().numbered().zip(devices) {
        let (device, mut port) = (*device, 0);
        // What was noted last, so that a long track is not noted at each event.
        let (mut last, mut last_exclusive) = (None, None);
        for (event, content) in content.events.iter().numbered() {
            port = port_of(&content.what).unwrap_or(port);
            match &content.what {
                What::Channel(message) => {
                    let lane = (device, port, message.channel);
                    if last.replace(lane) != Some(lane) {
                        mem::push(&mut reach, (lane, track))?;
                    }
                    if counts(content.tick().at, *message) {
                        mem::push(&mut events, (lane, Spot { tick: content.tick().at, place: EventPlace { track, event } }))?;
                    }
                }
                What::SysEx(_) | What::Escape(_) if last_exclusive.replace(port) != Some(port) => {
                    for channel in (0..16).filter_map(Channel::new) {
                        mem::push(&mut reach, ((device, port, channel), track))?;
                    }
                }
                _ => {}
            }
        }
    }
    mem::sort_by_key(&mut reach, |one| *one)?;
    reach.dedup();
    Ok((events, reach))
}

/// For each track a number for its device, the same for all that name the same one or none; in format 2 its own number.
fn devices<'a>(format: Format, tracks: impl Iterator<Item = &'a Track>) -> Result<Vec<usize>, OutOfMemory> {
    let mut names = Vec::new();
    for (track, content) in tracks.numbered() {
        let name = content.events.iter().find_map(|event| match &event.what {
            What::Text(TextKind::Device, name) => Some(name.as_slice()),
            _ => None,
        });
        mem::push(&mut names, (name, track))?;
    }
    let mut devices = Vec::new();
    mem::reserve_exact(&mut devices, names.len())?;
    if format == Format::Patterns {
        for (_, track) in names {
            mem::push(&mut devices, track)?;
        }
        return Ok(devices);
    }
    mem::sort_by_key(&mut names, |one| *one)?;
    let mut numbered = Vec::new();
    mem::reserve_exact(&mut numbered, names.len())?;
    let mut first: Option<(Option<&[u8]>, usize)> = None;
    for (name, track) in names {
        let (_, device) = *first.insert(first.filter(|first| first.0 == name).unwrap_or((name, track)));
        mem::push(&mut numbered, (track, device))?;
    }
    mem::sort_by_key(&mut numbered, |one| *one)?;
    for (_, device) in numbered {
        mem::push(&mut devices, device)?;
    }
    Ok(devices)
}
