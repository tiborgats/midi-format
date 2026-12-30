//! Where notes end once several tracks have become one group.

use alloc::vec::Vec;

use crate::{
    mem::{self, OutOfMemory},
    message::{ChannelKind, ChannelMessage},
    smf::write::EventPlace,
    value::{Group, U7},
};

/// The start or the end of a note.
#[derive(Clone, Copy)]
struct Mark {
    /// Group, channel and key.
    key: (u8, U7),
    /// How many messages came before it.
    order: usize,
    tick: u64,
    /// Where the note begins. `None` for an end.
    start: Option<EventPlace>,
    /// Of an end the release velocity.
    release: u16,
}

/// The release velocity of an end that has none.
pub(super) const NO_RELEASE: u16 = 0x8000;

/// How a note ends.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct End {
    pub tick: u64,
    /// The release velocity in 16 bits, as it is in the clip.
    pub release: u16,
}

/// A message that ends all notes of a group and channel, how many came before it, and its tick.
type Mode = (u8, usize, u64);

/// The notes of all groups in the order of sending.
#[derive(Default)]
pub(super) struct NoteMarks {
    marks: Vec<Mark>,
    modes: Vec<Mode>,
}

/// The first message after another one that ends all notes of the channel.
fn next_mode(modes: &[Mode], channel: u8, order: usize) -> Option<Mode> {
    let next = modes.get(modes.partition_point(|mode| (mode.0, mode.1) <= (channel, order)))?;
    (next.0 == channel).then_some(*next)
}

impl NoteMarks {
    /// Notes a message, if it begins or ends notes; `release` is the velocity of an end.
    pub fn take(
        &mut self, group: Group, message: ChannelMessage, tick: u64, place: EventPlace, release: u16,
    ) -> Result<(), OutOfMemory> {
        let channel = group.get() << 4 | message.channel.get();
        // At most the number of events in memory.
        let order = self.marks.len().saturating_add(self.modes.len());
        let (key, start) = match message.kind {
            ChannelKind::NoteOn { key, velocity } if velocity > U7::MIN => (key, Some(place)),
            ChannelKind::NoteOn { key, .. } | ChannelKind::NoteOff { key, .. } => (key, None),
            ChannelKind::Control { controller, .. } if matches!(controller.get(), 120 | 123..=127) => {
                return mem::push(&mut self.modes, (channel, order, tick));
            }
            _ => return Ok(()),
        };
        mem::push(&mut self.marks, Mark { key: (channel, key), order, tick, start, release })
    }

    /// How each note ends, sorted by the place of its start: the first start gets the first end. Without one, the note ends at the
    /// next message that ends all notes of the channel, and also there if its key begins again only after that message.
    pub fn ends(mut self) -> Result<Vec<(EventPlace, Option<End>)>, OutOfMemory> {
        mem::sort_by_key(&mut self.marks, |mark| mark.key)?;
        mem::sort_by_key(&mut self.modes, |mode| mode.0)?;
        let mut ends = Vec::new();
        let mut waiting = Waiting { notes: Vec::new(), ended: 0 };
        let mut last = None;
        for mark in &self.marks {
            if last != Some(mark.key) {
                if let Some((channel, _)) = last {
                    waiting.end_all(channel, &self.modes, &mut ends)?;
                }
                last = Some(mark.key);
            }
            let (channel, _) = mark.key;
            if let Some(place) = mark.start {
                // No such message stands between those that wait, so the next one is the same for all of them.
                let mode = waiting.last().and_then(|order| next_mode(&self.modes, channel, order));
                if mode.is_some_and(|(_, order, _)| order < mark.order) {
                    waiting.end_all(channel, &self.modes, &mut ends)?;
                }
                mem::push(&mut waiting.notes, (place, mark.order))?;
            } else if let Some(place) = waiting.next() {
                mem::push(&mut ends, (place, Some(End { tick: mark.tick, release: mark.release })))?;
            }
        }
        if let Some((channel, _)) = last {
            waiting.end_all(channel, &self.modes, &mut ends)?;
        }
        mem::sort_by_key(&mut ends, |(place, _)| *place)?;
        Ok(ends)
    }
}

/// The notes of one key that wait for their ends.
struct Waiting {
    /// Where each begins, and how many messages came before it.
    notes: Vec<(EventPlace, usize)>,
    /// So many of them, at the front, wait no longer.
    ended: usize,
}

impl Waiting {
    /// The order of the last one.
    fn last(&self) -> Option<usize> {
        self.notes.get(self.ended..)?.last().map(|(_, order)| *order)
    }

    /// Takes the first one.
    fn next(&mut self) -> Option<EventPlace> {
        let (place, _) = *self.notes.get(self.ended)?;
        self.ended = self.ended.saturating_add(1);
        Some(place)
    }

    /// Ends all at the next message that does so.
    fn end_all(&mut self, channel: u8, modes: &[Mode], ends: &mut Vec<(EventPlace, Option<End>)>) -> Result<(), OutOfMemory> {
        for (place, order) in self.notes.get(self.ended..).unwrap_or(&[]) {
            let end = next_mode(modes, channel, *order).map(|(_, _, tick)| End { tick, release: NO_RELEASE });
            mem::push(ends, (*place, end))?;
        }
        self.notes.clear();
        self.ended = 0;
        Ok(())
    }
}
