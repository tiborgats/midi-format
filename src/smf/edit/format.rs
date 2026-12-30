//! From one track to one for each channel, and back.

use alloc::vec::Vec;

use super::{
    EditError, copy_at, end_of, heeds_prefix, is_key_signature, is_text, lyrics_stay, new_event,
    prefix_of,
};
use crate::{
    mem::{self, OutOfMemory},
    music::{
        self,
        texts::{has_brackets, parted, placed_lyrics},
    },
    numbered::Numbering,
    smf::{
        Event, Format, Meta, Smf, TextKind, Track, What,
        pairs::{Ends, NONE, Ports, Spot, entry, port_of},
        remake::{Holds, NewTrack, NewTracks, NoteStart, notes_now, put},
        write::{
            At, Change, ChangeKind, EventPlace, LeftOut, MOST_TRACKS, Opening, event_at, is_end,
            is_sent,
        },
    },
    value::Channel,
};

impl Smf {
    /// Turns format 0 into format 1: splits the track like [`Smf::split_by_channel`], with the same errors and changes. A file of
    /// format 1 stays as it is; format 2 and unknown formats are refused.
    ///
    /// A file that states format 0 but has several tracks only gets the right number: [`ChangeKind::BecameFormat1`].
    #[must_use = "the list says what was changed"]
    pub fn to_format_1(&mut self) -> Result<Vec<Change>, EditError> {
        match self.format {
            Format::Together => {
                self.ready()?;
                Ok(Vec::new())
            }
            Format::Single if self.tracks.len() == 1 => self.split_by_channel(0),
            // Several tracks in format 0 are format 1 with the wrong number.
            Format::Single => {
                self.ready()?;
                let mut changes = Vec::new();
                if self.tracks.len() > 1 {
                    mem::push(
                        &mut changes,
                        Change {
                            at: At::File,
                            kind: ChangeKind::BecameFormat1,
                        },
                    )?;
                }
                self.format = Format::Together;
                Ok(changes)
            }
            Format::Patterns | Format::Other(_) => Err(EditError::WrongFormat),
        }
    }

    /// Splits a track (its number counts from 0) into one track for each channel, and for each port if it uses several. The new
    /// tracks come directly after it; what belongs to no channel, such as tempos, stays in the old one. Format 0 becomes format
    /// 1.
    ///
    /// Texts, key signatures, sequencer-specific/unknown meta events, and SysEx messages with a channel prefix go into the track
    /// of that channel, if the channel has events. The lyrics of one tick stay together: in the track of their channel if only one
    /// is named, else in the old track. If a lyric has a bracket, all lyrics of the track stay together.
    ///
    /// **Refused** are format 2, unknown formats, and format 0 with several tracks ([`EditError::WrongFormat`]); a track that
    /// does not exist; more than 65,535 tracks; and [lyrics](crate::smf::edit#lyrics) whose meaning cannot be kept.
    ///
    /// **In the list:**
    ///
    /// - [`ChangeKind::OrderChanged`]: the event is now played before one of the same tick that it came after, for example a
    ///   SysEx message before a program change; or a text or key signature is now read before another one.
    /// - [`ChangeKind::StateWritten`]: a port or a device name of the old track was repeated in a new one.
    /// - [`ChangeKind::EndOfTrackAdded`]: the track had no End of Track.
    #[must_use = "the list says what was changed"]
    pub fn split_by_channel(&mut self, track: usize) -> Result<Vec<Change>, EditError> {
        self.edit_with_lyrics(|smf| smf.split_track(track))
    }

