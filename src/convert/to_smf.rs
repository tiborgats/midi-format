//! From a clip to a Standard MIDI File.

use alloc::vec::Vec;
use core::num::{NonZeroU16, NonZeroU32, NonZeroU64};

use super::{lyrics, needed, possible, refused, refused_for, tonic};
use crate::{
    clip::{Beat, Clip, ClipEvent, ClipPlace, Grid, common_divisor},
    mem::{self, OutOfMemory},
    message::packet::{
        Address, Denominator, Flex, FlexKeySignature, FlexKind, FlexText, FlexTimeSignature,
        Metronome, Packet, PacketMessage, Voice2, Voice2Kind,
    },
    music::time::{begins_bar, bridge_meter, other_beats},
    numbered::Numbering,
    smf::{
        Division, Format, KeySignature, Meta, Smf, Tempo, TextKind, TimeSignature, What,
        build::divide_rounded,
        meta::is_possible,
        write::{At, Change, ChangeKind, LeftOut, Refusal, Why, WriteError},
    },
    text::{LyricPart, ValuePart, as_events, in_utf8},
    translate::{AsMidi1, Loss, ToMidi1},
    value::{Channel, Group},
};

/// Options for [`Clip::to_smf`]. The default sets none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ToSmf {
    /// Keeps 14 bits of each velocity instead of 7: a controller 88 with the low seven is written before each note. Only some
    /// receivers know it.
    pub fine_velocity: bool,
}

impl ToSmf {
    /// Default conversion options (`fine_velocity: false`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            fine_velocity: false,
        }
    }

    /// Returns a copy with [`Self::fine_velocity`] set to `fine_velocity`.
    #[must_use]
    pub const fn with_fine_velocity(self, fine_velocity: bool) -> Self {
        Self { fine_velocity }
    }
}

impl Clip {
    /// Makes a `.mid` of format 1 that plays the same, and a list of what it says differently: see [`convert`](crate::convert).
    ///
    /// - **Tracks:** The first has the tempos, the time signatures, the name of the clip and ASCII copyrights (non-ASCII clip
    ///   copyrights are listed as [`ChangeKind::NotCarried`] because SMF copyrights are ASCII-only). After it comes one track for
    ///   each group that has events, on the port with the number of the group.
    /// - **Ticks** stay as they are, unless a quarter note has more than 32,767 of them, the most that a `.mid` can state. All are
    ///   then divided by the smallest number that leaves them exact. If there is none, the clip is refused ([`Why::TimeNotExact`]).
    /// - **Tempo and time signature:** A `.mid` has one of each for all groups. Those of the lowest group number that states one
    ///   are taken; where another group differs, [`ChangeKind::OtherInGroup`] is listed. Tempos that round to 0 µs (under 0.5 µs)
    ///   or above 16,777,215 µs (at least 16.7772155 s) per quarter note cannot be represented in `.mid` and are refused
    ///   ([`Why::Impossible`]); tempos that are not a whole number of microseconds are rounded ([`ChangeKind::Rounded`]).
    /// - **Metronome:** A `.mid` can state its click only in a time signature, which begins a bar. So a Set Metronome message
    ///   inside a bar (or before any time signature) is left out ([`ChangeKind::NotCarried`]), and its click applies from the next
    ///   time signature on. If the clip states no click, there is one on each quarter note, in 6/8 too ([`ChangeKind::ClickAdded`]).
    /// - **Bars** are counted from tick 0. If the first bar of the clip begins later and inside one of these, the time signature is
    ///   written again at that point. The one before it gets another number of beats, so that it makes a single bar up to there if
    ///   possible ([`ChangeKind::StateWritten`] at [`ClipPlace::Start`]). Likewise, if a time signature in the clip has the same
    ///   numbers as the preceding one (whether default or explicit) and falls mid-bar, the final incomplete bar before it gets
    ///   another number of beats so a bar begins there ([`ChangeKind::StateWritten`] at [`At::File`]).
    ///
    /// The result can be written at once. Only if two events of a track are more than 268,435,455 ticks (`0FFFFFFF`) apart, set
    /// [`WriteOptions::bridge_gaps`](crate::smf::write::WriteOptions::bridge_gaps).
    pub fn to_smf(&self, options: &ToSmf) -> Result<(Smf, Vec<Change>), WriteError> {
        let refusals = self.undecided()?;
        if !refusals.is_empty() {
            return refused(refusals);
        }
        // Two steps, so that what the first needs is gone from the stack in the second.
        let made = self.tracks(options)?;
        made.build()
    }

