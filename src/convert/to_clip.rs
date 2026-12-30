//! From a Standard MIDI File to a clip.

use alloc::{string::String, vec::Vec};
use core::num::{NonZeroU8, NonZeroU16, NonZeroU32};

use super::{
    channels::Channels,
    ends::{End, NO_RELEASE, NoteMarks},
    keys::Keys,
    lyrics::join_rubies,
    needed, possible, refused, tonic,
    unused::Unused,
};
use crate::{
    clip::{Beat, Clip, ClipMessage, Grid, build::AddingToClip},
    live::{Message, from_bytes},
    mem::{self, OutOfMemory},
    message::{
        ChannelKind, ChannelMessage,
        packet::{
            Address, Denominator, Flex, FlexKeySignature, FlexKind, FlexText, FlexTimeSignature,
            Metronome, Packet, PacketMessage, Sharps, Voice2, Voice2Kind,
        },
        system::SystemMessage,
    },
    music::{Music, PlacedLyric, PlacedText, TimedEvent, time::in_ten_nanos},
    numbered::Numbering,
    scale::{down_32_to_16, up_7_to_16, up_14_to_32},
    smf::{
        Division, Event, Format, FrameRate, KeySignature, Meta, Smf, TextKind, TimeSignature, What,
        write::{
            At, Change, ChangeKind, EventPlace, LeftOut, NoLetter, Refusal, Why, WriteError,
            is_end, is_sent,
        },
    },
    text::{Encoding, Known, LyricPart, LyricPiece, ValuePart, compose},
    translate::{AsMidi2, Loss, ToMidi2},
    value::{Group, U7, U14},
};

/// Which group of the clip an event of the file goes to.
///
/// A clip has 16 groups with 16 channels each, a `.mid` has ports instead. [`Self::ByPort`] keeps them apart in the same way. With
/// the others you can split or join channels. Each channel of a group has only one program, one volume, one pitch bend and so on,
/// which has these effects:
///
/// - If tracks with the same channel go to several groups, that channel is split. What one track sets no longer reaches the notes
///   of the others ([`ChangeKind::ChannelParted`]). If a note would begin in one group and end in another, the file is refused
///   ([`Why::NoteWithoutEnd`]).
/// - If several ports go to one group, their channels of the same number become one ([`ChangeKind::ChannelJoined`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Groups<'a> {
    /// Port 0 becomes group 0, port 1 group 1, and so on. A track that names no port is on port 0. A port above 15 is refused.
    #[default]
    ByPort,
    /// Port n becomes the group at index n of this list. A port beyond the end of the list is refused.
    Ports(&'a [Group]),
    /// Track n becomes the group at index n of this list, whatever its port. A track beyond the end of the list is refused.
    ///
    /// A system message, for example the one that switches an instrument to General MIDI, is for all channels of its port. So it
    /// goes to the group of its track and to every group that plays something of this port.
    Tracks(&'a [Group]),
}

/// Options for [`Smf::to_clip`]. The default is right for most files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ToClip<'a> {
    /// Which port or track becomes which group.
    pub groups: Groups<'a>,
    /// The number of the track that becomes the clip, from 0, for a file of format 2, whose tracks are independent pieces. Such a
    /// file is refused without it. For every other file it must be `None`.
    pub pattern: Option<usize>,
    /// What happens to a text whose characters are not certain, for example because the file does not state its encoding.
    ///
    /// `None`: the conversion is refused. [`Smf::confirm_encoding`] lets you state the encoding first. `Some`: the text is read in
    /// its most likely encoding and listed as a change. If several fit equally well, the one given here is taken. A text that
    /// cannot be read at all is left out.
    pub prefer: Option<Encoding>,
}

impl<'a> ToClip<'a> {
    /// Default conversion options (`Groups::ByPort`, no pattern selected, guessed texts refused).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            groups: Groups::ByPort,
            pattern: None,
            prefer: None,
        }
    }

    /// Returns a copy with [`Self::groups`] set to `groups`.
    #[must_use]
    pub const fn with_groups(self, groups: Groups<'a>) -> Self {
        Self { groups, ..self }
    }

    /// Returns a copy with [`Self::pattern`] set to `Some(pattern)` (for format 2 files).
    #[must_use]
    pub const fn with_pattern(self, pattern: usize) -> Self {
        Self {
            pattern: Some(pattern),
            ..self
        }
    }

    /// Returns a copy with [`Self::prefer`] set to `Some(prefer)` to accept guessed texts.
    #[must_use]
    pub const fn with_prefer(self, prefer: Encoding) -> Self {
        Self {
            prefer: Some(prefer),
            ..self
        }
    }
}

