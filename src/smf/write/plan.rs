//! What the format cannot hold as it is, found before the first byte is written: what has to be changed, and what is refused.

use alloc::vec::Vec;

use super::{
    At, Change, ChangeKind, EventPlace, LONGEST, LeftOut, MOST_TRACKS, Opening, Refusal, Why,
    division_is_possible, is_chunk_name, is_end, is_sent, length,
};
use crate::{
    mem::{self, OutOfMemory},
    numbered::Numbering,
    report::Level,
    smf::{
        Format, Meta, Smf, Track, What,
        event::{has_status_inside, is_closed},
        meta,
        pairs::{self, Spot},
        texts::TextPlan,
    },
    text::code_set,
    value::ordered,
};

/// Which of the opening events are at the start of a track already.
#[derive(Clone, Copy, Default)]
struct Taken {
    number: bool,
    copyright: bool,
    name: bool,
    offset: bool,
    device: bool,
}

impl Taken {
    const fn entry(&mut self, opening: Opening) -> &mut bool {
        match opening {
            Opening::Number => &mut self.number,
            Opening::Copyright => &mut self.copyright,
            Opening::Name => &mut self.name,
            Opening::Offset => &mut self.offset,
            Opening::Device => &mut self.device,
        }
    }
}

/// An event that is written at the start of a track. The order is that of writing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct AtStart {
    pub track: usize,
    /// The copyright comes before all others.
    pub no_copyright: bool,
    pub from: EventPlace,
}

ordered!(AtStart, |one| (one.track, one.no_copyright, one.from));

/// A tempo or a time signature.
#[derive(Clone, Copy)]
struct Beat {
    spot: Spot,
    is_meter: bool,
}

/// What differs between the [`Smf`] and the file, and what is refused.
#[derive(Default)]
pub(in crate::smf) struct Plan {
    pub refusals: Vec<Refusal>,
    pub changes: Vec<Change>,
    /// Events that are not written at their place. [`Plan::sort`] sorts this and the lists below.
    pub gone: Vec<EventPlace>,
    /// Events that are written at the start of a track instead.
    pub(super) at_start: Vec<AtStart>,
    /// Tempos and time signatures that go into the first track, in the order of playing.
    pub(super) into_first: Vec<Spot>,
    /// Exclusive events that get the missing `F7`. They are found in the order of the file.
    pub(super) closed: Vec<EventPlace>,
    pub texts: TextPlan,
}

impl Plan {
    pub fn sort(&mut self) -> Result<(), OutOfMemory> {
        mem::sort_by_key(&mut self.gone, |place| *place)?;
        mem::sort_by_key(&mut self.at_start, |one| *one)?;
        mem::sort_by_key(&mut self.into_first, |spot| *spot)
    }

    pub fn refuse(&mut self, at: At, why: Why) -> Result<(), OutOfMemory> {
        mem::push(&mut self.refusals, Refusal { at, why })
    }

    pub fn change(&mut self, at: At, kind: ChangeKind) -> Result<(), OutOfMemory> {
        mem::push(&mut self.changes, Change { at, kind })
    }

    /// All events before End of Track, and those after it. Gives whether one of the first ends all notes of its channel, which
    /// [`Self::look_at_notes`] has to know.
    pub fn look_at_events(&mut self, smf: &Smf) -> Result<bool, OutOfMemory> {
        let mut first = Taken::default();
        let mut beats = Vec::new();
        let mut modes = false;
        for (track, content) in smf.tracks.iter().numbered() {
            modes |= self.look_at_track(smf.format, track, content, &mut first, &mut beats)?;
            if smf.format == Format::Patterns {
                self.settle_beats(&mut beats, false)?;
            }
        }
        self.settle_beats(&mut beats, true)?;
        Ok(modes)
    }

    /// Refuses the notes without an end. `modes` is what [`Self::look_at_events`] gave.
    pub fn look_at_notes(&mut self, smf: &Smf, modes: bool) -> Result<(), OutOfMemory> {
        for start in pairs::open_notes_with(smf, modes)? {
            self.refuse(At::Event(start.place), Why::NoteWithoutEnd)?;
        }
        Ok(())
    }