    /// The events of all tracks of the file.
    fn tracks(&self, options: &ToSmf) -> Result<Tracks, WriteError> {
        // That there is one was looked at before.
        let Some(quarter) = self.ticks_per_quarter else {
            return refused_for(At::File, Why::DivisionUnknown);
        };
        let start = self.start.map_or_else(
            || self.before.last().map_or(0, |last| last.tick().at),
            |start| start.at,
        );
        let last = self.placed().last().map_or(0, |(_, event)| event.tick().at);
        let end = self.end.map_or(last.max(start), |end| end.at);
        let by = match self.divisor(quarter, start, end) {
            Ok(by) => by,
            Err(at) => return refused_for(at, Why::TimeNotExact),
        };

        let mut making = Making {
            translator: if options.fine_velocity {
                ToMidi1::with_fine_velocity()
            } else {
                ToMidi1::new()
            },
            results: Vec::new(),
            first: Vec::new(),
            groups: Vec::new(),
            start,
            tempo: Shared::new()?,
            meter: Shared::new()?,
            click: Shared::new()?,
            tempo_from: None,
            meter_from: None,
            grid: Grid::new(quarter, start),
            cut: [false; 16],
            is_named: false,
            changes: Vec::new(),
            refusals: Vec::new(),
        };
        for _ in 0..16 {
            mem::push(&mut making.groups, InGroup::default())?;
        }
        making.find_first_groups(self);
        making.list_rest(self)?;
        let mut now = 0;
        for (place, event) in self.placed() {
            if event.tick().at != now {
                making.settle(now, quarter)?;
                now = event.tick().at;
            }
            making.event(At::Clip(place), now, event)?;
        }
        making.settle(now, quarter)?;
        making.state_start()?;
        // Scale to the target division before bar bridging so any bridge tick lands in the final grid.
        // A number that was divided stays above 0.
        let quarter = NonZeroU16::new(quarter.get() / by_16_bits(by)).unwrap_or(quarter);
        if by.get() > 1 {
            making.scale(by);
        }
        making.begin_bars(quarter)?;
        making.begin_meters(quarter)?;
        let Making {
            first,
            groups,
            changes,
            refusals,
            ..
        } = making;
        if !refusals.is_empty() {
            return refused(refusals);
        }
        Ok(Tracks {
            quarter,
            end: end / by,
            first,
            groups,
            changes,
        })
    }

    /// The events before and after Start of Clip, with their places.
    fn placed(&self) -> impl Iterator<Item = (ClipPlace, &ClipEvent)> {
        let before = self
            .before
            .iter()
            .numbered()
            .map(|(event, content)| (ClipPlace::Before(event), content));
        before.chain(
            self.after
                .iter()
                .numbered()
                .map(|(event, content)| (ClipPlace::After(event), content)),
        )
    }

    /// The smallest number by which the ticks in a quarter note must be divided to fit into the file. If a time would not be exact
    /// then, the error is the first such place.
    fn divisor(&self, quarter: NonZeroU16, start: u64, end: u64) -> Result<NonZeroU64, At> {
        if quarter.get() <= 0x7FFF {
            return Ok(NonZeroU64::MIN);
        }
        let mut common = NonZeroU64::from(quarter);
        let times = self
            .placed()
            .map(|(place, event)| (At::Clip(place), event.tick().at));
        for (at, tick) in times.chain([
            (At::Clip(ClipPlace::Start), start),
            (At::Clip(ClipPlace::End), end),
        ]) {
            if let Some(tick) = NonZeroU64::new(tick) {
                common = common_divisor(common, tick);
            }
            if common == NonZeroU64::MIN {
                return Err(at);
            }
        }
        // Half of 16 bits is small enough, so each number above 1 will do. `common` has 16 bits, and is one of them.
        // Ends: `common` divides itself, and is at most 65,535.
        (2..=common.get())
            .filter_map(NonZeroU64::new)
            .find(|by| common.get() % *by == 0)
            .ok_or(At::File)
    }
}

/// A divisor of a number of 16 bits.
fn by_16_bits(by: NonZeroU64) -> NonZeroU16 {
    NonZeroU16::try_from(by).unwrap_or(NonZeroU16::MIN)
}

/// An event for a track, and where it came from.
struct Made {
    tick: u64,
    at: At,
    what: What,
}

/// The track of a group.
#[derive(Default)]
struct InGroup {
    events: Vec<Made>,
    /// The channel prefix that applies at the present point of the track.
    prefix: Option<Channel>,
}