impl Smf {
    /// Makes a clip that plays the same, and a list of what it says differently: see [`convert`](crate::convert).
    ///
    /// **If the encoding of a text is only guessed, the whole conversion is refused unless you set [`ToClip::prefer`].** A
    /// copyright with a © in Latin-1 is enough for that.
    ///
    /// - **Ticks** stay as they are. The clip begins at tick 0 and ends with the last track.
    /// - **Tempo, time signature, and unprefixed key signatures of the first track** go to every group that plays something.
    /// - **Key signatures of the other tracks (and channel-prefixed ones)** go only to the group of their track. If the tracks of
    ///   one group have different ones, one of them applies to all ([`ChangeKind::KeySignatureForAll`]).
    /// - **A file whose header fixes the length of a tick in seconds** ([`Division::Frames`]) gets a quarter note of one second, or
    ///   of 1.001 seconds at 29.97 frames. Every tick lasts exactly as long as before. Tempos have no effect in such a file and its
    ///   bars are not known, so its tempos and time signatures are left out.
    ///
    /// The result can be written at once, unless the list has [`ChangeKind::OffClock`] or [`ChangeKind::OffBar`]. In that case call
    /// [`Clip::settle_places`] first.
    pub fn to_clip(&self, options: &ToClip<'_>) -> Result<(Clip, Vec<Change>), WriteError> {
        let frame = self.frame(options)?;
        let all = self.music()?;
        let Some(music) = all.get(frame.pattern.unwrap_or(0)) else {
            return refused(Vec::new());
        };
        self.filled(options, frame, music)
    }

    /// What is known before the music is read. Refuses what is not decided.
    fn frame(&self, options: &ToClip<'_>) -> Result<Frame, WriteError> {
        let mut refusals = self.undecided()?;
        let pattern = match (self.format, options.pattern) {
            (Format::Patterns, Some(track)) if track < self.tracks.len() => Some(track),
            (Format::Patterns, _) | (_, Some(_)) => {
                mem::push(
                    &mut refusals,
                    Refusal {
                        at: At::File,
                        why: Why::NoSuchPattern,
                    },
                )?;
                return refused(refusals);
            }
            (_, None) => None,
        };
        let is_ours = |at: At| match at {
            At::Track(track)
            | At::Event(EventPlace { track, .. })
            | At::AfterEnd(EventPlace { track, .. }) => {
                pattern.is_none_or(|pattern| pattern == track)
            }
            _ => true,
        };
        refusals.retain(|refusal| is_ours(refusal.at));
        if !refusals.is_empty() {
            return refused(refusals);
        }

        let Some((quarter, tempo)) = quarter(self.division) else {
            mem::push(
                &mut refusals,
                Refusal {
                    at: At::File,
                    why: Why::DivisionUnknown,
                },
            )?;
            return refused(refusals);
        };
        let mut changes = self.after_end(ChangeKind::LeftOut(LeftOut::BehindEndOfTrack))?;
        changes.retain(|change| is_ours(change.at));
        for (chunk, _) in self.chunks.iter().numbered() {
            mem::push(
                &mut changes,
                Change {
                    at: At::Chunk(chunk),
                    kind: ChangeKind::NotCarried,
                },
            )?;
        }
        for (block, _) in self.riff.iter().flatten().numbered() {
            mem::push(
                &mut changes,
                Change {
                    at: At::RiffBlock(block),
                    kind: ChangeKind::NotCarried,
                },
            )?;
        }
        if !self.header_surplus.is_empty() {
            mem::push(
                &mut changes,
                Change {
                    at: At::File,
                    kind: ChangeKind::SurplusLeftOut,
                },
            )?;
        }
        Ok(Frame {
            pattern,
            quarter,
            tempo,
            changes,
        })
    }

    fn filled(
        &self,
        options: &ToClip<'_>,
        frame: Frame,
        music: &Music<'_>,
    ) -> Result<(Clip, Vec<Change>), WriteError> {
        let Frame {
            pattern,
            quarter,
            tempo,
            changes,
        } = frame;
        let mut clip = Clip::new(quarter);
        let mut tracks = Vec::new();
        for _ in &self.tracks {
            mem::push(&mut tracks, InTrack::default())?;
        }
        let mut translators = Vec::new();
        for group in 0..16 {
            mem::push(&mut translators, ToMidi2::new(Group::low_bits(group)))?;
        }
        let making = Making {
            smf: self,
            options,
            pattern,
            adding: clip.add_after(),
            used: 0,
            translators,
            results: Vec::new(),
            tracks,
            channels: Channels::new(),
            notes: NoteMarks::default(),
            fine_releases: Vec::new(),
            keys: Keys::default(),
            unused: Unused::new(),
            beats: Vec::new(),
            is_named: false,
            changes,
            refusals: Vec::new(),
        };
        let changes = making.make(music, quarter, tempo)?;
        let end = music
            .end()
            .map_or(0, |end| end.at)
            .max(clip.end.map_or(0, |end| end.at));
        needed(clip.set_end(end), At::File)?;
        Ok((clip, changes))
    }
}

/// What is known of the clip before the music is read.
struct Frame {
    pattern: Option<usize>,
    quarter: NonZeroU16,
    /// The tempo that makes a division in frames last as long as before.
    tempo: Option<NonZeroU32>,
    changes: Vec<Change>,
}

/// The ticks in a quarter note of the clip, and for a division in frames the length of that note in units of 10 ns.
fn quarter(division: Division) -> Option<(NonZeroU16, Option<NonZeroU32>)> {
    let (rate, ticks) = match division {
        Division::Quarter(ticks) => return Some((ticks, None)),
        Division::Unknown(_) => return None,
        Division::Frames(rate, ticks) => (rate, ticks),
    };
    let (frames, tempo) = match rate {
        FrameRate::F24 => (24, 100_000_000),
        FrameRate::F25 => (25, 100_000_000),
        FrameRate::F30 => (30, 100_000_000),
        // 30 frames of 1001/30000 of a second.
        FrameRate::F30Drop => (30, 100_100_000),
    };
    // At most 30 times 255.
    let ticks = u16::from(ticks.get())
        .checked_mul(frames)
        .and_then(NonZeroU16::new)?;
    Some((ticks, Some(NonZeroU32::new(tempo)?)))
}