    /// [`Smf::split_by_channel`] without checking the lyrics.
    fn split_track(&mut self, track: usize) -> Result<Vec<Change>, EditError> {
        if !matches!(self.format, Format::Together)
            && !(self.format == Format::Single && self.tracks.len() == 1)
        {
            return Err(EditError::WrongFormat);
        }
        self.ready()?;
        let content = self.tracks.get(track).ok_or(EditError::NoSuchTrack)?;
        let Split {
            rest,
            channels,
            changes,
        } = split(track, &content.events)?;
        let more = channels.len();
        // Here and below: lists in memory, far below the largest number.
        if self.tracks.len().saturating_add(more) > MOST_TRACKS {
            return Err(EditError::TooManyTracks);
        }
        mem::reserve(&mut self.tracks, more)?;
        // Nothing can fail from here on: there is room for all.
        for new in channels {
            mem::push(
                &mut self.tracks,
                Track {
                    events: new.events,
                    ..Track::default()
                },
            )?;
        }
        if let Some(behind) = self.tracks.get_mut(track.saturating_add(1)..) {
            // The new tracks stand at the end. Turned round three times, they stand first.
            mem::reverse(behind);
            if let Some((new, old)) = behind.split_at_mut_checked(more) {
                mem::reverse(new);
                mem::reverse(old);
            }
        }
        if let Some(content) = self.tracks.get_mut(track) {
            content.events = rest.events;
        }
        self.format = Format::Together;
        let more = u32::try_from(more).unwrap_or(u32::MAX);
        for chunk in &mut self.chunks {
            if usize::try_from(chunk.after_tracks).is_ok_and(|after| after > track) {
                // At most the number of tracks.
                chunk.after_tracks = chunk.after_tracks.saturating_add(more);
            }
        }
        Ok(changes)
    }

    /// Turns format 1 into format 0: puts the events of all tracks into one. Events of the same tick are in the order of their
    /// tracks.
    ///
    /// **Refused** are:
    ///
    /// - [`EditError::WrongFormat`]: format 2 and unknown formats.
    /// - [`EditError::SeveralPorts`]: the tracks play on several ports or devices, which one track cannot tell apart.
    /// - [`EditError::SysExParted`]: an event would come between the parts of a System Exclusive message of another track.
    /// - [`EditError::NotesWouldChange`]: a note would no longer have an end.
    /// - [Lyrics](crate::smf::edit#lyrics) whose meaning cannot be kept.
    ///
    /// **In the list:**
    ///
    /// - [`LeftOut::NothingToName`]: the names and SMPTE offsets of all tracks but the first; and a port or device name other than
    ///   that of the new track, which belonged to a track that sends nothing.
    /// - [`LeftOut::Repeated`]: a port or device name that the new track states already.
    /// - [`ChangeKind::NoteEnded`]: this note ends at another time, because notes of the same channel and key overlapped in
    ///   several tracks (or an unmatched end in another track now intercepts it). In one track the first start gets the first end.
    /// - [`ChangeKind::EndOfTrackAdded`]: none of the tracks had an End of Track.
    #[must_use = "the list says what was changed"]
    pub fn to_format_0(&mut self) -> Result<Vec<Change>, EditError> {
        self.edit_with_lyrics(Self::join_tracks)
    }

    /// [`Smf::to_format_0`] without checking the encodings of the lyrics.
    fn join_tracks(&mut self) -> Result<Vec<Change>, EditError> {
        if !matches!(self.format, Format::Single | Format::Together) {
            return Err(EditError::WrongFormat);
        }
        self.ready()?;
        if self.tracks.len() <= 1 {
            self.format = Format::Single;
            return Ok(Vec::new());
        }
        // In steps, so that not all of them stand on the stack at one time.
        let used = self.one_port()?;
        self.lyrics_stay_in_one_row()?;
        let (made, changes) = self.one_track(used)?;
        put(&mut self.tracks, made)?;
        self.tracks.truncate(1);
        if let Some(first) = self.tracks.first_mut() {
            first.bytes = 0..0;
        }
        for chunk in &mut self.chunks {
            chunk.after_tracks = chunk.after_tracks.min(1);
        }
        self.format = Format::Single;
        Ok(changes)
    }