/// Something that a clip states for each group, but a Standard MIDI File only once. One entry for each group.
struct Shared<T>(Vec<Stated<T>>);

#[derive(Copy)]
struct Stated<T> {
    now: Option<T>,
    /// Where it was stated, if that was at this tick.
    at: Option<At>,
}

impl<T: Copy> Clone for Stated<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Stated<T> {
    const NOTHING: Self = Self {
        now: None,
        at: None,
    };
}

impl<T: Copy + PartialEq> Shared<T> {
    fn new() -> Result<Self, OutOfMemory> {
        let mut groups = Vec::new();
        mem::reserve_exact(&mut groups, 16)?;
        for _ in 0..16 {
            mem::push(&mut groups, Stated::NOTHING)?;
        }
        Ok(Self(groups))
    }

    /// States something for a group. Gives the place of what it replaces at the same tick.
    fn set(&mut self, group: Group, value: T, at: At) -> Option<At> {
        self.0.get_mut(usize::from(group.get())).and_then(|stated| {
            core::mem::replace(
                stated,
                Stated {
                    now: Some(value),
                    at: Some(at),
                },
            )
            .at
        })
    }

    fn of(&self, group: Group) -> Stated<T> {
        self.0
            .get(usize::from(group.get()))
            .copied()
            .unwrap_or(Stated::NOTHING)
    }

    /// Lists each group that has another value than `first` from this tick on, and ends the tick.
    fn end_tick(&mut self, first: Group, changes: &mut Vec<Change>) -> Result<(), OutOfMemory> {
        let ours = self.of(first);
        for (group, stated) in (0..16).map(Group::low_bits).zip(&mut self.0) {
            if let Some(at) = stated
                .at
                .or(ours.at)
                .filter(|_| stated.now.is_some() && stated.now != ours.now)
            {
                mem::push(
                    changes,
                    Change {
                        at,
                        kind: ChangeKind::OtherInGroup(group),
                    },
                )?;
            }
            stated.at = None;
        }
        Ok(())
    }
}

/// What the file is to have.
struct Tracks {
    quarter: NonZeroU16,
    end: u64,
    /// The first track.
    first: Vec<Made>,
    /// The others, one for each group.
    groups: Vec<InGroup>,
    changes: Vec<Change>,
}

/// One pass over the events of the clip.
struct Making {
    translator: ToMidi1,
    results: Vec<AsMidi1>,
    /// The first track.
    first: Vec<Made>,
    /// The others, one for each group.
    groups: Vec<InGroup>,
    /// Where the first bar begins.
    start: u64,
    tempo: Shared<NonZeroU32>,
    meter: Shared<FlexTimeSignature>,
    click: Shared<Metronome>,
    /// The groups whose tempo and whose time signature apply to all.
    tempo_from: Option<Group>,
    meter_from: Option<Group>,
    /// The bars by the time signatures that were written.
    grid: Grid,
    /// For which kinds of messages it is already listed that values were cut.
    cut: [bool; 16],
    /// Whether the file has its name.
    is_named: bool,
    changes: Vec<Change>,
    refusals: Vec<Refusal>,
}

impl Making {
    fn change(&mut self, at: At, kind: ChangeKind) -> Result<(), OutOfMemory> {
        mem::push(&mut self.changes, Change { at, kind })
    }

    fn find_first_groups(&mut self, clip: &Clip) {
        for (_, event) in clip.placed() {
            let PacketMessage::Flex(Flex { group, kind, .. }) = event.message.message() else {
                continue;
            };
            let from = match kind {
                FlexKind::Tempo(_) => &mut self.tempo_from,
                FlexKind::TimeSignature(_) => &mut self.meter_from,
                _ => continue,
            };
            *from = Some(from.map_or(group, |from| from.min(group)));
        }
    }

    /// Lists what is not part of the music.
    fn list_rest(&mut self, clip: &Clip) -> Result<(), OutOfMemory> {
        for (event, _) in clip.profiles.iter().numbered() {
            self.change(At::Clip(ClipPlace::Profile(event)), ChangeKind::NotCarried)?;
        }
        if clip.end.is_none() {
            self.change(At::Clip(ClipPlace::End), ChangeKind::EndOfTrackAdded)?;
        }
        for (event, _) in clip.after_end.iter().numbered() {
            self.change(
                At::Clip(ClipPlace::AfterEnd(event)),
                ChangeKind::LeftOut(LeftOut::BehindEndOfTrack),
            )?;
        }
        Ok(())
    }