/// What is known of a track at the present point of the pass.
#[derive(Clone, Copy, Default)]
struct InTrack {
    ended: bool,
    /// A System Exclusive message of which not all parts have passed.
    open: Option<OpenSysEx>,
    /// Whether the last lyric ended a line.
    line_ended: bool,
    /// Whether letters of the ruby that goes on were sent already.
    in_ruby: bool,
    /// Whether it was refused because it has no group.
    no_group: bool,
}

/// How the first event of a multi-part System Exclusive message was handled.
#[derive(Clone, Copy)]
enum OpenSysEx {
    /// Carried into the clip at this tick.
    Carried(u64),
    /// Left out at its first event (`SysExEmpty` or `NotCarried`).
    Dropped,
}

/// One pass over the events in the order of playing.
struct Making<'a, 'c> {
    smf: &'a Smf,
    options: &'a ToClip<'a>,
    /// The only track that is looked at, of format 2.
    pattern: Option<usize>,
    adding: AddingToClip<'c>,
    /// The groups that play something, one bit for each.
    used: u16,
    /// One for each group.
    translators: Vec<ToMidi2>,
    results: Vec<AsMidi2>,
    /// One for each track of the file.
    tracks: Vec<InTrack>,
    channels: Channels,
    notes: NoteMarks,
    /// The Note Offs to whose release velocity controller 88 has added low bits in the file, sorted by place.
    fine_releases: Vec<(EventPlace, U7)>,
    keys: Keys,
    unused: Unused,
    /// Tempos and time signatures, for the test of their places.
    beats: Vec<(u64, At, Beat)>,
    /// Whether the clip has its name.
    is_named: bool,
    changes: Vec<Change>,
    refusals: Vec<Refusal>,
}

const fn place(timed: &TimedEvent<'_>) -> EventPlace {
    EventPlace {
        track: timed.spot.track,
        event: timed.spot.event,
    }
}

const fn at(timed: &TimedEvent<'_>) -> At {
    At::Event(place(timed))
}

impl Making<'_, '_> {
    /// The track whose name and key signatures are those of the whole: the first of the piece.
    fn first(&self) -> usize {
        self.pattern.unwrap_or(0)
    }

    fn change(&mut self, at: At, kind: ChangeKind) -> Result<(), OutOfMemory> {
        mem::push(&mut self.changes, Change { at, kind })
    }

    fn refuse(&mut self, at: At, why: Why) -> Result<(), OutOfMemory> {
        mem::push(&mut self.refusals, Refusal { at, why })
    }

    /// Fills the clip, and gives the list of changes.
    fn make(
        mut self,
        music: &Music<'_>,
        quarter: NonZeroU16,
        tempo: Option<NonZeroU32>,
    ) -> Result<Vec<Change>, WriteError> {
        let mut has_start_meter = false;
        for timed in music.events()? {
            if !timed.after_end {
                if timed.tick.at == 0
                    && let What::Meta(Meta::TimeSignature(meter))
                    | What::MetaLonger(Meta::TimeSignature(meter), _) = timed.event.what
                    && meter.denominator_power > 0
                {
                    has_start_meter = true;
                }
                if is_sent(&timed.event.what)
                    && let Some(group) = self.choice(&timed)
                {
                    self.used |= bit(group);
                    if matches!(timed.event.what, What::Channel(_)) {
                        self.channels.plays(timed.port.unwrap_or(0), group)?;
                    }
                }
            }
        }
        if self.used == 0 {
            self.used = 1;
        }
        self.state_start(music, tempo, has_start_meter)?;

        let mut texts = music.texts(self.options.prefer)?.into_iter().peekable();
        let mut lyrics = music.lyrics(self.options.prefer)?;
        // Those behind End of Track are left out: none of their letters may come into a ruby before it.
        lyrics.retain(|lyric| !lyric.after_end);
        join_rubies(&mut lyrics, self.tracks.len())?;
        let mut lyrics = lyrics.into_iter().peekable();
        let mut now = 0;
        // The groups that something was sent to at this tick.
        let mut touched = 0;
        for timed in music.events()? {
            let text = texts.next_if(|text| text.spot == timed.spot);
            let lyric = lyrics.next_if(|lyric| lyric.spot == timed.spot);
            if timed.after_end {
                continue;
            }
            if timed.tick.at != now {
                self.flush(now, touched)?;
                (now, touched) = (timed.tick.at, 0);
            }
            if is_sent(&timed.event.what) {
                touched |= self
                    .choice(&timed)
                    .map_or(0, |group| self.reached(&timed, group));
            }
            self.event(&timed, tempo.is_some(), text, lyric)?;
        }
        self.flush(now, touched)?;
        self.unused.end(&mut self.changes)?;
        core::mem::take(&mut self.keys).list(self.tracks.len(), &mut self.changes)?;

        self.check_places(quarter)?;
        // Without a group for all of them some notes were not met, and their ends neither.
        if !self.tracks.iter().any(|track| track.no_group) {
            self.compare_ends()?;
        }
        if !self.refusals.is_empty() {
            return refused(self.refusals);
        }
        needed(self.adding.done(), At::File)?;
        mem::sort_by_key(&mut self.changes, |change| change.at)?;
        Ok(self.changes)
    }

