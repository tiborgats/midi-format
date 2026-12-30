//! Reads a MIDI Clip File.
//!
//! One pass over the packets, whose sizes are fixed; so reading always goes on, and no step looks back. The rules for the order
//! (M2-116 sections 5 to 7) are checked at each packet.

use alloc::vec::Vec;
use core::ops::Range;

use super::{
    Clip, ClipEvent, ClipMessage,
    model::part_of_data,
    parts::{self, Waits},
    rules::{Beat, Protocols, is_from_all_to_all, is_possible, is_wrongly_addressed},
};
use crate::{
    bytes::Cursor,
    mem::{self, Limit, OutOfMemory},
    message::packet::{Flex, FlexKind, Form, Packet, PacketMessage, Stream, Utility, is_real_time},
    numbered::Numbering,
    read::Refused,
    report::{ClipFault, Done, FindingKind, Found, Level, Place, Report, Stretch, StretchKind},
    smf::{
        Tick,
        frame::{Lead, damage, harmless},
    },
    value::Group,
};

/// The eight bytes with which the file begins.
pub(crate) const HEADER: &[u8] = b"SMF2CLIP";

/// Finds the first [`HEADER`] that is followed by at least one whole packet.
pub(crate) fn find_header(bytes: &[u8]) -> Option<u32> {
    let mut cursor = Cursor::new(bytes, 0);
    // Ends: each round takes a byte.
    while !cursor.is_empty() {
        let mut ahead = cursor;
        if ahead.take(HEADER.len()) == Some(HEADER) && next_packet(&mut ahead).is_some() {
            return Some(cursor.at());
        }
        cursor.byte();
    }
    None
}

/// Reads a file of less than 4 GiB that begins with [`HEADER`], or has it after other bytes.
pub(crate) fn read(
    bytes: &[u8],
    lead: Option<Lead>,
    limit: &Limit,
) -> Result<(Clip, Report), Refused> {
    let mut cursor = Cursor::new(bytes, 0);
    whole(&mut cursor, lead, limit).map_err(|OutOfMemory| Refused::for_memory(limit, cursor.at()))
}

fn whole(
    cursor: &mut Cursor<'_>,
    lead: Option<Lead>,
    limit: &Limit,
) -> Result<(Clip, Report), OutOfMemory> {
    let mut reader = Reader::new(limit);
    if let Some(Lead { size, found, kind }) = lead {
        cursor.take(usize::try_from(size).unwrap_or(usize::MAX));
        reader.find_at(found, &(0..size), None)?;
        reader.stretch(0..size, kind)?;
    }
    let from = cursor.at();
    cursor.take(HEADER.len());
    reader.header = from..cursor.at();
    reader.stretch(from..cursor.at(), StretchKind::Header)?;
    // Ends: each round takes a packet of at least four bytes.
    loop {
        let from = cursor.at();
        let Some(packet) = next_packet(cursor) else {
            break;
        };
        reader.packet(packet, from..cursor.at(), *cursor)?;
    }
    reader.finish(cursor.at(), cursor.left())
}

/// The next packet. `None`, without moving, if not all of it is there.
fn next_packet(cursor: &mut Cursor<'_>) -> Option<Packet> {
    let left = cursor.left();
    // As many bytes as the longest packet has. Near the end of the file zeros stand for those that are missing.
    let bytes = left.first_chunk::<16>().copied().unwrap_or_else(|| {
        let mut bytes = [0; 16];
        for (to, from) in bytes.iter_mut().zip(left) {
            *to = *from;
        }
        bytes
    });
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = bytes;
    let words = [[a, b, c, d], [e, f, g, h], [i, j, k, l], [m, n, o, p]].map(u32::from_be_bytes);
    let (packet, size) = Packet::from_words(&words)?;
    // Four bytes for each of at most four words. This fails if the packet has some of those that are missing.
    cursor.take(size.saturating_mul(4))?;
    Some(packet)
}

/// The lists of the model.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Profiles,
    Before,
    After,
    AfterEnd,
}

/// A long message whose end has not come.
#[derive(Clone, Copy)]
struct Open {
    part: Part,
    /// Its place in that list.
    event: u32,
    waits: Waits,
    /// Whether it was reported that another packet came between its parts where none may.
    interrupted: bool,
}