    fn event(&mut self, at: At, tick: u64, event: &ClipEvent) -> Result<(), OutOfMemory> {
        let message = &event.message;
        let first = message.message();
        if message.has_reserved_bits(&first) {
            self.change(at, ChangeKind::SurplusLeftOut)?;
        }
        match first {
            PacketMessage::Flex(Flex {
                group,
                address,
                kind,
            }) => self.flex(at, tick, group, address, kind, event),
            PacketMessage::SysEx7(part) => {
                if !message.is_whole() {
                    self.change(at, ChangeKind::SysExClosed)?;
                }
                let mut bytes = message.data()?.unwrap_or_default();
                mem::push(&mut bytes, 0xF7)?;
                self.add_for(part.group, Address::Group, tick, at, What::SysEx(bytes))
            }
            kind => self.translate(at, tick, message.first(), &kind),
        }
    }

    /// Adds an event to the track of a group.
    fn add(&mut self, group: Group, tick: u64, at: At, what: What) -> Result<(), OutOfMemory> {
        let Some(track) = self.groups.get_mut(usize::from(group.get())) else {
            return Ok(());
        };
        if track.events.is_empty() && group > Group::MIN {
            mem::push(
                &mut track.events,
                Made {
                    tick: 0,
                    at,
                    what: What::Meta(Meta::Port(group.get())),
                },
            )?;
        }
        if matches!(what, What::Channel(_)) {
            track.prefix = None;
        }
        mem::push(&mut track.events, Made { tick, at, what })
    }

    /// Sets up the channel prefix for a meta event, or lists why its address cannot be carried. Returns `false` if skipped.
    fn prepare_for(
        &mut self,
        group: Group,
        address: Address,
        tick: u64,
        at: At,
    ) -> Result<bool, OutOfMemory> {
        let channel = match address {
            Address::Channel(channel) => Some(channel),
            Address::Group => None,
            Address::Reserved(_) => {
                self.change(at, ChangeKind::NotCarried)?;
                return Ok(false);
            }
        };
        let held = self
            .groups
            .get(usize::from(group.get()))
            .and_then(|track| track.prefix);
        match channel {
            Some(channel) if held != Some(channel) => {
                self.add(group, tick, at, What::Meta(Meta::ChannelPrefix(channel)))?;
                if let Some(track) = self.groups.get_mut(usize::from(group.get())) {
                    track.prefix = Some(channel);
                }
            }
            None if held.is_some() => self.change(at, ChangeKind::BehindPrefix)?,
            _ => {}
        }
        Ok(true)
    }

    /// Adds a meta event for a channel or for the whole group.
    fn add_for(
        &mut self,
        group: Group,
        address: Address,
        tick: u64,
        at: At,
        what: What,
    ) -> Result<(), OutOfMemory> {
        if self.prepare_for(group, address, tick, at)? {
            self.add(group, tick, at, what)?;
        }
        Ok(())
    }

    fn translate(
        &mut self,
        at: At,
        tick: u64,
        packet: Packet,
        message: &PacketMessage,
    ) -> Result<(), OutOfMemory> {
        let mut results = core::mem::take(&mut self.results);
        results.clear();
        let mut told = Ok(());
        self.translator.packet(packet, |result| {
            if let Err(error) = mem::push(&mut results, result) {
                told = Err(error);
            }
        });
        told?;
        let group = packet.group().unwrap_or(Group::MIN);
        for result in &results {
            match *result {
                AsMidi1::Channel(message) => self.add(group, tick, at, What::Channel(message))?,
                AsMidi1::System(message) => self.add(
                    group,
                    tick,
                    at,
                    What::Escape(mem::copy(message.to_bytes().as_slice())?),
                )?,
                AsMidi1::Lost(Loss::Precision) => {
                    let is_new = self
                        .cut
                        .get_mut(kind_number(message))
                        .is_some_and(|cut| !core::mem::replace(cut, true));
                    if is_new {
                        self.change(at, ChangeKind::Translated(Loss::Precision))?;
                    }
                }
                // System Exclusive messages come here as wholes, and reserved bits are listed for all messages.
                AsMidi1::SysEx(_) | AsMidi1::Lost(Loss::ReservedBits) => {}
                AsMidi1::Lost(loss) => self.change(at, ChangeKind::Translated(loss))?,
            }
        }
        self.results = results;
        Ok(())
    }