    /// Lists the notes that now end elsewhere than in the file, and refuses those whose end went to another group.
    fn compare_ends(&mut self) -> Result<(), OutOfMemory> {
        let now = core::mem::take(&mut self.notes).ends()?;
        mem::sort_by_key(&mut self.fine_releases, |(place, _)| *place)?;
        // Both have the same notes in the same order.
        for ((place, before), (_, now)) in self.smf.note_ends(self.pattern)?.iter().zip(&now) {
            let Some(now) = *now else {
                self.refuse(At::Event(*place), Why::NoteWithoutEnd)?;
                continue;
            };
            let before = before.map(|stop| End {
                tick: stop.tick,
                release: stop.own.map_or(NO_RELEASE, |own| self.release(own)),
            });
            if before != Some(now) {
                self.change(At::Event(*place), ChangeKind::NoteEnded { tick: now.tick })?;
            }
        }
        Ok(())
    }

    /// The release velocity that an end of a note has in the file, in 16 bits by M2-115.
    fn release(&self, end: EventPlace) -> u16 {
        let event = self
            .smf
            .tracks
            .get(end.track)
            .and_then(|track| track.events.get(end.event));
        let Some(What::Channel(ChannelMessage {
            kind: ChannelKind::NoteOff { velocity, .. },
            ..
        })) = event.map(|event| &event.what)
        else {
            return NO_RELEASE;
        };
        let fine = self
            .fine_releases
            .binary_search_by_key(&end, |(place, _)| *place)
            .ok()
            .and_then(|at| self.fine_releases.get(at));
        fine.map_or(up_7_to_16(*velocity), |(_, low)| {
            down_32_to_16(up_14_to_32(U14::from_parts(*velocity, *low)))
        })
    }

    /// Writes the tempo and the time signature that apply at the start by default, because the file states none. In a clip there
    /// are no defaults.
    fn state_start(
        &mut self,
        music: &Music<'_>,
        tempo: Option<NonZeroU32>,
        has_start_meter: bool,
    ) -> Result<(), OutOfMemory> {
        if let Some(tempo) = tempo {
            return self.send_all(0, At::File, FlexKind::Tempo(Some(tempo)));
        }
        if let Some(first) = music
            .tempo_map()
            .changes()
            .next()
            .filter(|first| first.spot.is_none())
        {
            self.send_all(0, At::File, FlexKind::Tempo(Some(first.ten_nanos)))?;
            self.change(At::File, ChangeKind::StateWritten)?;
        }
        if !has_start_meter
            && let Some(first) = music
                .bars()
                .meters()
                .next()
                .filter(|first| first.spot.is_none())
        {
            self.meter(0, At::File, first.signature)?;
            self.change(At::File, ChangeKind::StateWritten)?;
        }
        Ok(())
    }

    /// The group that the caller has chosen for an event.
    fn choice(&self, timed: &TimedEvent<'_>) -> Option<Group> {
        let port = timed.port.unwrap_or(0);
        match self.options.groups {
            Groups::ByPort => Group::new(port),
            Groups::Ports(groups) => groups.get(usize::from(port)).copied(),
            Groups::Tracks(groups) => groups.get(timed.spot.track).copied(),
        }
    }

    /// The groups that an event of the group `own` goes to, one bit for each. A system message is for all channels of its port, so
    /// it goes to each group that plays one of them.
    fn reached(&self, timed: &TimedEvent<'_>, own: Group) -> u16 {
        let others = if matches!(timed.event.what, What::Channel(_)) {
            0
        } else {
            self.channels.groups(timed.port.unwrap_or(0))
        };
        bit(own) | others
    }

    /// The same, but reports once for each track that has none.
    fn group(&mut self, timed: &TimedEvent<'_>) -> Result<Option<Group>, OutOfMemory> {
        let group = self.choice(timed);
        if group.is_none()
            && let Some(track) = self.tracks.get_mut(timed.spot.track)
            && !core::mem::replace(&mut track.no_group, true)
        {
            self.refuse(at(timed), Why::NoGroup)?;
        }
        Ok(group)
    }