    /// The header, the chunks and the blocks of a RIFF file.
    pub fn look_at_file(&mut self, smf: &Smf) -> Result<(), OutOfMemory> {
        match smf.format {
            Format::Single if smf.tracks.len() > 1 => {
                self.change(At::File, ChangeKind::BecameFormat1)?
            }
            Format::Other(_) => self.refuse(At::File, Why::FormatUnknown)?,
            Format::Single | Format::Together | Format::Patterns => {}
        }
        if !division_is_possible(smf.division) {
            self.refuse(At::File, Why::DivisionUnknown)?;
        }
        if smf.tracks.is_empty() {
            self.refuse(At::File, Why::NoTrack)?;
        }
        if smf.tracks.len() > MOST_TRACKS {
            self.refuse(At::File, Why::TooManyTracks)?;
        }
        if !smf.header_surplus.is_empty() {
            self.change(At::File, ChangeKind::SurplusLeftOut)?;
        }
        let mut passed = 0;
        for (index, chunk) in smf.chunks.iter().numbered() {
            if !is_chunk_name(chunk.name) || matches!(&chunk.name, b"MThd" | b"MTrk") {
                self.refuse(At::Chunk(index), Why::ChunkName)?;
            }
            if u32::try_from(chunk.bytes.len()).is_err() {
                self.refuse(At::Chunk(index), Why::TooLong)?;
            }
            // Never before a chunk that stands before it in the list, never behind the end.
            let wished = usize::try_from(chunk.after_tracks).unwrap_or(usize::MAX);
            passed = wished.max(passed).min(smf.tracks.len());
            if passed != wished {
                self.change(At::Chunk(index), ChangeKind::OrderChanged)?;
            }
        }
        let mut others = false;
        for (index, block) in smf.riff.iter().flatten().numbered() {
            if !is_chunk_name(block.name) || matches!(&block.name, b"data" | b"MThd" | b"MTrk") {
                self.refuse(At::RiffBlock(index), Why::ChunkName)?;
            }
            if u32::try_from(block.bytes.len()).is_err() {
                self.refuse(At::RiffBlock(index), Why::TooLong)?;
            }
            if &block.name != b"vers" {
                others = true;
            } else if others {
                self.change(At::RiffBlock(index), ChangeKind::OrderChanged)?;
            }
        }
        Ok(())
    }