    fn flex(
        &mut self,
        at: At,
        tick: u64,
        group: Group,
        address: Address,
        kind: FlexKind,
        event: &ClipEvent,
    ) -> Result<(), OutOfMemory> {
        let replaced = match kind {
            FlexKind::Tempo(Some(tempo)) => self.tempo.set(group, tempo, at),
            FlexKind::TimeSignature(meter) => self.meter.set(group, meter, at),
            FlexKind::Metronome(click) if self.meter_from.is_some() => {
                self.click.set(group, click, at)
            }
            FlexKind::KeySignature(key) => {
                return match key_signature(key) {
                    Some(key) => self.add_for(
                        group,
                        address,
                        tick,
                        at,
                        What::Meta(Meta::KeySignature(key)),
                    ),
                    None => self.change(at, ChangeKind::NotCarried),
                };
            }
            FlexKind::Text { text, .. } => return self.text(at, tick, group, address, text, event),
            FlexKind::Tempo(None) | FlexKind::Metronome(_) | FlexKind::Chord(_) => {
                return self.change(at, ChangeKind::NotCarried);
            }
        };
        match replaced {
            Some(at) => self.change(at, ChangeKind::LeftOut(LeftOut::Overridden)),
            None => Ok(()),
        }
    }

    fn text(
        &mut self,
        at: At,
        tick: u64,
        group: Group,
        address: Address,
        kind: FlexText,
        event: &ClipEvent,
    ) -> Result<(), OutOfMemory> {
        let data = event.message.data()?.unwrap_or_default();
        // That it is UTF-8 was looked at before.
        let Ok(whole) = core::str::from_utf8(&data) else {
            return self.change(at, ChangeKind::NotCarried);
        };
        // A byte order mark says nothing of the text.
        let text = whole.trim_start_matches('\u{FEFF}');
        let carried = match kind {
            FlexText::UnknownMetadata
            | FlexText::Lyrics
            | FlexText::Ruby
            | FlexText::CompositionName
            | FlexText::Composer
            | FlexText::Lyricist
            | FlexText::PrimaryPerformer => true,
            FlexText::ClipName => !self.is_named,
            // A copyright is ASCII in a `.mid`.
            FlexText::Copyright => text.is_ascii(),
            FlexText::ProjectName
            | FlexText::Arranger
            | FlexText::Publisher
            | FlexText::AccompanyingPerformer
            | FlexText::RecordingDate
            | FlexText::RecordingLocation
            | FlexText::PianoDescription
            | FlexText::UnknownPerformance
            | FlexText::LyricsLanguage
            | FlexText::RubyLanguage => false,
        };
        if !carried {
            return self.change(at, ChangeKind::NotCarried);
        }
        if !event.message.is_whole() {
            self.change(at, ChangeKind::SysExClosed)?;
        }
        if text.len() < whole.len() {
            self.change(at, ChangeKind::SurplusLeftOut)?;
        }
        let field = match kind {
            FlexText::UnknownMetadata => {
                return self.add_for(
                    group,
                    address,
                    tick,
                    at,
                    What::Text(TextKind::Text, in_utf8(text)?),
                );
            }
            FlexText::ClipName => {
                self.is_named = true;
                return self.add_first(tick, at, What::Text(TextKind::Name, in_utf8(text)?));
            }
            FlexText::Copyright => {
                return self.add_first(tick, at, What::Text(TextKind::Copyright, in_utf8(text)?));
            }
            FlexText::Lyrics => {
                let parts = lyrics::parts(text)?;
                return self.lyric(at, tick, group, address, &parts);
            }
            FlexText::Ruby => {
                let mut parts = Vec::new();
                mem::push(&mut parts, LyricPart::Ruby(mem::text(text)?))?;
                return self.lyric(at, tick, group, address, &parts);
            }
            FlexText::CompositionName => "Title",
            FlexText::Composer => "Composer",
            FlexText::Lyricist => "Lyrics",
            FlexText::PrimaryPerformer => "Artist",
            _ => return Ok(()),
        };
        // RP-026 has a mark for these facts of the song.
        let mut value = Vec::new();
        if !text.is_empty() {
            mem::push(&mut value, ValuePart::Text(mem::text(text)?))?;
        }
        let mut parts = Vec::new();
        mem::push(
            &mut parts,
            LyricPart::Song {
                field: mem::text(field)?,
                value,
            },
        )?;
        self.lyric(at, tick, group, address, &parts)
    }

    fn lyric(
        &mut self,
        at: At,
        tick: u64,
        group: Group,
        address: Address,
        parts: &[LyricPart],
    ) -> Result<(), OutOfMemory> {
        let Some(events) = possible(as_events(parts).map_err(Into::into))? else {
            return self.change(at, ChangeKind::NotCarried);
        };
        if events.is_empty() || !self.prepare_for(group, address, tick, at)? {
            return Ok(());
        }
        for text in events {
            self.add(group, tick, at, What::NewLyric(text))?;
        }
        Ok(())
    }