    fn event(
        &mut self,
        timed: &TimedEvent<'_>,
        is_in_frames: bool,
        text: Option<PlacedText>,
        lyric: Option<PlacedLyric>,
    ) -> Result<(), OutOfMemory> {
        let (at, tick) = (at(timed), timed.tick.at);
        if let What::MetaLonger(_, surplus) = &timed.event.what
            && !surplus.is_empty()
        {
            self.change(at, ChangeKind::SurplusLeftOut)?;
        }
        if is_end(&timed.event.what) {
            let ended = self
                .tracks
                .get_mut(timed.spot.track)
                .is_some_and(|track| core::mem::replace(&mut track.ended, true));
            return if ended {
                self.change(at, ChangeKind::LeftOut(LeftOut::SecondEndOfTrack))
            } else {
                Ok(())
            };
        }
        match &timed.event.what {
            What::Channel(message) => {
                let Some(group) = self.group(timed)? else {
                    return Ok(());
                };
                let low = self.channels.take(
                    timed.port.unwrap_or(0),
                    *message,
                    group,
                    at,
                    &mut self.changes,
                )?;
                if let Some(low) =
                    low.filter(|_| matches!(message.kind, ChannelKind::NoteOff { .. }))
                {
                    mem::push(&mut self.fine_releases, (place(timed), low))?;
                }
                self.translate(group, at, tick, Sent::Channel(*message, place(timed)))
            }
            What::SysEx(_) => self.exclusive(timed),
            What::Escape(bytes) => self.escape(timed, bytes),
            What::Text(..) | What::NewLyric(_) => match text {
                Some(text) => self.text(timed, &text, lyric.as_ref()),
                None => Ok(()),
            },
            What::Meta(meta) | What::MetaLonger(meta, _) => match *meta {
                Meta::Tempo(tempo) if !is_in_frames => {
                    mem::push(&mut self.beats, (tick, at, Beat::Tempo(Group::MIN)))?;
                    self.send_all(tick, at, FlexKind::Tempo(Some(in_ten_nanos(tempo))))
                }
                Meta::TimeSignature(meter) if !is_in_frames => self.meter(tick, at, meter),
                Meta::KeySignature(key) => self.key(timed, key),
                // They are in the group and the address of what stands behind them.
                Meta::Port(_) | Meta::ChannelPrefix(_) => Ok(()),
                _ => self.change(at, ChangeKind::NotCarried),
            },
            What::Sequencer(_) | What::UnknownMeta(..) | What::Damaged(..) => {
                self.change(at, ChangeKind::NotCarried)
            }
        }
    }

    /// Gives something to the translator of a group, and adds what it becomes.
    fn translate(
        &mut self,
        group: Group,
        at: At,
        tick: u64,
        sent: Sent,
    ) -> Result<(), OutOfMemory> {
        let mut results = core::mem::take(&mut self.results);
        results.clear();
        let mut told = Ok(());
        if let Some(translator) = self.translators.get_mut(usize::from(group.get())) {
            let each = |result| {
                if let Err(error) = mem::push(&mut results, result) {
                    told = Err(error);
                }
            };
            match sent {
                Sent::Channel(message, _) => translator.channel(message, each),
                Sent::System(message) => translator.system(message, each),
                Sent::EndOfTick => translator.flush(each),
            }
        }
        told?;
        match sent {
            Sent::Channel(message, place) => {
                let release = results.iter().find_map(released).unwrap_or(NO_RELEASE);
                self.notes.take(group, message, tick, place, release)?;
                let is_whole = !results
                    .iter()
                    .any(|result| matches!(result, AsMidi2::Lost(_)));
                self.unused
                    .take(group, message, at, is_whole, &mut self.changes)?;
            }
            Sent::System(SystemMessage::Reset) => self.unused.reset(group, &mut self.changes)?,
            Sent::System(_) | Sent::EndOfTick => {}
        }
        for result in &results {
            match *result {
                AsMidi2::Packet(packet) | AsMidi2::Held(packet) => self.packet(tick, at, packet)?,
                AsMidi2::Stepped(packet) => {
                    self.packet(tick, at, packet)?;
                    self.change(at, ChangeKind::Stepped)?;
                }
                // Listed by `unused` if nothing ever uses it.
                AsMidi2::Kept => {}
                AsMidi2::Lost(loss) => self.change(at, ChangeKind::Translated(loss))?,
            }
        }
        self.results = results;
        Ok(())
    }

    /// Sends the parameters that wait for their low half. They all came at this tick.
    fn flush(&mut self, tick: u64, groups: u16) -> Result<(), OutOfMemory> {
        for group in in_order(groups) {
            self.translate(group, At::File, tick, Sent::EndOfTick)?;
        }
        Ok(())
    }

    fn packet(&mut self, tick: u64, at: At, packet: Packet) -> Result<(), OutOfMemory> {
        match possible(self.adding.packet(tick, packet))? {
            Some(()) => Ok(()),
            None => self.change(at, ChangeKind::NotCarried),
        }
    }

    /// Adds a message that was made, or lists that a clip cannot hold it.
    fn message(
        &mut self,
        tick: u64,
        at: At,
        message: Option<ClipMessage>,
    ) -> Result<(), OutOfMemory> {
        let added = match message {
            Some(message) => possible(self.adding.message(tick, message))?,
            None => None,
        };
        if added.is_none() {
            self.change(at, ChangeKind::NotCarried)
        } else {
            Ok(())
        }
    }

    /// Sends the same to every group that plays something.
    fn send_all(&mut self, tick: u64, at: At, kind: FlexKind) -> Result<(), OutOfMemory> {
        for group in in_order(self.used) {
            self.packet(
                tick,
                at,
                Flex {
                    group,
                    address: Address::Group,
                    kind,
                }
                .packet(),
            )?;
        }
        Ok(())
    }