    /// One pass over a track. Gives whether one of its events ends all notes of a channel.
    fn look_at_track(
        &mut self,
        format: Format,
        track: usize,
        content: &Track,
        first: &mut Taken,
        beats: &mut Vec<Beat>,
    ) -> Result<bool, OutOfMemory> {
        let mut here = Taken::default();
        let mut latest = 0;
        let mut ended = false;
        // Whether something was sent, and whether all events so far were copyrights.
        let (mut sent, mut only_copyrights) = (false, true);
        let mut message = Message::default();
        let (mut modes, mut has_uncertain) = (false, false);
        for (index, event) in content.events.iter().numbered() {
            let place = EventPlace {
                track,
                event: index,
            };
            let at = At::Event(place);
            let tick = event.tick();
            if tick.at < latest {
                self.refuse(at, Why::OutOfOrder)?;
            }
            latest = latest.max(tick.at);
            if event.level() >= Level::Uncertain || !tick.certain {
                has_uncertain = true;
                self.refuse(at, Why::Uncertain)?;
            }
            if let Err(why) = check(&event.what) {
                self.refuse(at, why)?;
            }
            if matches!(&event.what, What::MetaLonger(_, surplus) if !surplus.is_empty()) {
                self.change(at, ChangeKind::SurplusLeftOut)?;
            }
            if is_end(&event.what) {
                if ended {
                    self.change(at, ChangeKind::LeftOut(LeftOut::SecondEndOfTrack))?;
                }
                ended = true;
                continue;
            }
            if ended {
                self.refuse(at, Why::BehindEndOfTrack)?;
            }

            let spot = Spot {
                tick: tick.at,
                place,
            };
            match event.what.meta() {
                Some(Meta::Tempo(_)) => mem::push(
                    beats,
                    Beat {
                        spot,
                        is_meter: false,
                    },
                )?,
                Some(Meta::TimeSignature(_)) => mem::push(
                    beats,
                    Beat {
                        spot,
                        is_meter: true,
                    },
                )?,
                _ => {}
            }
            self.follow_message(&mut message, content, place, &event.what)?;
            sent |= is_sent(&event.what);
            modes |= matches!(&event.what, What::Channel(message) if pairs::ends_all(message.kind));

            let opening = Opening::of(&event.what);
            if let Some(opening) = opening {
                let to = if opening.in_first_track(format) {
                    0
                } else {
                    track
                };
                let there = if to == 0 { &mut *first } else { &mut here };
                let taken = there.entry(opening);
                let stands_right = to == track && !sent && tick.at == 0;
                let is_copyright = opening == Opening::Copyright;
                // Of device names a track has one, wherever the second stands (RP-019).
                if *taken && (!stands_right || opening == Opening::Device) {
                    self.refuse(at, Why::Misplaced)?;
                } else if !stands_right || is_copyright {
                    // All copyrights go through this list, so that they keep their order.
                    mem::push(&mut self.gone, place)?;
                    mem::push(
                        &mut self.at_start,
                        AtStart {
                            track: to,
                            no_copyright: !is_copyright,
                            from: place,
                        },
                    )?;
                    if !stands_right || !only_copyrights {
                        self.change(at, ChangeKind::Moved { track: to, tick: 0 })?;
                    }
                }
                *taken = true;
            }
            only_copyrights &= opening == Some(Opening::Copyright);
        }
        self.close(&mut message, track, content)?;
        if content.found >= Level::Uncertain && !has_uncertain {
            self.refuse(At::Track(track), Why::Uncertain)?;
        }
        if !ended {
            self.change(At::Track(track), ChangeKind::EndOfTrackAdded)?;
        }
        for (index, event) in content.after_end.iter().numbered() {
            let at = At::AfterEnd(EventPlace {
                track,
                event: index,
            });
            if is_end(&event.what) {
                self.change(at, ChangeKind::LeftOut(LeftOut::SecondEndOfTrack))?;
            } else {
                self.refuse(at, Why::BehindEndOfTrack)?;
            }
        }
        Ok(modes)
    }

    /// Follows the parts of a System Exclusive message.
    fn follow_message(
        &mut self,
        message: &mut Message,
        content: &Track,
        place: EventPlace,
        what: &What,
    ) -> Result<(), OutOfMemory> {
        let last_part = |bytes: &[u8]| {
            if is_closed(bytes) {
                None
            } else {
                Some(place.event)
            }
        };
        match what {
            What::SysEx(bytes) => {
                self.close(message, place.track, content)?;
                *message = Message {
                    last_part: last_part(bytes),
                    interrupted: false,
                };
            }
            What::Escape(bytes) => {
                let Some(before) = message.last_part else {
                    return Ok(());
                };
                if has_status_inside(bytes) {
                    self.refuse(At::Event(place), Why::StatusInSysEx)?;
                }
                if message.interrupted {
                    // Each stretch between two parts is looked at once.
                    let events = content
                        .events
                        .iter()
                        .numbered()
                        .take(place.event)
                        .skip(before);
                    for (event, _) in
                        events.filter(|(_, event)| matches!(event.what, What::Channel(_)))
                    {
                        self.refuse(
                            At::Event(EventPlace {
                                track: place.track,
                                event,
                            }),
                            Why::SysExInterrupted,
                        )?;
                    }
                }
                *message = Message {
                    last_part: last_part(bytes),
                    interrupted: false,
                };
            }
            What::Channel(_) => message.interrupted = message.last_part.is_some(),
            // Meta events may stand between the parts.
            What::Meta(_)
            | What::MetaLonger(..)
            | What::Text(..)
            | What::NewLyric(_)
            | What::Sequencer(_)
            | What::UnknownMeta(..)
            | What::Damaged(..) => {}
        }
        Ok(())
    }

