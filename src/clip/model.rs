//! A MIDI Clip File in memory: its events and their messages.

use alloc::vec::Vec;
use core::{num::NonZeroU16, ops::Range};

use super::parts::{self, Shape};
use crate::{
    mem::{self, Limit, OutOfMemory},
    message::packet::{
        Bytes, Flex, FlexKind, FlexText, Packet, PacketMessage, Stream, SysEx8Part, Utility,
    },
    numbered::Numbering,
    report::Level,
    smf::{Tick, edit::Difference, event::Marks},
    value::{Group, ordered},
};

/// A MIDI Clip File (`.midi2`). It holds everything that was in the file, faulty parts too.
/// Does not implement `Clone` to stay OOM-safe; use [`Clip::try_clone`].
///
/// Each event has its tick, counted from the beginning of the file. The packets with which the file states times, clockstamps and
/// empty messages (NOOP), are not in here: the reader and the writer take care of them.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Clip {
    /// Ticks in a quarter note. `None` if the file does not state it, or states 0. Times in seconds are then not known.
    pub ticks_per_quarter: Option<NonZeroU16>,
    /// The Set Profile On messages at the beginning of the file, which ask the receiver to switch on a profile of MIDI-CI.
    pub profiles: Vec<ClipEvent>,
    /// The settings for the receiver before the music: first tempo and time signature, then instruments, volumes and so on.
    pub before: Vec<ClipEvent>,
    /// When the music and its first bar begin. `None` if the file has no Start of Clip; all events except profiles are then in
    /// [`Self::after`].
    pub start: Option<Tick>,
    /// The music, in the order of the file.
    pub after: Vec<ClipEvent>,
    /// When the clip ends. `None` if the file has no End of Clip.
    pub end: Option<Tick>,
    /// What comes after End of Clip, where nothing is allowed.
    pub after_end: Vec<ClipEvent>,
    /// Whether the ticks per quarter note and the tempos can be trusted. The reader sets this to `false` if the clip is damaged; no
    /// time in seconds is certain then. [`Clip::settle`] accepts them.
    pub timing_certain: bool,
}

/// The place of something in a clip. All numbers count from 0. Places are ordered as in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ClipPlace {
    /// An entry of [`Clip::profiles`].
    Profile(usize),
    /// An entry of [`Clip::before`].
    Before(usize),
    /// The mark Start of Clip.
    Start,
    /// An entry of [`Clip::after`].
    After(usize),
    /// The mark End of Clip.
    End,
    /// An entry of [`Clip::after_end`].
    AfterEnd(usize),
}

ordered!(ClipPlace, |one| one.numbers());

impl ClipPlace {
    /// The part of the clip, and the place in it.
    pub(crate) const fn numbers(self) -> (usize, usize) {
        match self {
            Self::Profile(event) => (0, event),
            Self::Before(event) => (1, event),
            Self::Start => (2, 0),
            Self::After(event) => (3, event),
            Self::End => (4, 0),
            Self::AfterEnd(event) => (5, event),
        }
    }
}

/// A message with its time, its bytes in the file, and how far it can be trusted.
///
/// `==` compares all of these. To compare only the tick and the message, use [`ClipEvent::same_content`].
#[derive(Debug, PartialEq, Eq)]
pub struct ClipEvent {
    marks: Marks,
    bytes: Range<u32>,
    /// The message, which also has the group that it is for.
    pub message: ClipMessage,
}

impl ClipEvent {
    /// Makes an event. `bytes` is its place in a file; use an empty range if it comes from none. `None` if the tick is above
    /// [`Tick::MAX`].
    #[must_use]
    pub fn new(tick: Tick, bytes: Range<u32>, level: Level, message: ClipMessage) -> Option<Self> {
        Some(Self {
            marks: Marks::new(tick, level)?,
            bytes,
            message,
        })
    }

    /// When it happens, in ticks from the beginning of the file.
    #[must_use]
    pub const fn tick(&self) -> Tick {
        self.marks.tick()
    }