    fn meter(&mut self, tick: u64, at: At, meter: TimeSignature) -> Result<(), OutOfMemory> {
        let TimeSignature {
            numerator,
            denominator_power,
            clocks_in_click,
            thirty_seconds,
        } = meter;
        // 0 means there that the lower number is no usual one, so a 1 cannot be told.
        let Some(power) = NonZeroU8::new(denominator_power) else {
            return self.change(at, ChangeKind::NotCarried);
        };
        let denominator = Denominator::Power(power);
        let meter = FlexTimeSignature {
            numerator: NonZeroU8::new(numerator),
            denominator,
            thirty_seconds,
        };
        mem::push(&mut self.beats, (tick, at, Beat::Meter(Group::MIN, meter)))?;
        self.send_all(tick, at, FlexKind::TimeSignature(meter))?;
        // An undivided bar has all its beats in the first part (M2-104 section 7.5.5).
        self.send_all(
            tick,
            at,
            FlexKind::Metronome(Metronome {
                clocks_in_click,
                accents: [numerator, 0, 0],
                subdivisions: [0; 2],
            }),
        )
    }

    fn key(&mut self, timed: &TimedEvent<'_>, key: KeySignature) -> Result<(), OutOfMemory> {
        let (Some(sharps), Some(tonic)) = (Sharps::new(key.sharps), tonic(key.sharps, key.minor))
        else {
            return self.change(at(timed), ChangeKind::NotCarried);
        };
        let kind = FlexKind::KeySignature(FlexKeySignature { sharps, tonic });
        if timed.spot.track == self.first() && timed.prefix.is_none() {
            for group in in_order(self.used) {
                self.keys
                    .take(group, None, timed.tick.at, key, place(timed))?;
            }
            return self.send_all(timed.tick.at, at(timed), kind);
        }
        let Some(group) = self.group(timed)? else {
            return Ok(());
        };
        self.keys
            .take(group, timed.prefix, timed.tick.at, key, place(timed))?;
        self.packet(
            timed.tick.at,
            at(timed),
            Flex {
                group,
                address: address(timed),
                kind,
            }
            .packet(),
        )
    }

    /// A System Exclusive message with all its parts, at the tick of the first: in a clip it is one message.
    fn exclusive(&mut self, timed: &TimedEvent<'_>) -> Result<(), OutOfMemory> {
        let (at, tick) = (at(timed), timed.tick.at);
        let Some(group) = self.group(timed)? else {
            return Ok(());
        };
        let track = self
            .smf
            .tracks
            .get(timed.spot.track)
            .map(|track| track.events.as_slice())
            .unwrap_or_default();
        let (bytes, open) = whole(track.get(timed.spot.event..).unwrap_or(&[]))?;
        let stays_open =
            matches!(&timed.event.what, What::SysEx(part) if part.last() != Some(&0xF7));
        if let Some(parts) = open {
            // Both count events in memory.
            let last = EventPlace {
                track: timed.spot.track,
                event: timed.spot.event.saturating_add(parts),
            };
            self.change(At::Event(last), ChangeKind::SysExClosed)?;
        }
        let groups = self.reached(timed, group);
        self.flush(tick, groups)?;
        let mut carried = true;
        if bytes.is_empty() {
            self.change(at, ChangeKind::Translated(Loss::SysExEmpty))?;
            carried = false;
        } else {
            for group in in_order(groups) {
                let message = possible(ClipMessage::sysex7(group, &bytes))?;
                if message.is_none() {
                    // The bytes are the reason, so no other group can have it either. It is one event, and is listed once.
                    self.change(at, ChangeKind::NotCarried)?;
                    carried = false;
                    break;
                }
                self.message(tick, at, message)?;
            }
        }
        if let Some(track) = self.tracks.get_mut(timed.spot.track) {
            track.open = stays_open.then_some(if carried {
                OpenSysEx::Carried(tick)
            } else {
                OpenSysEx::Dropped
            });
        }
        Ok(())
    }

    /// Bytes that are sent as they are: the next part of a System Exclusive message, a system message, or anything else.
    fn escape(&mut self, timed: &TimedEvent<'_>, bytes: &[u8]) -> Result<(), OutOfMemory> {
        let (at, tick) = (at(timed), timed.tick.at);
        if let Some(track) = self.tracks.get_mut(timed.spot.track)
            && let Some(open) = track.open
        {
            if bytes.last() == Some(&0xF7) {
                track.open = None;
            }
            return match open {
                OpenSysEx::Carried(first) if first != tick => self.change(
                    at,
                    ChangeKind::Moved {
                        track: 0,
                        tick: first,
                    },
                ),
                OpenSysEx::Carried(_) | OpenSysEx::Dropped => Ok(()),
            };
        }
        // One with zeros behind it is not that message alone.
        let Some(message) = (match from_bytes(bytes) {
            Ok(Message::System(message)) if message.to_bytes().as_slice() == bytes => Some(message),
            _ => None,
        }) else {
            return self.change(at, ChangeKind::NotCarried);
        };
        let Some(group) = self.group(timed)? else {
            return Ok(());
        };
        if let SystemMessage::Undefined(_) = message {
            // The status is the reason, so no group can have it. It is one event, and is listed once.
            return self.change(at, ChangeKind::Translated(Loss::UndefinedStatus));
        }
        if message == SystemMessage::Reset {
            self.channels.reset(timed.port.unwrap_or(0));
        }
        for group in in_order(self.reached(timed, group)) {
            self.translate(group, at, tick, Sent::System(message))?;
        }
        Ok(())
    }