    /// All tracks as one, with the list of changes.
    fn one_track(&self, used: Option<Used<'_>>) -> Result<(NewTracks, Vec<Change>), EditError> {
        let mut changes = Vec::new();
        let order = self.in_order(&mut changes)?;
        let mut made = self.in_one_track(&order, used, &mut changes)?;
        let end = self
            .tracks
            .iter()
            .map(|track| end_of(&track.events))
            .max()
            .unwrap_or(0);
        mem::push(
            &mut made.events,
            new_event(end, What::Meta(Meta::EndOfTrack))?,
        )?;
        if !self
            .tracks
            .iter()
            .any(|track| track.events.last().is_some_and(|last| is_end(&last.what)))
        {
            mem::push(
                &mut changes,
                Change {
                    at: At::Track(0),
                    kind: ChangeKind::EndOfTrackAdded,
                },
            )?;
        }

        let before = Ends::of(self)?;
        let mut lost = Vec::new();
        let mut new = Vec::new();
        mem::push(&mut new, Some(made))?;
        notes_now(self, &new, |start, end| match (start, end) {
            (NoteStart::From(place), Some(tick)) if before.at(place) != end => mem::push(
                &mut changes,
                Change {
                    at: At::Event(place),
                    kind: ChangeKind::NoteEnded { tick },
                },
            ),
            (NoteStart::From(place), None) if before.at(place).is_some() => {
                mem::push(&mut lost, place)
            }
            _ => Ok(()),
        })?;
        if !lost.is_empty() {
            mem::sort_by_key(&mut lost, |note| *note)?;
            return Err(EditError::NotesWouldChange(lost));
        }
        mem::sort_by_key(&mut changes, |change| change.at)?;
        Ok((new, changes))
    }

    /// Refuses to join the tracks if a lyric with a bracket would then go on in one of another track.
    fn lyrics_stay_in_one_row(&self) -> Result<(), EditError> {
        if !self.has_brackets() {
            return Ok(());
        }
        // In the order of playing they are one row.
        lyrics_stay(&parted(placed_lyrics(self)?, |number, _| {
            Some(music::Spot {
                track: 0,
                event: number,
            })
        })?)
    }

    /// The events of all tracks that one track can hold, in the order of playing, without the ends of the tracks.
    fn in_order(&self, changes: &mut Vec<Change>) -> Result<Vec<Spot>, OutOfMemory> {
        let mut order = Vec::new();
        for (track, content) in self.tracks.iter().numbered() {
            for (event, content) in content.events.iter().numbered() {
                let place = EventPlace { track, event };
                if track > 0
                    && matches!(
                        Opening::of(&content.what),
                        Some(Opening::Name | Opening::Offset)
                    )
                {
                    mem::push(
                        changes,
                        Change {
                            at: At::Event(place),
                            kind: ChangeKind::LeftOut(LeftOut::NothingToName),
                        },
                    )?;
                } else if !is_end(&content.what) {
                    mem::push(
                        &mut order,
                        Spot {
                            tick: content.tick().at,
                            place,
                        },
                    )?;
                }
            }
        }
        mem::sort_by_key(&mut order, |spot| *spot)?;
        Ok(order)
    }