/// The clockstamps and empty messages since the last packet of another kind.
#[derive(Clone, Copy, Default)]
struct Stamps {
    /// The place of the first of them.
    from: Option<u32>,
    count: u32,
    /// The ticks of the last clockstamp.
    last: u32,
    noop: bool,
}

/// What is known of a group.
#[derive(Clone, Copy, Default)]
struct OfGroup {
    /// Its first event.
    first: Option<(u32, u32, Tick)>,
    has_tempo: bool,
    /// Whether a tempo and a time signature came before Start of Clip.
    tempo_before: bool,
    meter_before: bool,
    /// The last tempo and the last time signature after it.
    tempo: Option<(u64, Packet)>,
    meter: Option<(u64, Packet)>,
    protocols: Protocols,
}

struct Reader<'a> {
    limit: &'a Limit,
    clip: Clip,
    report: Report,
    /// The place of the header, for what is missing in the whole file.
    header: Range<u32>,
    /// The time that the clockstamps have reached, and whether it is certain.
    tick: u64,
    certain: bool,
    stamps: Stamps,
    /// The part that the next event belongs to. It never is `Profiles`.
    part: Part,
    open: Vec<Option<Open>>,
    ticks_seen: bool,
    /// Whether a tempo or a time signature may share the clockstamp of the ticks per quarter note.
    shares: bool,
    /// Whether anything but tempos and time signatures came before Start of Clip.
    others_before: bool,
    /// The clockstamp of Start of Clip, as long as only tempos and time signatures came after it.
    start_stamp: Option<u32>,
    /// Whether End of Clip came in its proper form: with a clockstamp of its own and without reserved bits.
    ended: bool,
    /// The groups that were met. On the stack all 16 would take more than a kilobyte.
    groups: Vec<(Group, OfGroup)>,
    damaged: bool,
}

const fn fault(fault: ClipFault) -> FindingKind {
    FindingKind::Clip(fault)
}

/// A rule was broken, but there is no doubt about what is meant.
const fn repaired(kind: ClipFault) -> Found {
    harmless(fault(kind), Level::Repaired, Done::Kept)
}

/// The order of the packets was broken: packets may be missing, or be at the wrong place.
const fn disorder(kind: ClipFault, done: Done) -> Found {
    damage(fault(kind), Level::Uncertain, done)
}

impl<'a> Reader<'a> {
    fn new(limit: &'a Limit) -> Self {
        Self {
            limit,
            clip: Clip {
                ticks_per_quarter: None,
                profiles: Vec::new(),
                before: Vec::new(),
                start: None,
                after: Vec::new(),
                end: None,
                after_end: Vec::new(),
                timing_certain: true,
            },
            report: Report::default(),
            header: 0..0,
            tick: 0,
            certain: true,
            stamps: Stamps::default(),
            part: Part::Before,
            open: Vec::new(),
            ticks_seen: false,
            shares: false,
            others_before: false,
            start_stamp: None,
            ended: false,
            groups: Vec::new(),
            damaged: false,
        }
    }

    const fn now(&self) -> Tick {
        Tick {
            at: self.tick,
            certain: self.certain,
        }
    }

    fn list(&mut self, part: Part) -> &mut Vec<ClipEvent> {
        match part {
            Part::Profiles => &mut self.clip.profiles,
            Part::Before => &mut self.clip.before,
            Part::After => &mut self.clip.after,
            Part::AfterEnd => &mut self.clip.after_end,
        }
    }

    fn find(&mut self, found: Found, bytes: &Range<u32>) -> Result<(), OutOfMemory> {
        let tick = Some(self.now());
        self.find_at(found, bytes, tick)
    }

    fn find_at(
        &mut self,
        found: Found,
        bytes: &Range<u32>,
        tick: Option<Tick>,
    ) -> Result<(), OutOfMemory> {
        self.damaged |= found.damage;
        self.report.add(
            self.limit,
            found,
            Place {
                bytes: bytes.start..bytes.end,
                tick,
            },
        )
    }