    /// Its bytes in the file, including the clockstamps before it. Empty if it was not read from a file.
    ///
    /// If other packets come between the parts of a long message, this range ends at the first of them. The further parts are then
    /// in the report of the reader, as [`StretchKind::Parts`](crate::report::StretchKind::Parts).
    #[must_use]
    pub fn bytes(&self) -> Range<u32> {
        self.bytes.start..self.bytes.end
    }

    /// How far its content can be trusted. Its time is judged separately: see [`Tick::certain`].
    #[must_use]
    pub const fn level(&self) -> Level {
        self.marks.level()
    }

    /// Sets the level to `level`, unless it is already worse.
    pub fn worsen(&mut self, level: Level) {
        self.marks.worsen(level);
    }

    /// Marks its time as not certain.
    pub const fn doubt_time(&mut self) {
        self.marks.doubt_time();
    }

    /// Whether the other event has the same tick and the same message. Places in the file and levels are ignored.
    #[must_use]
    pub fn same_content(&self, other: &Self) -> bool {
        self.tick().at == other.tick().at && self.message == other.message
    }

    /// A copy, with place and level.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(Self {
            marks: self.marks,
            bytes: self.bytes(),
            message: self.message.try_clone()?,
        })
    }

    /// Gives it another time and level. A time above [`Tick::MAX`] changes nothing.
    pub(super) const fn set_marks(&mut self, tick: Tick, level: Level) {
        if let Some(marks) = Marks::new(tick, level) {
            self.marks = marks;
        }
    }

    /// Adds a further packet of the message. If it comes directly after the others, `bytes` grows.
    pub(super) fn add_part(
        &mut self,
        limit: &Limit,
        packet: Packet,
        bytes: Range<u32>,
    ) -> Result<bool, OutOfMemory> {
        self.message.add(limit, packet)?;
        let follows = self.bytes.end == bytes.start;
        if follows {
            self.bytes.end = bytes.end;
        }
        Ok(follows)
    }
}

/// A message of a clip: one packet, or all packets of a long message such as a text, exactly as they came.
#[derive(Debug, PartialEq, Eq)]
pub struct ClipMessage(Packets);

#[derive(Debug, PartialEq, Eq)]
enum Packets {
    One(Packet),
    /// At least two.
    Several(Vec<Packet>),
}

impl ClipMessage {
    /// What a reader found, whether it is valid or not.
    pub(super) const fn read(packet: Packet) -> Self {
        Self(Packets::One(packet))
    }

    pub(super) fn add(&mut self, limit: &Limit, packet: Packet) -> Result<(), OutOfMemory> {
        match &mut self.0 {
            Packets::One(first) => {
                let mut several = Vec::new();
                limit.reserve_exact(&mut several, 2)?;
                mem::extend(&mut several, &[*first, packet])?;
                self.0 = Packets::Several(several);
                Ok(())
            }
            Packets::Several(several) => limit.push(several, packet),
        }
    }

    /// Its packets, at least one.
    #[must_use]
    pub fn packets(&self) -> &[Packet] {
        match &self.0 {
            Packets::One(packet) => core::slice::from_ref(packet),
            Packets::Several(packets) => packets,
        }
    }

    /// Its first packet.
    #[must_use]
    pub fn first(&self) -> Packet {
        // There always is one.
        self.packets()
            .first()
            .copied()
            .unwrap_or(Utility::Noop.packet())
    }

    /// The values of its first packet. If it has only one, that is the whole message. For long messages see [`Self::data`].
    #[must_use]
    pub fn message(&self) -> PacketMessage {
        self.first().message()
    }

    /// The group that it is for. `None` for types of messages that have none.
    #[must_use]
    pub fn group(&self) -> Option<Group> {
        self.first().group()
    }