    /// Ends a message that is still open at its last part.
    fn close(
        &mut self,
        message: &mut Message,
        track: usize,
        content: &Track,
    ) -> Result<(), OutOfMemory> {
        let Some(event) = message.last_part.take() else {
            return Ok(());
        };
        let place = EventPlace { track, event };
        if let Some(What::SysEx(bytes) | What::Escape(bytes)) =
            content.events.get(event).map(|event| &event.what)
            && length(bytes) >= u64::from(LONGEST)
        {
            self.refuse(At::Event(place), Why::TooLong)?;
        }
        mem::push(&mut self.closed, place)?;
        self.change(At::Event(place), ChangeKind::SysExClosed)
    }

    /// Finds which tempo and which time signature apply at each tick, and which go into the first track.
    fn settle_beats(&mut self, beats: &mut Vec<Beat>, into_first: bool) -> Result<(), OutOfMemory> {
        mem::sort_by_key(beats, |beat| beat.spot)?;
        // Backwards: the last one at a tick is met first, and counts.
        let (mut tempo, mut meter) = (None, None);
        for Beat { spot, is_meter } in beats.iter().copied().rev() {
            let counts = if is_meter { &mut meter } else { &mut tempo };
            let at = At::Event(spot.place);
            if *counts == Some(spot.tick) {
                mem::push(&mut self.gone, spot.place)?;
                self.change(at, ChangeKind::LeftOut(LeftOut::Overridden))?;
            } else if into_first && spot.place.track > 0 {
                mem::push(&mut self.gone, spot.place)?;
                mem::push(&mut self.into_first, spot)?;
                self.change(
                    at,
                    ChangeKind::Moved {
                        track: 0,
                        tick: spot.tick,
                    },
                )?;
            }
            *counts = Some(spot.tick);
        }
        beats.clear();
        Ok(())
    }
}

/// A System Exclusive message in parts, while its end has not come.
#[derive(Default)]
struct Message {
    /// The index of its last part in the track. `None` if no message is open.
    last_part: Option<usize>,
    /// Whether a channel event comes after that part.
    interrupted: bool,
}

/// Whether the format can hold the values and the length of an event.
pub(in crate::smf) fn check(what: &What) -> Result<(), Why> {
    let bytes: &[u8] = match what {
        What::Channel(_) => return Ok(()),
        What::Damaged(reason, _) => return Err(Why::Damaged(*reason)),
        What::Meta(meta) | What::MetaLonger(meta, _) => {
            return if meta::is_possible(*meta) {
                Ok(())
            } else {
                Err(Why::Impossible)
            };
        }
        What::SysEx(bytes) => {
            if has_status_inside(bytes) {
                return Err(Why::StatusInSysEx);
            }
            bytes
        }
        What::Escape(bytes) => bytes,
        What::Text(kind, bytes) => {
            if meta::text_type(*kind).is_none() {
                return Err(Why::Impossible);
            }
            bytes
        }
        What::NewLyric(text) => return check_new_lyric(text),
        What::Sequencer(bytes) => {
            if !meta::holds_maker(bytes) {
                return Err(Why::Impossible);
            }
            bytes
        }
        What::UnknownMeta(kind, bytes) => {
            if !meta::is_unknown(*kind) {
                return Err(Why::Impossible);
            }
            bytes
        }
    };
    if length(bytes) > u64::from(LONGEST) {
        Err(Why::TooLong)
    } else {
        Ok(())
    }
}

/// The same for a lyric as characters. Its encoding is not checked here, since that depends on all lyrics.
pub(in crate::smf) fn check_new_lyric(text: &str) -> Result<(), Why> {
    if code_set(text.as_bytes()).is_some() {
        return Err(Why::Impossible);
    }
    if length(text.as_bytes()) > u64::from(LONGEST) {
        Err(Why::TooLong)
    } else {
        Ok(())
    }
}