    /// Finds that something is missing in the whole file.
    fn find_header(&mut self, found: Found) -> Result<(), OutOfMemory> {
        let header = self.header.start..self.header.end;
        self.find_at(found, &header, None)
    }

    /// Finds something about an event that is in its list, and makes its level as bad.
    fn find_in(&mut self, found: Found, open: Open) -> Result<(), OutOfMemory> {
        let Some(event) = self.event(open) else {
            return Ok(());
        };
        event.worsen(found.level);
        let (bytes, tick) = (event.bytes(), event.tick());
        self.find_at(found, &bytes, Some(tick))
    }

    fn event(&mut self, open: Open) -> Option<&mut ClipEvent> {
        self.list(open.part)
            .get_mut(usize::try_from(open.event).ok()?)
    }

    fn stretch(&mut self, bytes: Range<u32>, kind: StretchKind) -> Result<(), OutOfMemory> {
        self.report.stretch(self.limit, Stretch { bytes, kind })
    }

    /// Takes the next packet; `ahead` is the place after it.
    fn packet(
        &mut self,
        packet: Packet,
        bytes: Range<u32>,
        ahead: Cursor<'_>,
    ) -> Result<(), OutOfMemory> {
        let message = packet.message();
        match message {
            PacketMessage::Utility(Utility::DeltaClockstamp(ticks)) => {
                self.stamps.from.get_or_insert(bytes.start);
                // At most one for each four bytes of the file.
                self.stamps.count = self.stamps.count.saturating_add(1);
                self.stamps.last = ticks.get();
                // At most 2^30 clockstamps of 20 bits.
                self.tick = self.tick.saturating_add(u64::from(ticks.get()));
                return self.look_at_reserved_bits(packet, &bytes);
            }
            PacketMessage::Utility(Utility::Noop) => {
                self.stamps.from.get_or_insert(bytes.start);
                self.stamps.noop = true;
                return self.look_at_reserved_bits(packet, &bytes);
            }
            _ => {}
        }
        let stamps = core::mem::take(&mut self.stamps);
        let bytes = stamps.from.unwrap_or(bytes.start)..bytes.end;
        match message {
            _ if self.part == Part::AfterEnd => {}
            PacketMessage::Utility(Utility::TicksPerQuarter(ticks)) => {
                self.look_at_reserved_bits(packet, &bytes)?;
                self.ticks_per_quarter(ticks, stamps, bytes.start..bytes.end)?;
                return Ok(());
            }
            PacketMessage::Stream(Stream::StartOfClip) => {
                self.look_at_reserved_bits(packet, &bytes)?;
                return self.start_of_clip(stamps, bytes);
            }
            PacketMessage::Stream(Stream::EndOfClip) => {
                self.look_at_reserved_bits(packet, &bytes)?;
                if stamps.count == 0 {
                    self.find(repaired(ClipFault::ClockstampMissing), &bytes)?;
                }
                self.ended = stamps.count > 0 && packet.reserved_bits() == [0; 4];
                self.clip.end = Some(self.now());
                self.close_all()?;
                self.part = Part::AfterEnd;
                return self.stretch(bytes, StretchKind::Frame);
            }
            _ => {}
        }
        self.interrupt(packet, &message, &bytes)?;
        self.part_or_event(packet, &message, stamps, bytes, ahead)
    }

    /// Reports bits that must be 0. An event keeps them; for other packets they are kept nowhere.
    fn look_at_reserved_bits(
        &mut self,
        packet: Packet,
        bytes: &Range<u32>,
    ) -> Result<(), OutOfMemory> {
        if packet.reserved_bits() == [0; 4] {
            return Ok(());
        }
        self.find(
            harmless(
                fault(ClipFault::ReservedBits),
                Level::Repaired,
                Done::Skipped,
            ),
            bytes,
        )
    }