    /// Whether all its parts are there.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        parts::shape(&self.message(), self.packets()) == Shape::Whole
    }

    /// Whether bits are set in it that must be 0. `first` is what its first packet says.
    pub(crate) fn has_reserved_bits(&self, first: &PacketMessage) -> bool {
        first.lacks_bits_of(self.first())
            || self
                .packets()
                .iter()
                .skip(1)
                .any(|packet| packet.reserved_bits() != [0; 4])
    }

    /// What kind of text it is, for example a lyric or a name of the clip. `None` if it is no text.
    #[must_use]
    pub fn text_kind(&self) -> Option<FlexText> {
        match self.message() {
            PacketMessage::Flex(Flex {
                kind: FlexKind::Text { text, .. },
                ..
            }) => Some(text),
            _ => None,
        }
    }

    /// The bytes of a long message, joined from all its packets. `None` for every message of another kind.
    ///
    /// | Message | Its bytes |
    /// |---|---|
    /// | System Exclusive (7 bits) | from the manufacturer number on, as [`Universal::read`] takes them |
    /// | System Exclusive 8 | from the two bytes of [`Manufacturer16`](crate::message::packet::Manufacturer16) on |
    /// | Mixed Data Set | the data without the headers |
    /// | text or name | UTF-8 by the standard, which is not checked here |
    ///
    /// [`Universal::read`]: crate::message::universal::Universal::read
    pub fn data(&self) -> Result<Option<Vec<u8>>, OutOfMemory> {
        self.data_within(&Limit::new(None))
    }

    /// The same for a reader whose memory is limited.
    pub(super) fn data_within(&self, limit: &Limit) -> Result<Option<Vec<u8>>, OutOfMemory> {
        if parts::slot(&self.message()).is_none() {
            return Ok(None);
        }
        let mut data = Vec::new();
        // How many bytes of a chunk still count; each packet counts 16, its first two included.
        let mut valid = 0_u16;
        for packet in self.packets() {
            match packet.message() {
                PacketMessage::MixedHeader(header) => valid = header.valid.saturating_sub(16),
                PacketMessage::MixedPayload(payload) => {
                    let used = usize::from(valid.min(16)).saturating_sub(2);
                    limit.extend(&mut data, payload.bytes.get(..used).unwrap_or(&[]))?;
                    valid = valid.saturating_sub(16);
                }
                message => limit.extend(&mut data, part_of_data(&message).as_slice())?,
            }
        }
        Ok(Some(data))
    }

    /// The first bytes of [`Self::data`] of a System Exclusive message, 0 where there are none.
    pub(super) fn first_data(&self) -> [u8; 5] {
        let mut first = [0; 5];
        let mut places = first.iter_mut();
        for packet in self.packets() {
            for byte in part_of_data(&packet.message()).as_slice() {
                let Some(place) = places.next() else {
                    return first;
                };
                *place = *byte;
            }
        }
        first
    }

    /// A copy.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(Self(match &self.0 {
            Packets::One(packet) => Packets::One(*packet),
            Packets::Several(packets) => Packets::Several(mem::copy(packets)?),
        }))
    }
}

impl AsRef<[Packet]> for ClipMessage {
    fn as_ref(&self) -> &[Packet] {
        self.packets()
    }
}

/// The data in one packet of a long message, except for a Mixed Data Set.
pub(crate) fn part_of_data(message: &PacketMessage) -> Bytes<14> {
    let bytes = match message {
        PacketMessage::SysEx7(part) => Bytes::new(part.bytes()),
        PacketMessage::SysEx8(part) => match &part.part {
            SysEx8Part::Data(_, bytes) => Bytes::new(bytes.as_slice()),
            SysEx8Part::BrokenOff => None,
        },
        PacketMessage::Flex(Flex {
            kind: FlexKind::Text { bytes, .. },
            ..
        }) => Bytes::new(bytes.as_slice()),
        PacketMessage::Stream(
            Stream::EndpointName { bytes, .. } | Stream::ProductInstanceId { bytes, .. },
        ) => Some(*bytes),
        PacketMessage::Stream(Stream::BlockName { bytes, .. }) => Bytes::new(bytes.as_slice()),
        _ => None,
    };
    // None of them has more than 14.
    bytes.unwrap_or(Bytes::EMPTY)
}