    /// The port and device of all tracks that send something, if they are the same. `None` if no track sends anything.
    fn one_port(&self) -> Result<Option<Used<'_>>, EditError> {
        let mut first: Option<Used<'_>> = None;
        let mut others = Vec::new();
        for (track, content) in self.tracks.iter().numbered() {
            let used = Used::of(&content.events);
            if !used.sends {
                continue;
            }
            let same =
                first.is_none_or(|first| (first.port, first.device) == (used.port, used.device));
            if !same || used.several_ports || used.several_devices {
                mem::push(&mut others, track)?;
            }
            first = first.or(Some(used));
        }
        if others.is_empty() {
            Ok(first)
        } else {
            Err(EditError::SeveralPorts(others))
        }
    }

    /// Copies of these events in this order, as one track without its end. Of the ports and device names only the first that
    /// states the used one is copied; if none is used, the first of all.
    fn in_one_track(
        &self,
        order: &[Spot],
        used: Option<Used<'_>>,
        changes: &mut Vec<Change>,
    ) -> Result<NewTrack, EditError> {
        let mut made = NewTrack::default();
        mem::reserve(&mut made.events, order.len().saturating_add(1))?;
        let mut parted = Vec::new();
        let kept = used.map_or_else(
            || self.first_stated(order),
            |used| (Some(used.port), used.device),
        );
        let (mut port, mut device) = kept;
        // The track whose exclusive message goes on, and what holds in each of the old tracks.
        let mut sending = None;
        let mut holds: Vec<Holds> = Vec::new();
        for spot in order {
            let EventPlace {
                track,
                event: index,
            } = spot.place;
            let Some(event) = event_at(self, spot.place) else {
                continue;
            };
            let at = At::Event(spot.place);
            // Whether it states the port or the device that the new track has, and whether as the first.
            let states = match &event.what {
                What::Text(TextKind::Device, name) => Some((
                    kept.1 == Some(name.as_slice()),
                    device
                        .take_if(|device| *device == name.as_slice())
                        .is_some(),
                )),
                what => port_of(what).map(|chosen| {
                    (
                        kept.0 == Some(chosen),
                        port.take_if(|port| *port == chosen).is_some(),
                    )
                }),
            };
            let holds = entry(&mut holds, track, Holds::default())?;
            let held = holds.step(&event.what);
            if let Some((is_same, false)) = states {
                let why = if is_same {
                    LeftOut::Repeated
                } else {
                    LeftOut::NothingToName
                };
                mem::push(
                    changes,
                    Change {
                        at,
                        kind: ChangeKind::LeftOut(why),
                    },
                )?;
                continue;
            }
            if is_sent(&event.what) && sending.is_some_and(|sending| sending != track) {
                mem::push(&mut parted, spot.place)?;
                continue;
            }
            if matches!(event.what, What::SysEx(_) | What::Escape(_)) {
                sending = (holds.open && self.goes_on(track, index)).then_some(track);
            }
            made.add(
                event.try_clone()?,
                held,
                at,
                NoteStart::From(spot.place),
                changes,
            )?;
        }
        if !parted.is_empty() {
            mem::sort_by_key(&mut parted, |place| *place)?;
            return Err(EditError::SysExParted(parted));
        }
        Ok(made)
    }

    /// The first port and the first device name that these events state.
    fn first_stated(&self, order: &[Spot]) -> (Option<u8>, Option<&[u8]>) {
        let events = || order.iter().filter_map(|spot| event_at(self, spot.place));
        let device = events().find_map(|event| match &event.what {
            What::Text(TextKind::Device, name) => Some(name.as_slice()),
            _ => None,
        });
        (events().find_map(|event| port_of(&event.what)), device)
    }

    /// Whether the exclusive message of which a part is here has a further part. Looks only as far as the next exclusive event,
    /// so all these calls together pass each event once.
    fn goes_on(&self, track: usize, event: usize) -> bool {
        let events = self
            .tracks
            .get(track)
            .map(|track| track.events.iter().skip(event.saturating_add(1)));
        let next = events.and_then(|mut events| {
            events.find(|event| matches!(event.what, What::SysEx(_) | What::Escape(_)))
        });
        next.is_some_and(|next| matches!(next.what, What::Escape(_)))
    }
}

/// The port and the device that a track plays on.
#[derive(Clone, Copy)]
pub(super) struct Used<'a> {
    /// 0 if none is stated.
    pub port: u8,
    pub device: Option<&'a [u8]>,
    /// Whether it sends anything.
    pub sends: bool,
    /// Whether it changes its port, and its device.
    pub several_ports: bool,
    pub several_devices: bool,
}

impl<'a> Used<'a> {
    pub fn of(events: &'a [Event]) -> Self {
        let (mut port, mut device) = (None, None);
        let (mut sends, mut several_ports, mut several_devices) = (false, false, false);
        for event in events {
            if let Some(new) = port_of(&event.what) {
                several_ports |=
                    port.is_some_and(|port| port != new) || (sends && port.is_none() && new != 0);
                port = port.or(Some(new));
            } else if let What::Text(TextKind::Device, name) = &event.what {
                several_devices |= device.is_some_and(|device| device != name.as_slice())
                    || (sends && device.is_none());
                device = device.or(Some(name.as_slice()));
            }
            sends |= is_sent(&event.what);
        }
        Self {
            port: port.unwrap_or(0),
            device,
            sends,
            several_ports,
            several_devices,
        }
    }