    /// Whether the characters of a text are known, or the caller accepts the most likely ones.
    fn is_readable(&mut self, at: At, text: &PlacedText) -> Result<bool, OutOfMemory> {
        let is_strict = self.options.prefer.is_none();
        match text.content.known {
            Known::Guessed(_) if is_strict => {
                self.refuse(
                    at,
                    if text.kind == TextKind::Lyric {
                        Why::LyricUndeclared
                    } else {
                        Why::TextGuessed
                    },
                )?;
                return Ok(false);
            }
            Known::Guessed(encoding) => self.change(at, ChangeKind::EncodingGuessed(encoding))?,
            Known::UndefinedCodeSet if is_strict => {
                self.refuse(at, Why::LyricCodeSetUndefined)?;
                return Ok(false);
            }
            Known::UndefinedCodeSet => {
                self.change(at, ChangeKind::NotCarried)?;
                return Ok(false);
            }
            Known::Ascii | Known::Utf8 | Known::Set => return Ok(true),
            Known::Declared(_) | Known::ByStandard => {}
        }
        let lost = text
            .content
            .known
            .encoding()
            .and_then(|encoding| encoding.first_fault(&text.content.bytes));
        let Some(lost) = lost else { return Ok(true) };
        if is_strict {
            self.refuse(
                at,
                Why::NoLetter(NoLetter {
                    at: lost,
                    letter: char::REPLACEMENT_CHARACTER,
                }),
            )?;
            return Ok(false);
        }
        self.change(at, ChangeKind::LettersLost)?;
        Ok(true)
    }

    fn text(
        &mut self,
        timed: &TimedEvent<'_>,
        text: &PlacedText,
        lyric: Option<&PlacedLyric>,
    ) -> Result<(), OutOfMemory> {
        let at = at(timed);
        let kind = match text.kind {
            TextKind::Text => FlexText::UnknownMetadata,
            TextKind::Copyright => FlexText::Copyright,
            // In the first track it is the name of the whole.
            TextKind::Name if timed.spot.track == self.first() && !self.is_named => {
                FlexText::ClipName
            }
            TextKind::Lyric => FlexText::Lyrics,
            TextKind::Name
            | TextKind::Instrument
            | TextKind::Marker
            | TextKind::CuePoint
            | TextKind::Program
            | TextKind::Device
            | TextKind::Reserved(_) => return self.change(at, ChangeKind::NotCarried),
        };
        let Some(group) = self.group(timed)? else {
            return Ok(());
        };
        if !self.is_readable(at, text)? {
            return Ok(());
        }
        let place = Place {
            group,
            address: address(timed),
            at,
            tick: timed.tick.at,
        };
        match kind {
            FlexText::Lyrics => match lyric {
                Some(lyric) => self.lyric(place, timed.spot.track, lyric),
                None => self.change(at, ChangeKind::LeftOut(LeftOut::OldCodeSet)),
            },
            FlexText::UnknownMetadata => self.say(place, kind, &text.content.text),
            _ => {
                self.is_named |= kind == FlexText::ClipName;
                self.say(
                    Place {
                        address: Address::Group,
                        ..place
                    },
                    kind,
                    &text.content.text,
                )
            }
        }
    }

    fn say(&mut self, place: Place, kind: FlexText, text: &str) -> Result<(), OutOfMemory> {
        let composed = compose(text)?;
        if composed != text {
            self.change(place.at, ChangeKind::TextComposed)?;
        }
        let message = possible(ClipMessage::text(
            place.group,
            place.address,
            kind,
            &composed,
        ))?;
        self.message(place.tick, place.at, message)
    }

    /// A lyric, one message for each line in it. `0D` ends a line, `0A` after it a paragraph, and an empty message holds the
    /// syllable before (M2-104 section 7.5.10).
    fn lyric(
        &mut self,
        place: Place,
        track: usize,
        lyric: &PlacedLyric,
    ) -> Result<(), OutOfMemory> {
        if lyric.pieces.is_empty() {
            return self.say(place, FlexText::Lyrics, "");
        }
        let mut line_ended = self.tracks.get(track).is_some_and(|track| track.line_ended);
        let mut words = String::new();
        for piece in &lyric.pieces {
            match &piece.part {
                LyricPart::Text(text) => {
                    mem::push_str(&mut words, text)?;
                    line_ended = false;
                }
                LyricPart::Tab => {
                    mem::push_char(&mut words, '\t')?;
                    line_ended = false;
                }
                LyricPart::LineEnd => {
                    mem::push_char(&mut words, '\r')?;
                    self.say(place, FlexText::Lyrics, &words)?;
                    words.clear();
                    line_ended = true;
                }
                LyricPart::ParagraphEnd => {
                    mem::push_str(&mut words, if line_ended { "\n" } else { "\r\n" })?;
                    self.say(place, FlexText::Lyrics, &words)?;
                    words.clear();
                    line_ended = false;
                }
                LyricPart::Ruby(text) => {
                    if !words.is_empty() {
                        self.say(place, FlexText::Lyrics, &words)?;
                        words.clear();
                    }
                    self.ruby(place, track, piece, text)?;
                }
                LyricPart::Song { field, value } => {
                    self.fact(
                        place,
                        field,
                        if piece.from_before || piece.goes_on {
                            None
                        } else {
                            Some(value)
                        },
                    )?;
                }
            }
        }
        if !words.is_empty() {
            self.say(place, FlexText::Lyrics, &words)?;
        }
        if let Some(track) = self.tracks.get_mut(track) {
            track.line_ended = line_ended;
        }
        Ok(())
    }