/// The index of the first two that differ, or the end of the shorter list. `None` if there is no difference.
fn first_difference(one: &[ClipEvent], other: &[ClipEvent]) -> Option<usize> {
    for (at, event) in one.iter().numbered() {
        if !other.get(at).is_some_and(|other| event.same_content(other)) {
            return Some(at);
        }
    }
    (one.len() < other.len()).then_some(one.len())
}

fn copy_events(events: &[ClipEvent]) -> Result<Vec<ClipEvent>, OutOfMemory> {
    let mut copies = Vec::new();
    mem::reserve_exact(&mut copies, events.len())?;
    for event in events {
        mem::push(&mut copies, event.try_clone()?)?;
    }
    Ok(copies)
}

impl Clip {
    /// The name of the clip as bytes, which are UTF-8 by the standard. `None` if it has none; the first if it has several.
    pub fn clip_name(&self) -> Result<Option<Vec<u8>>, OutOfMemory> {
        self.first_text(FlexText::ClipName)
    }

    /// The name of the composition, in the same form. `None` if it is not stated.
    pub fn composition_name(&self) -> Result<Option<Vec<u8>>, OutOfMemory> {
        self.first_text(FlexText::CompositionName)
    }

    /// The name of the project, in the same form. `None` if it is not stated.
    pub fn project_name(&self) -> Result<Option<Vec<u8>>, OutOfMemory> {
        self.first_text(FlexText::ProjectName)
    }

    /// The bytes of the first text of this kind. `None` if there is none. Texts after End of Clip are ignored.
    pub fn first_text(&self, kind: FlexText) -> Result<Option<Vec<u8>>, OutOfMemory> {
        let first = self
            .before
            .iter()
            .chain(&self.after)
            .find(|event| event.message.text_kind() == Some(kind));
        first.map_or(Ok(None), |event| event.message.data())
    }

    /// A copy, with all places and levels.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(Self {
            ticks_per_quarter: self.ticks_per_quarter,
            profiles: copy_events(&self.profiles)?,
            before: copy_events(&self.before)?,
            start: self.start,
            after: copy_events(&self.after)?,
            end: self.end,
            after_end: copy_events(&self.after_end)?,
            timing_certain: self.timing_certain,
        })
    }

    /// Whether the other clip has the same content. Places in the file, levels, and what is certain are ignored. If the clips
    /// differ, the error is the first difference.
    pub fn same_content(&self, other: &Self) -> Result<(), Difference> {
        if self.ticks_per_quarter != other.ticks_per_quarter {
            return Err(Difference::Division);
        }
        let ticks = |tick: Option<Tick>| tick.map(|tick| tick.at);
        let place = if let Some(event) = first_difference(&self.profiles, &other.profiles) {
            ClipPlace::Profile(event)
        } else if let Some(event) = first_difference(&self.before, &other.before) {
            ClipPlace::Before(event)
        } else if ticks(self.start) != ticks(other.start) {
            ClipPlace::Start
        } else if let Some(event) = first_difference(&self.after, &other.after) {
            ClipPlace::After(event)
        } else if ticks(self.end) != ticks(other.end) {
            ClipPlace::End
        } else if let Some(event) = first_difference(&self.after_end, &other.after_end) {
            ClipPlace::AfterEnd(event)
        } else {
            return Ok(());
        };
        Err(Difference::Clip(place))
    }

    /// The event at a place. `None` if there is none, and for Start and End of Clip, which are no events.
    #[must_use]
    pub fn event(&self, place: ClipPlace) -> Option<&ClipEvent> {
        match place {
            ClipPlace::Profile(event) => self.profiles.get(event),
            ClipPlace::Before(event) => self.before.get(event),
            ClipPlace::After(event) => self.after.get(event),
            ClipPlace::AfterEnd(event) => self.after_end.get(event),
            ClipPlace::Start | ClipPlace::End => None,
        }
    }
}