    fn ticks_per_quarter(
        &mut self,
        ticks: Option<core::num::NonZeroU16>,
        stamps: Stamps,
        bytes: Range<u32>,
    ) -> Result<(), OutOfMemory> {
        if self.ticks_seen {
            self.find(disorder(ClipFault::TicksTwice, Done::KeptBefore), &bytes)?;
            return self.stretch(bytes, StretchKind::Skipped);
        }
        self.ticks_seen = true;
        self.shares = true;
        self.clip.ticks_per_quarter = ticks;
        if ticks.is_none() {
            self.find(
                harmless(
                    fault(ClipFault::TicksMissing),
                    Level::Uncertain,
                    Done::KeptRaw,
                ),
                &bytes,
            )?;
        }
        if self.part == Part::After || !self.clip.before.is_empty() || self.tick > 0 {
            // At another tick than 0 a clockstamp is wrong, and with it all times: the trial decided it.
            self.find(disorder(ClipFault::Order, Done::Kept), &bytes)?;
        } else {
            if stamps.count == 0 {
                self.find(repaired(ClipFault::ClockstampMissing), &bytes)?;
            }
            if stamps.noop {
                // Nothing but its clockstamp stands before it by the standard.
                self.find(repaired(ClipFault::Order), &bytes)?;
            }
        }
        self.stretch(bytes, StretchKind::Frame)
    }

    fn start_of_clip(&mut self, stamps: Stamps, bytes: Range<u32>) -> Result<(), OutOfMemory> {
        if self.clip.start.is_some() {
            self.find(disorder(ClipFault::StartOfClip, Done::Skipped), &bytes)?;
            return self.stretch(bytes, StretchKind::Skipped);
        }
        if stamps.count == 0 {
            self.find(repaired(ClipFault::ClockstampMissing), &bytes)?;
        }
        self.clip.start = Some(self.now());
        self.part = Part::After;
        self.start_stamp = (stamps.count > 0 && stamps.last > 0).then_some(stamps.last);
        self.stretch(bytes, StretchKind::Frame)
    }

    /// M2-104 section 7.7.1: any other packet of its group ends a message of System Exclusive with 7 bits, those of
    /// System Real Time excepted.
    fn interrupt(
        &mut self,
        packet: Packet,
        message: &PacketMessage,
        bytes: &Range<u32>,
    ) -> Result<(), OutOfMemory> {
        let Some(group) = packet.group() else {
            return Ok(());
        };
        if matches!(message, PacketMessage::SysEx7(_)) || is_real_time(packet) {
            return Ok(());
        }
        // The slot of these messages is the number of the group.
        let Some(open) = self
            .open
            .get_mut(usize::from(group.get()))
            .and_then(Option::as_mut)
        else {
            return Ok(());
        };
        if core::mem::replace(&mut open.interrupted, true) {
            return Ok(());
        }
        let open = *open;
        if let Some(event) = self.event(open) {
            event.worsen(Level::Uncertain);
        }
        let found = harmless(
            FindingKind::SysExInterrupted,
            Level::Uncertain,
            Done::Guessed,
        );
        self.find(
            Found {
                also: Some(Done::Stopped),
                ..found
            },
            bytes,
        )
    }

    fn part_or_event(
        &mut self,
        packet: Packet,
        message: &PacketMessage,
        stamps: Stamps,
        bytes: Range<u32>,
        ahead: Cursor<'_>,
    ) -> Result<(), OutOfMemory> {
        let slot = parts::slot(message);
        let open = slot.and_then(|slot| self.open.get(slot).copied().flatten());
        let step = parts::step(packet, message, open.map(|open| open.waits));
        let (reserved, place) = (message.lacks_bits_of(packet), bytes.start..bytes.end);
        let event = match open {
            Some(open) if !step.begins => {
                self.further_part(packet, open, stamps, &bytes)?;
                open
            }
            _ => {
                if let Some(old) = open {
                    self.end_broken(old)?;
                }
                let part = self.begin(packet, message, stamps, bytes, ahead)?;
                // A file has less than 2^30 packets.
                let event =
                    u32::try_from(self.list(part).len().saturating_sub(1)).unwrap_or(u32::MAX);
                Open {
                    part,
                    event,
                    waits: Waits::default(),
                    interrupted: false,
                }
            }
        };
        if reserved {
            if let Some(event) = self.event(event) {
                event.worsen(Level::Repaired);
            }
            self.find(repaired(ClipFault::ReservedBits), &place)?;
        }
        if !step.sound {
            self.find_in(
                harmless(fault(ClipFault::PartsBroken), Level::Uncertain, Done::Kept),
                event,
            )?;
        }
        if let Some(slot) = slot {
            if step.then.is_some() && self.open.len() <= slot {
                // At most twice for a file: first for the few kinds that are common.
                let size = if slot < parts::FEW_SLOTS {
                    parts::FEW_SLOTS
                } else {
                    parts::SLOTS
                };
                let more = size.saturating_sub(self.open.len());
                self.limit.reserve_exact(&mut self.open, more)?;
                // Ends: each round adds one.
                while self.open.len() < size {
                    mem::push(&mut self.open, None)?;
                }
            }
            if let Some(entry) = self.open.get_mut(slot) {
                *entry = step.then.map(|waits| Open { waits, ..event });
            }
        }
        if step.then.is_none() {
            self.look_at_whole(event)
        } else {
            Ok(())
        }
    }