    /// A ruby, or the piece of one that is in this event. The letters of each event become a message of their own, at their tick.
    fn ruby(
        &mut self,
        place: Place,
        track: usize,
        piece: &LyricPiece,
        text: &str,
    ) -> Result<(), OutOfMemory> {
        let was_in_ruby =
            piece.from_before && self.tracks.get(track).is_some_and(|track| track.in_ruby);
        if let Some(track) = self.tracks.get_mut(track) {
            track.in_ruby = piece.goes_on && (was_in_ruby || !text.is_empty());
        }
        // Its letters stand in other events, or went to the first one of this tick.
        if text.is_empty() && (piece.from_before || piece.goes_on) {
            return Ok(());
        }
        if was_in_ruby {
            self.change(place.at, ChangeKind::RubyParted)?;
        }
        self.say(place, FlexText::Ruby, text)
    }

    /// A fact about the song (RP-026) that has a text of its own in a clip. `value` is `None` if it is spread over several events.
    fn fact(
        &mut self,
        place: Place,
        field: &str,
        value: Option<&Vec<ValuePart>>,
    ) -> Result<(), OutOfMemory> {
        let kind = match field {
            "Title" => FlexText::CompositionName,
            "Composer" => FlexText::Composer,
            "Lyrics" => FlexText::Lyricist,
            "Artist" => FlexText::PrimaryPerformer,
            // It only ends the facts.
            "" => return Ok(()),
            _ => return self.change(place.at, ChangeKind::NotCarried),
        };
        let Some(value) = value else {
            return self.change(place.at, ChangeKind::NotCarried);
        };
        let mut words = String::new();
        for part in value {
            match part {
                ValuePart::Text(text) => mem::push_str(&mut words, text)?,
                ValuePart::Ruby(_) => self.change(place.at, ChangeKind::NotCarried)?,
            }
        }
        self.say(
            Place {
                address: Address::Group,
                ..place
            },
            kind,
            &words,
        )
    }

    /// Lists the tempos that are not on a MIDI clock, and the time signatures that are not at the start of a bar.
    fn check_places(&mut self, quarter: NonZeroU16) -> Result<(), OutOfMemory> {
        let mut grid = Grid::new(quarter, 0);
        let (mut tempo, mut meter) = (None, None);
        // Backwards: of several at one tick only the last counts, and it is met first.
        for (tick, _, beat) in self.beats.iter_mut().rev() {
            let last = if matches!(beat, Beat::Tempo(_)) {
                &mut tempo
            } else {
                &mut meter
            };
            if last.replace(*tick) == Some(*tick) {
                // Above all ticks: it is passed over below.
                *tick = u64::MAX;
            }
        }
        for (tick, at, beat) in core::mem::take(&mut self.beats) {
            if tick == u64::MAX {
                continue;
            }
            if grid.last_place(beat, tick) != tick {
                let kind = if matches!(beat, Beat::Tempo(_)) {
                    ChangeKind::OffClock
                } else {
                    ChangeKind::OffBar
                };
                self.change(at, kind)?;
            }
            if let Beat::Meter(group, meter) = beat {
                grid.set(group, meter, tick);
            }
        }
        Ok(())
    }
}

/// What the translator of a group is given.
#[derive(Clone, Copy)]
enum Sent {
    Channel(ChannelMessage, EventPlace),
    System(SystemMessage),
    /// Nothing more comes that could be the low half of a parameter.
    EndOfTick,
}

/// Where a text goes, and where it came from.
#[derive(Clone, Copy)]
struct Place {
    group: Group,
    address: Address,
    at: At,
    tick: u64,
}

/// The release velocity, if this ends a note.
fn released(result: &AsMidi2) -> Option<u16> {
    let AsMidi2::Packet(packet) = result else {
        return None;
    };
    match packet.message() {
        PacketMessage::Voice2(Voice2 {
            kind: Voice2Kind::NoteOff { velocity, .. },
            ..
        }) => Some(velocity),
        _ => None,
    }
}

/// The group as one bit of 16.
fn bit(group: Group) -> u16 {
    // Its number has four bits.
    1_u16.wrapping_shl(u32::from(group.get()))
}

/// The groups whose bits are set.
fn in_order(groups: u16) -> impl Iterator<Item = Group> {
    (0..16)
        .map(Group::low_bits)
        .filter(move |group| groups & bit(*group) != 0)
}

/// The channel that a channel prefix gave an event, or its whole group.
fn address(timed: &TimedEvent<'_>) -> Address {
    timed.prefix.map_or(Address::Group, Address::Channel)
}

/// The contents of the System Exclusive message that begins with the first of these events of a track. If it has no end, the number
/// of the event with its last part is given too.
fn whole(events: &[Event]) -> Result<(Vec<u8>, Option<usize>), OutOfMemory> {
    let mut bytes = Vec::new();
    let mut last = 0;
    for (number, event) in events.iter().numbered() {
        let part = match &event.what {
            What::SysEx(part) if number == 0 => part,
            What::SysEx(_) => break,
            What::Escape(part) => part,
            _ => continue,
        };
        last = number;
        if let Some((0xF7, part)) = part.split_last() {
            mem::extend(&mut bytes, part)?;
            return Ok((bytes, None));
        }
        mem::extend(&mut bytes, part)?;
    }
    Ok((bytes, Some(last)))
}