    /// Adds what must be at the start of the first track.
    fn add_first(&mut self, tick: u64, at: At, what: What) -> Result<(), OutOfMemory> {
        if tick > 0 {
            self.change(at, ChangeKind::Moved { track: 0, tick: 0 })?;
        }
        mem::push(&mut self.first, Made { tick: 0, at, what })
    }

    /// The last time signature written to the first track so far, with its tick.
    fn last_meter(&self) -> Option<(u64, TimeSignature)> {
        self.first.iter().rev().find_map(|made| match made.what {
            What::Meta(Meta::TimeSignature(meter)) => Some((made.tick, meter)),
            _ => None,
        })
    }

    /// Writes the tempo and the time signature that were stated at this tick, now that all of its events are known.
    fn settle(&mut self, tick: u64, quarter: NonZeroU16) -> Result<(), OutOfMemory> {
        if let Some(from) = self.tempo_from {
            if let Stated {
                now: Some(tempo),
                at: Some(at),
            } = self.tempo.of(from)
            {
                self.write_tempo(at, tick, tempo)?;
            }
            self.tempo.end_tick(from, &mut self.changes)?;
        }
        let Some(from) = self.meter_from else {
            return Ok(());
        };
        let (meter, click) = (self.meter.of(from), self.click.of(from));
        if let Some(at) = meter.at.or(click.at) {
            // A meter begins a bar, also one that is written for the click alone.
            let is_place = |now| {
                if meter.at.is_some() {
                    return true;
                }
                if tick < self.start {
                    return self.last_meter().is_some_and(|(since, last)| {
                        begins_bar(Division::Quarter(quarter), last, since, tick)
                    });
                }
                self.grid.last_place(Beat::Meter(from, now), tick) == tick
            };
            let is_written = match meter.now {
                Some(now) if is_place(now) => self.write_meter(at, tick, from, now, click)?,
                _ => false,
            };
            if !is_written {
                for at in [meter.at, click.at].into_iter().flatten() {
                    self.change(at, ChangeKind::NotCarried)?;
                }
            }
        }
        self.meter.end_tick(from, &mut self.changes)?;
        self.click.end_tick(from, &mut self.changes)
    }

    fn write_tempo(&mut self, at: At, tick: u64, tempo: NonZeroU32) -> Result<(), OutOfMemory> {
        // 100 units of 10 ns are a microsecond.
        let rounded = divide_rounded(u128::from(tempo.get()), NonZeroU32::MIN.saturating_add(99));
        let tempo = rounded.and_then(|(micros, rounding)| {
            Some((Tempo::new(u32::try_from(micros).ok()?)?, rounding))
        });
        let Some((tempo, rounding)) = tempo else {
            return mem::push(
                &mut self.refusals,
                Refusal {
                    at,
                    why: Why::Impossible,
                },
            );
        };
        if rounding.above != 0 {
            self.change(at, ChangeKind::Rounded(rounding))?;
        }
        mem::push(
            &mut self.first,
            Made {
                tick,
                at,
                what: What::Meta(Meta::Tempo(tempo)),
            },
        )
    }

    /// Writes a time signature with its click. `false`, and nothing done, if the file cannot hold it.
    fn write_meter(
        &mut self,
        at: At,
        tick: u64,
        from: Group,
        meter: FlexTimeSignature,
        click: Stated<Metronome>,
    ) -> Result<bool, OutOfMemory> {
        let (Some(numerator), Denominator::Power(power)) = (meter.numerator, meter.denominator)
        else {
            return Ok(false);
        };
        let now = |clocks_in_click| {
            let (numerator, denominator_power) = (numerator.get(), power.get());
            Meta::TimeSignature(TimeSignature {
                numerator,
                denominator_power,
                clocks_in_click,
                thirty_seconds: meter.thirty_seconds,
            })
        };
        if !is_possible(now(24)) {
            return Ok(false);
        }
        let clocks_in_click = match click.now {
            Some(now) => {
                if let Some(at) = click.at.filter(|_| {
                    now.accents != [numerator.get(), 0, 0] || now.subdivisions != [0; 2]
                }) {
                    self.change(at, ChangeKind::ClickOnly)?;
                }
                now.clocks_in_click
            }
            None => {
                self.change(at, ChangeKind::ClickAdded)?;
                24
            }
        };
        mem::push(
            &mut self.first,
            Made {
                tick,
                at,
                what: What::Meta(now(clocks_in_click)),
            },
        )?;
        // The bars of the clip are counted from its start.
        self.grid.set(from, meter, tick.max(self.start));
        Ok(true)
    }