    /// Whether it has its device: it names one, or it has sent something to the one that is there.
    pub const fn is_bound(&self) -> bool {
        self.sends || self.device.is_some()
    }

    /// Whether another track can continue where this one ends. A track may change its port on the way, but not its device.
    pub fn goes_on_with(&self, next: &Used<'_>) -> bool {
        !(next.sends && self.is_bound())
            || (self.device == next.device && !self.several_devices && !next.several_devices)
    }
}

/// A track split by channel.
struct Split {
    /// What has no channel.
    rest: NewTrack,
    /// For each channel its events.
    channels: Vec<NewTrack>,
    changes: Vec<Change>,
}

fn split(track: usize, events: &[Event]) -> Result<Split, EditError> {
    let at = |event| At::Event(EventPlace { track, event });
    let mut ports = Ports::default();
    let mut slot = ports.slot(0)?;
    let (mut has_port, mut device) = (None, None);
    // For each channel of each port the number of its new track.
    let mut numbers: Vec<usize> = Vec::new();
    for (index, event) in events.iter().numbered() {
        if let Some(port) = port_of(&event.what) {
            slot = ports.slot(port)?;
            has_port = has_port.or(Some(index));
        }
        if device.is_none() && Opening::of(&event.what) == Some(Opening::Device) {
            device = Some((index, event));
        }
        if let What::Channel(message) = &event.what {
            *entry(
                &mut numbers,
                slot << 4 | usize::from(message.channel.get()),
                NONE,
            )? = 0;
        }
    }
    let end = end_of(events);
    let mut changes = Vec::new();
    let mut channels = Vec::new();
    for (index, number) in numbers
        .iter_mut()
        .numbered()
        .filter(|(_, number)| **number != NONE)
    {
        *number = channels.len();
        let mut new = NewTrack::default();
        if let (Some(from), Some(port)) = (has_port, ports.port(index >> 4)) {
            new.choose_port(0, port)?;
            mem::push(
                &mut changes,
                Change {
                    at: at(from),
                    kind: ChangeKind::StateWritten,
                },
            )?;
        }
        if let Some((from, device)) = device {
            new.add(
                copy_at(device, 0)?,
                Holds::default(),
                at(from),
                NoteStart::Free,
                &mut changes,
            )?;
            mem::push(
                &mut changes,
                Change {
                    at: at(from),
                    kind: ChangeKind::StateWritten,
                },
            )?;
        }
        mem::push(&mut channels, new)?;
    }

    let mut rest = NewTrack::default();
    let rows = rows(events, &mut ports, &numbers)?;
    let mut rows = rows.iter().peekable();
    let mut slot = ports.slot(0)?;
    let mut holds = Holds::default();
    // Where the parts of an open exclusive message go.
    let mut message = None;
    let mut order = Order::default();
    for (index, event) in events
        .iter()
        .numbered()
        .filter(|(_, event)| !is_end(&event.what))
    {
        if let Some(port) = port_of(&event.what) {
            slot = ports.slot(port)?;
        }
        let held = holds.step(&event.what);
        let number = |channel| number_of(&numbers, slot, channel);
        let to = match &event.what {
            What::Text(TextKind::Lyric, _) | What::NewLyric(_) => {
                // Each row ends behind the one before it, so this goes forward.
                rows.next_if(|row| row.last < index);
                rows.peek().and_then(|row| row.to)
            }
            What::Channel(message) => number(message.channel),
            What::Escape(_) => message.filter(|_| held.open),
            what if heeds_prefix(what) => held.prefix.and_then(number),
            what => prefix_of(what).and_then(number),
        };
        if matches!(event.what, What::SysEx(_)) {
            message = to;
        }
        // The rest is played first, and then one channel after the other.
        if (is_sent(&event.what) || is_text(&event.what) || is_key_signature(&event.what))
            && order.is_turned(event, to.map_or(0, |to| to.saturating_add(1)))
        {
            mem::push(
                &mut changes,
                Change {
                    at: at(index),
                    kind: ChangeKind::OrderChanged,
                },
            )?;
        }
        let list = to.and_then(|to| channels.get_mut(to)).unwrap_or(&mut rest);
        list.add(
            event.try_clone()?,
            held,
            at(index),
            NoteStart::Free,
            &mut changes,
        )?;
    }
    if !events.last().is_some_and(|last| is_end(&last.what)) {
        mem::push(
            &mut changes,
            Change {
                at: At::Track(track),
                kind: ChangeKind::EndOfTrackAdded,
            },
        )?;
    }
    for list in channels.iter_mut().chain([&mut rest]) {
        mem::push(
            &mut list.events,
            new_event(end, What::Meta(Meta::EndOfTrack))?,
        )?;
    }
    mem::sort_by_key(&mut changes, |change| change.at)?;
    Ok(Split {
        rest,
        channels,
        changes,
    })
}