    /// Adds a part to its message, whose time is that of its first part.
    fn further_part(
        &mut self,
        packet: Packet,
        open: Open,
        stamps: Stamps,
        bytes: &Range<u32>,
    ) -> Result<(), OutOfMemory> {
        let (limit, now, part) = (self.limit, self.tick, self.part);
        let Some(event) = self.event(open) else {
            return Ok(());
        };
        let follows = event.add_part(limit, packet, bytes.start..bytes.end)?;
        let elsewhere = stamps.count > 0
            || event.tick().at != now
            || (open.part != part && !(open.part == Part::Profiles && part == Part::Before));
        if elsewhere {
            event.worsen(Level::Repaired);
            self.find(repaired(ClipFault::ClockstampInside), bytes)?;
        }
        self.stretch(
            bytes.start..bytes.end,
            if follows {
                StretchKind::Events(0)
            } else {
                StretchKind::Parts
            },
        )
    }

    /// Adds an event, and judges its place.
    fn begin(
        &mut self,
        packet: Packet,
        message: &PacketMessage,
        stamps: Stamps,
        bytes: Range<u32>,
        ahead: Cursor<'_>,
    ) -> Result<Part, OutOfMemory> {
        let beat = Beat::with_address(message);
        let mut level = Level::Exact;
        let part = match self.part {
            Part::AfterEnd => {
                self.find_worse(repaired(ClipFault::AfterEndOfClip), &bytes, &mut level)?;
                Part::AfterEnd
            }
            Part::After => {
                self.look_at_music(packet, beat, stamps, &bytes, &mut level)?;
                Part::After
            }
            Part::Before | Part::Profiles => {
                let is_profile = begins_profile(message, ahead);
                if is_profile && !self.ticks_seen && self.clip.before.is_empty() {
                    if stamps.count > 0 || stamps.noop {
                        self.find_worse(repaired(ClipFault::Order), &bytes, &mut level)?;
                    }
                    Part::Profiles
                } else {
                    self.look_at_setting(beat, is_profile, stamps, &bytes, &mut level)?;
                    Part::Before
                }
            }
        };
        let wrong = match message {
            PacketMessage::Damaged(_) => Some(fault(ClipFault::PacketDamaged)),
            PacketMessage::Flex(Flex {
                kind: FlexKind::Tempo(None),
                ..
            }) => Some(FindingKind::TempoZero),
            PacketMessage::Flex(Flex {
                kind: FlexKind::TimeSignature(meter),
                ..
            }) if !is_possible(*meter) => Some(FindingKind::TimeSignatureImpossible),
            _ => None,
        };
        if let Some(kind) = wrong {
            self.find_worse(
                harmless(kind, Level::Uncertain, Done::KeptRaw),
                &bytes,
                &mut level,
            )?;
        }
        if is_wrongly_addressed(message) {
            self.find_worse(
                harmless(fault(ClipFault::AddressWrong), Level::Uncertain, Done::Kept),
                &bytes,
                &mut level,
            )?;
        }
        let now = self.now();
        let mut is_second = false;
        if let Some(group) = packet.group().filter(|_| part != Part::AfterEnd)
            && let Some(entry) = self.group(group)?
        {
            entry.first.get_or_insert((bytes.start, bytes.end, now));
            entry.has_tempo |= matches!(beat, Some((Beat::Tempo(_), true)));
            is_second = entry.protocols.gets_second(message);
        }
        if is_second {
            self.find_worse(repaired(ClipFault::BothProtocols), &bytes, &mut level)?;
        }
        // The time of a clip in memory is far below the largest.
        if let Some(event) = ClipEvent::new(
            now,
            bytes.start..bytes.end,
            level,
            ClipMessage::read(packet),
        ) {
            self.limit.push_tight(self.list(part), event)?;
        }
        self.stretch(bytes, StretchKind::Events(1))?;
        Ok(part)
    }