    /// Writes 120 quarter notes a minute and 4/4 if the clip states nothing at its start. A clip then leaves them open, but a
    /// Standard MIDI File does not.
    fn state_start(&mut self) -> Result<(), OutOfMemory> {
        let states = |wanted: fn(&What) -> bool| {
            self.first
                .iter()
                .any(|made| made.tick == 0 && wanted(&made.what))
        };
        let has_tempo = states(|what| matches!(what, What::Meta(Meta::Tempo(_))));
        let has_meter = states(|what| matches!(what, What::Meta(Meta::TimeSignature(_))));
        let meter = TimeSignature {
            numerator: 4,
            denominator_power: 2,
            clocks_in_click: 24,
            thirty_seconds: 8,
        };
        for (is_there, meta) in [
            (has_tempo, Meta::Tempo(Tempo::DEFAULT)),
            (has_meter, Meta::TimeSignature(meter)),
        ] {
            if !is_there {
                self.change(At::File, ChangeKind::StateWritten)?;
                mem::push(
                    &mut self.first,
                    Made {
                        tick: 0,
                        at: At::File,
                        what: What::Meta(meta),
                    },
                )?;
            }
        }
        Ok(())
    }

    /// Divides all collected ticks by `by`.
    fn scale(&mut self, by: NonZeroU64) {
        self.start /= by;
        for made in &mut self.first {
            made.tick /= by;
        }
        for group in &mut self.groups {
            for made in &mut group.events {
                made.tick /= by;
            }
        }
    }

    /// All time signatures in the first track, sorted by tick. No two share a tick: `settle` runs once per tick, `state_start`
    /// fills tick 0 only if empty, and `begin_bars` fills `start` only if empty.
    fn meters(&self) -> Result<Vec<(u64, usize, TimeSignature)>, OutOfMemory> {
        let mut meters = Vec::new();
        for (index, made) in self.first.iter().numbered() {
            if let What::Meta(Meta::TimeSignature(meter)) = made.what {
                mem::push(&mut meters, (made.tick, index, meter))?;
            }
        }
        mem::sort_by_key(&mut meters, |&(tick, _, _)| tick)?;
        Ok(meters)
    }

    /// Lets a bar begin where the first bar of the clip does, if none of the bars counted from tick 0 begins there.
    fn begin_bars(&mut self, quarter: NonZeroU16) -> Result<(), OutOfMemory> {
        let meters = self.meters()?;
        let at = meters.partition_point(|&(tick, _, _)| tick < self.start);
        // One stands at tick 0, so there is none only if the clip starts there too.
        let Some(&(tick, index, again)) = at.checked_sub(1).and_then(|before| meters.get(before))
        else {
            return Ok(());
        };
        let at_start = meters
            .get(at)
            .filter(|&&(tick, _, _)| tick == self.start)
            .map(|&(_, _, meter)| meter);
        let prev_before = at
            .checked_sub(2)
            .and_then(|prev| meters.get(prev))
            .map(|&(_, _, meter)| meter);
        let TimeSignature {
            numerator,
            denominator_power,
            ..
        } = again;
        // A meter with other numbers begins a bar wherever it stands (F17).
        if at_start.is_some_and(|here| {
            (here.numerator, here.denominator_power) != (numerator, denominator_power)
        }) {
            return Ok(());
        }
        if begins_bar(Division::Quarter(quarter), again, tick, self.start) {
            return Ok(());
        }
        let avoid = prev_before
            .filter(|prev| prev.denominator_power == denominator_power)
            .map(|prev| prev.numerator);
        // `tick < self.start` by construction of `at`.
        let beats = other_beats(self.start.saturating_sub(tick), again, quarter, avoid);
        if let Some(Made {
            what: What::Meta(Meta::TimeSignature(before)),
            ..
        }) = self.first.get_mut(index)
        {
            before.numerator = beats;
        }
        let at = At::Clip(ClipPlace::Start);
        if at_start.is_none() {
            mem::push(
                &mut self.first,
                Made {
                    tick: self.start,
                    at,
                    what: What::Meta(Meta::TimeSignature(again)),
                },
            )?;
        }
        self.change(at, ChangeKind::StateWritten)
    }