/// The new track of a channel of the port with this number.
fn number_of(numbers: &[usize], slot: usize, channel: Channel) -> Option<usize> {
    let number = numbers.get(slot << 4 | usize::from(channel.get())).copied();
    number.filter(|number| *number != NONE)
}

/// Lyrics that must stay in this order in one track.
struct Row {
    /// The place of the last.
    last: usize,
    /// The new track of the only channel that is named among them. `None` if there is none, or several.
    to: Option<usize>,
    several: bool,
    tick: u64,
}

/// Puts each lyric with those of its tick, or all together if one of them has a bracket.
fn rows(events: &[Event], ports: &mut Ports, numbers: &[usize]) -> Result<Vec<Row>, OutOfMemory> {
    let is_one = has_brackets(events);
    let mut rows: Vec<Row> = Vec::new();
    let mut slot = ports.slot(0)?;
    let mut holds = Holds::default();
    for (index, event) in events.iter().numbered() {
        if let Some(port) = port_of(&event.what) {
            slot = ports.slot(port)?;
        }
        let held = holds.step(&event.what);
        if !matches!(
            event.what,
            What::Text(TextKind::Lyric, _) | What::NewLyric(_)
        ) {
            continue;
        }
        let (to, tick) = (
            held.prefix
                .and_then(|channel| number_of(numbers, slot, channel)),
            event.tick().at,
        );
        match rows.last_mut().filter(|row| is_one || row.tick == tick) {
            Some(row) => {
                row.several |= row.to.is_some() && to.is_some() && row.to != to;
                row.to = if row.several { None } else { row.to.or(to) };
                (row.last, row.tick) = (index, tick);
            }
            None => mem::push(
                &mut rows,
                Row {
                    last: index,
                    to,
                    several: false,
                    tick,
                },
            )?,
        }
    }
    Ok(rows)
}

/// Which of the new tracks have sent something at the present tick, while the events of the old one are gone through.
#[derive(Default)]
struct Order {
    tick: u64,
    /// One more than the number of the last such track, for exclusive messages and escapes, and for channel events.
    exclusive: usize,
    channel: usize,
    /// The same for texts, and for key signatures.
    text: usize,
    key: usize,
}

impl Order {
    /// Whether an event that goes into this track is now played before one of the same tick that it came after. Channel events of
    /// different channels do not count, since they do not affect each other. Texts and key signatures count each among themselves.
    fn is_turned(&mut self, event: &Event, track: usize) -> bool {
        if event.tick().at != self.tick {
            *self = Self {
                tick: event.tick().at,
                ..Self::default()
            };
        }
        let behind = track.saturating_add(1);
        if is_text(&event.what) {
            self.text = self.text.max(behind);
            return behind < self.text;
        }
        if is_key_signature(&event.what) {
            self.key = self.key.max(behind);
            return behind < self.key;
        }
        if matches!(event.what, What::Channel(_)) {
            self.channel = self.channel.max(behind);
            return behind < self.exclusive;
        }
        let last = self.exclusive.max(self.channel);
        self.exclusive = self.exclusive.max(behind);
        behind < last
    }
}