    /// What is known of a group, of which nothing is known at first. There always is an entry.
    fn group(&mut self, group: Group) -> Result<Option<&mut OfGroup>, OutOfMemory> {
        let at = match self.groups.iter().place_of(|(met, _)| *met == group) {
            Some(at) => at,
            None => {
                // One by one: most clips have few groups, and none has more than 16.
                self.limit
                    .push_tight(&mut self.groups, (group, OfGroup::default()))?;
                self.groups.len().saturating_sub(1)
            }
        };
        Ok(self.groups.get_mut(at).map(|(_, known)| known))
    }

    fn find_worse(
        &mut self,
        found: Found,
        bytes: &Range<u32>,
        level: &mut Level,
    ) -> Result<(), OutOfMemory> {
        *level = found.level.max(*level);
        self.find(found, bytes)
    }

    /// An event before Start of Clip that is not a Set Profile On at its place.
    fn look_at_setting(
        &mut self,
        beat: Option<(Beat, bool)>,
        is_profile: bool,
        stamps: Stamps,
        bytes: &Range<u32>,
        level: &mut Level,
    ) -> Result<(), OutOfMemory> {
        // Each has a clockstamp of its own; only a tempo and a time signature may share that of the ticks per quarter note.
        if stamps.count == 0 && !(self.shares && beat.is_some()) {
            self.find_worse(repaired(ClipFault::ClockstampMissing), bytes, level)?;
        }
        // One that is not for its whole group does not count as a tempo or time signature.
        let Some((beat, true)) = beat else {
            self.shares = false;
            self.others_before = true;
            if is_profile {
                self.find_worse(disorder(ClipFault::Order, Done::Kept), bytes, level)?;
            }
            return Ok(());
        };
        let (mut twice, mut out_of_order, mut alone) = (false, self.others_before, false);
        let (Beat::Tempo(group) | Beat::Meter(group, _)) = beat;
        if let Some(entry) = self.group(group)? {
            match beat {
                Beat::Tempo(_) => {
                    twice = core::mem::replace(&mut entry.tempo_before, true);
                    out_of_order |= entry.meter_before && !twice;
                }
                Beat::Meter(..) => {
                    twice = core::mem::replace(&mut entry.meter_before, true);
                    alone = !entry.tempo_before;
                }
            }
        }
        if twice {
            let found = disorder(ClipFault::TempoTwice, Done::Guessed);
            self.find_worse(
                Found {
                    also: Some(Done::KeptBefore),
                    ..found
                },
                bytes,
                level,
            )?;
        }
        if out_of_order || self.tick > 0 {
            self.find_worse(disorder(ClipFault::Order, Done::Kept), bytes, level)?;
        } else if alone {
            self.find_worse(repaired(ClipFault::Order), bytes, level)?;
        }
        Ok(())
    }