    /// Ensures every time signature in track 0 begins a bar: if a time signature has the same numerator and denominator as the
    /// preceding one (whether defaulted or explicit) and falls mid-bar, adjusts the final incomplete bar before it without
    /// shifting earlier bar lines.
    fn begin_meters(&mut self, quarter: NonZeroU16) -> Result<(), OutOfMemory> {
        let mut prev_before: Option<TimeSignature> = None;
        let mut prev: Option<(u64, usize, TimeSignature)> = None;
        for (tick, index, meter) in self.meters()? {
            if let Some((prev_tick, prev_index, mut prev_meter)) = prev {
                if (prev_meter.numerator, prev_meter.denominator_power)
                    == (meter.numerator, meter.denominator_power)
                {
                    let avoid = prev_before
                        .filter(|before| before.denominator_power == prev_meter.denominator_power)
                        .map(|before| before.numerator);
                    if let Some((bar_start, numerator)) =
                        bridge_meter(quarter, prev_meter, prev_tick, tick, avoid)
                    {
                        if bar_start == prev_tick {
                            let was_synthetic = self.first.get(prev_index).is_some_and(|made| {
                                matches!(made.at, At::File | At::Clip(ClipPlace::Start))
                            });
                            if let Some(Made {
                                what: What::Meta(Meta::TimeSignature(stored)),
                                ..
                            }) = self.first.get_mut(prev_index)
                            {
                                stored.numerator = numerator;
                            }
                            prev_meter.numerator = numerator;
                            if !was_synthetic {
                                self.change(At::File, ChangeKind::StateWritten)?;
                            }
                        } else {
                            let bridge = TimeSignature {
                                numerator,
                                ..prev_meter
                            };
                            mem::push(
                                &mut self.first,
                                Made {
                                    tick: bar_start,
                                    at: At::File,
                                    what: What::Meta(Meta::TimeSignature(bridge)),
                                },
                            )?;
                            self.change(At::File, ChangeKind::StateWritten)?;
                            prev_meter = bridge;
                        }
                    }
                }
                prev_before = Some(prev_meter);
            }
            prev = Some((tick, index, meter));
        }
        Ok(())
    }
}

impl Tracks {
    /// Puts all tracks together.
    fn build(mut self) -> Result<(Smf, Vec<Change>), WriteError> {
        let mut smf = needed(
            Smf::new(Format::Together, Division::Quarter(self.quarter)),
            At::File,
        )?;
        let first = core::mem::take(&mut self.first);
        self.add(&mut smf, first)?;
        for InGroup { events, .. } in core::mem::take(&mut self.groups) {
            if !events.is_empty() {
                self.add(&mut smf, events)?;
            }
        }
        mem::sort_by_key(&mut self.changes, |change| change.at)?;
        Ok((smf, self.changes))
    }

    fn add(&mut self, smf: &mut Smf, events: Vec<Made>) -> Result<(), WriteError> {
        let track = needed(smf.add_track(), At::File)?;
        let mut adding = needed(smf.at_track(track), At::File)?;
        for Made { tick, at, what } in events {
            if possible(adding.event(tick, what))?.is_none() {
                mem::push(
                    &mut self.changes,
                    Change {
                        at,
                        kind: ChangeKind::NotCarried,
                    },
                )?;
            }
        }
        needed(adding.end_at(self.end), At::Clip(ClipPlace::End))?;
        needed(adding.done(), At::File)?;
        Ok(())
    }
}

/// The major or minor key with this tonic. `None` for one of another mode, or one that is not known.
fn key_signature(key: FlexKeySignature) -> Option<KeySignature> {
    let sharps = key.sharps.get()?;
    let is_right = |minor: &bool| tonic(sharps, *minor) == Some(key.tonic);
    [false, true]
        .into_iter()
        .find(is_right)
        .map(|minor| KeySignature { sharps, minor })
}

/// The number of a kind of message in the list of those that were cut.
const fn kind_number(message: &PacketMessage) -> usize {
    match message {
        PacketMessage::Voice2(Voice2 { kind, .. }) => match kind {
            Voice2Kind::NoteOff { .. } => 1,
            Voice2Kind::NoteOn { .. } => 2,
            Voice2Kind::KeyPressure { .. } => 3,
            Voice2Kind::Control { .. } => 4,
            Voice2Kind::ChannelPressure { .. } => 5,
            Voice2Kind::PitchBend { .. } => 6,
            Voice2Kind::RegisteredControl { .. } => 7,
            Voice2Kind::AssignableControl { .. } => 8,
            _ => 0,
        },
        _ => 0,
    }
}