    /// An event after Start of Clip.
    fn look_at_music(
        &mut self,
        packet: Packet,
        beat: Option<(Beat, bool)>,
        stamps: Stamps,
        bytes: &Range<u32>,
        level: &mut Level,
    ) -> Result<(), OutOfMemory> {
        let start_stamp = self.start_stamp.take();
        // One that is not for its whole group does not count.
        let Some((beat, true)) = beat else {
            return Ok(());
        };
        let (Beat::Tempo(group) | Beat::Meter(group, _)) = beat;
        let is_first = self.group(group)?.is_some_and(|entry| match beat {
            Beat::Tempo(_) => entry.tempo.is_none(),
            Beat::Meter(..) => entry.meter.is_none(),
        });
        // Only the first may repeat it (section 7.1.1). One that shares it, or has another, shows that the next is a step.
        if is_first && stamps.count == 1 && !stamps.noop && start_stamp == Some(stamps.last) {
            self.start_stamp = start_stamp;
            // The clockstamp was added when it came.
            self.tick = self.tick.saturating_sub(u64::from(stamps.last));
            self.certain = false;
            let found = harmless(
                fault(ClipFault::ClockstampRepeated),
                Level::Uncertain,
                Done::Guessed,
            );
            self.find_worse(
                Found {
                    also: Some(Done::Kept),
                    ..found
                },
                bytes,
                level,
            )?;
        }
        let now = self.tick;
        let Some(entry) = self.group(group)? else {
            return Ok(());
        };
        let last = if matches!(beat, Beat::Tempo(_)) {
            &mut entry.tempo
        } else {
            &mut entry.meter
        };
        if last
            .replace((now, packet))
            .is_some_and(|(tick, before)| tick == now && before.message() != packet.message())
        {
            // The last one counts, as for every other event.
            let found = harmless(FindingKind::TempoTwice, Level::Uncertain, Done::Guessed);
            self.find_worse(
                Found {
                    also: Some(Done::KeptBefore),
                    ..found
                },
                bytes,
                level,
            )?;
        }
        Ok(())
    }

    /// Looks at what a message says once all of it is there.
    fn look_at_whole(&mut self, open: Open) -> Result<(), OutOfMemory> {
        let limit = self.limit;
        let Some(event) = self.event(open) else {
            return Ok(());
        };
        if is_property_exchange(&event.message) {
            return self.find_in(repaired(ClipFault::PropertyExchange), open);
        }
        if open.part != Part::Profiles {
            return Ok(());
        }
        let level = match is_from_all_to_all(limit, &event.message)? {
            Some(true) => return Ok(()),
            Some(false) => Level::Repaired,
            None => Level::Uncertain,
        };
        self.find_in(
            harmless(fault(ClipFault::ProfileWrong), level, Done::Kept),
            open,
        )
    }

    /// Ends a message whose last part never came.
    fn end_broken(&mut self, open: Open) -> Result<(), OutOfMemory> {
        self.find_in(
            harmless(fault(ClipFault::PartsBroken), Level::Uncertain, Done::Kept),
            open,
        )?;
        self.look_at_whole(open)
    }

    fn close_all(&mut self) -> Result<(), OutOfMemory> {
        let given_back = mem::size(&self.open);
        for open in core::mem::take(&mut self.open).into_iter().flatten() {
            self.end_broken(open)?;
        }
        self.limit.less(given_back);
        Ok(())
    }

    /// Judges what only the whole file shows. `rest` is what is left of it, from `at` on: no whole packet.
    fn finish(mut self, at: u32, rest: &[u8]) -> Result<(Clip, Report), OutOfMemory> {
        if let Some(from) = self.stamps.from {
            if self.part == Part::AfterEnd {
                self.find(
                    harmless(
                        fault(ClipFault::AfterEndOfClip),
                        Level::Repaired,
                        Done::Skipped,
                    ),
                    &(from..at),
                )?;
                self.stretch(from..at, StretchKind::Skipped)?;
            } else {
                self.stretch(from..at, StretchKind::Frame)?;
            }
        }
        // The size was looked at before anything was read.
        let size = at.saturating_add(u32::try_from(rest.len()).unwrap_or(u32::MAX));
        if at < size && self.ended {
            // A byte that is missing or one too many before End of Clip would have moved that away from its place.
            self.find(
                harmless(
                    fault(ClipFault::AfterEndOfClip),
                    Level::Repaired,
                    Done::Skipped,
                ),
                &(at..size),
            )?;
            self.stretch(at..size, StretchKind::Skipped)?;
        } else if at < size {
            if rest.len() >= 4 {
                self.find(
                    harmless(FindingKind::FileCut, Level::Lost, Done::Stopped),
                    &(at..size),
                )?;
            }
            // All packets have a multiple of four bytes.
            let odd = u32::try_from(rest.len() & 3).unwrap_or(0);
            if odd > 0 {
                let place = size.saturating_sub(odd)..size;
                self.find(
                    damage(fault(ClipFault::SizeOdd), Level::Lost, Done::Stopped),
                    &place,
                )?;
            }
            self.stretch(at..size, StretchKind::Lost)?;
        }
        self.close_all()?;
        if !self.ticks_seen {
            self.find_header(disorder(ClipFault::TicksMissing, Done::Kept))?;
        }
        if self.clip.start.is_none() {
            self.find_header(disorder(ClipFault::StartOfClip, Done::Kept))?;
            // Where the music begins nobody can tell, so all of it is taken for music.
            core::mem::swap(&mut self.clip.before, &mut self.clip.after);
        }
        if self.clip.end.is_none() {
            self.find(
                disorder(ClipFault::EndOfClipMissing, Done::Kept),
                &(size..size),
            )?;
        }
        self.look_at_tempos()?;
        if self.damaged {
            self.doubt_everything();
        }
        Ok((self.clip, self.report))
    }

    /// A clip without a tempo, and groups without one of their own.
    fn look_at_tempos(&mut self) -> Result<(), OutOfMemory> {
        let groups = core::mem::take(&mut self.groups);
        if groups.iter().any(|(_, known)| known.has_tempo) {
            // In the order of their numbers, not of their first events.
            for number in (0..0x10_u8).map(Group::low_bits) {
                let known = groups
                    .iter()
                    .find(|(group, known)| *group == number && !known.has_tempo);
                if let Some((from, to, tick)) = known.and_then(|(_, known)| known.first) {
                    let found = harmless(
                        fault(ClipFault::GroupWithoutTempo),
                        Level::Exact,
                        Done::Kept,
                    );
                    self.find_at(found, &(from..to), Some(tick))?;
                }
            }
        } else {
            self.find_header(harmless(FindingKind::NoTempo, Level::Exact, Done::Kept))?;
        }
        self.limit.less(mem::size(&groups));
        Ok(())
    }

    /// One damage makes the whole clip Uncertain.
    fn doubt_everything(&mut self) {
        let Clip {
            profiles,
            before,
            after,
            after_end,
            start,
            end,
            timing_certain,
            ..
        } = &mut self.clip;
        for event in profiles
            .iter_mut()
            .chain(before)
            .chain(after)
            .chain(after_end)
        {
            event.worsen(Level::Uncertain);
            event.doubt_time();
        }
        for tick in [start, end].into_iter().flatten() {
            tick.certain = false;
        }
        *timing_certain = false;
        self.report.doubt_times();
    }
}

/// Whether a Set Profile On of MIDI-CI begins here, `7E`, a device, `0D 22`; `ahead` is the place after the packet. A first part
/// may hold less than these four bytes, so further parts are looked at as long as no other packet comes between.
fn begins_profile(message: &PacketMessage, mut ahead: Cursor<'_>) -> bool {
    let PacketMessage::SysEx7(first) = message else {
        return false;
    };
    if !matches!(first.form, Form::Start | Form::Complete) {
        return false;
    }
    let mut wanted = [Some(0x7E), None, Some(0x0D), Some(0x22)].into_iter();
    let mut part = *message;
    // Ends: each round takes the next packet.
    loop {
        for byte in part_of_data(&part).as_slice() {
            match wanted.next() {
                Some(Some(value)) if value != *byte => return false,
                Some(_) => {}
                None => return true,
            }
        }
        if wanted.as_slice().is_empty() {
            return true;
        }
        match next_packet(&mut ahead).map(Packet::message) {
            Some(PacketMessage::SysEx7(next))
                if next.group == first.group && matches!(next.form, Form::Continue | Form::End) =>
            {
                part = PacketMessage::SysEx7(next);
            }
            _ => return false,
        }
    }
}

/// Whether it is a message of Property Exchange: `7E`, a device, `0D`, and 30 to 3F, or the same in System Exclusive 8,
/// where the manufacturer number takes two bytes.
pub(super) fn is_property_exchange(message: &ClipMessage) -> bool {
    match message.message() {
        PacketMessage::SysEx7(_) => matches!(message.first_data(), [0x7E, _, 0x0D, 0x30..=0x3F, _]),
        PacketMessage::SysEx8(_) => {
            matches!(message.first_data(), [0x00, 0x7E, _, 0x0D, 0x30..=0x3F])
        }
        _ => false,
    }
}
