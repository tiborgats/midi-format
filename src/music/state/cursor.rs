//! The states of all channels of a piece at a tick.

use alloc::vec::Vec;

use super::{ChannelState, Remark};
use crate::{
    mem::{self, OutOfMemory},
    message::ChannelMessage,
    music::{Events, Note, Spot, port_number, set},
    smf::{Tick, What},
    value::Channel,
};

/// The state of one channel on one port.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlacedState {
    /// The port, from 0. Tracks that name none play on port 0.
    pub port: u8,
    /// The channel on that port.
    pub channel: Channel,
    /// Its settings.
    pub state: ChannelState,
}

/// The states of all channels that have received a message. [`Cursor::states`] gives it.
#[derive(Debug, PartialEq, Eq)]
pub struct States {
    /// The place in `list` for each port and channel, up to the highest port that was met.
    index: Vec<Option<u16>>,
    list: Vec<PlacedState>,
}

impl States {
    const fn new() -> Self {
        Self {
            index: Vec::new(),
            list: Vec::new(),
        }
    }

    /// The state of one channel. `None` if it has received no message. A `port` of `None` means port 0.
    #[must_use]
    pub fn get(&self, port: Option<u8>, channel: Channel) -> Option<&ChannelState> {
        let number = self.index.get(place(port, channel)).copied().flatten()?;
        self.list
            .get(usize::from(number))
            .map(|placed| &placed.state)
    }

    /// All of them, in the order of their first messages.
    #[must_use]
    pub fn all(&self) -> &[PlacedState] {
        &self.list
    }

    /// Takes the next message of a port.
    fn apply(
        &mut self,
        port: Option<u8>,
        message: ChannelMessage,
    ) -> Result<Option<Remark>, OutOfMemory> {
        let place = place(port, message.channel);
        let number = match self.index.get(place).copied().flatten() {
            Some(number) => number,
            None => {
                // Ends: each round makes room for the 16 channels of one more port, of which there are at most 256.
                while self.index.len() <= place {
                    mem::extend(&mut self.index, &[None; 16])?;
                }
                let number = u16::try_from(self.list.len()).map_err(|_| OutOfMemory)?;
                mem::push(
                    &mut self.list,
                    PlacedState {
                        port: port.unwrap_or(0),
                        channel: message.channel,
                        state: ChannelState::new(),
                    },
                )?;
                set(&mut self.index, place, Some(number));
                number
            }
        };
        match self.list.get_mut(usize::from(number)) {
            Some(placed) => placed.state.apply(message),
            None => Ok(None),
        }
    }
}

fn place(port: Option<u8>, channel: Channel) -> usize {
    port_number(port) << 4 | usize::from(channel.get())
}

/// A [`Remark`], and the event that it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct PlacedRemark {
    /// What was unusual.
    pub remark: Remark,
    /// When the event happens.
    pub tick: Tick,
    /// The place of the event in the file.
    pub spot: Spot,
    /// The port of its track. `None` if the track names none.
    pub port: Option<u8>,
    /// Its channel.
    pub channel: Channel,
}

/// The state of every channel, and the sounding notes, at one tick. [`Music::state_at`](crate::music::Music::state_at) gives it.
///
/// [`Self::go_to`] moves it to a later tick. So the piece is read only once, however many ticks you ask for.
#[derive(Debug)]
pub struct Cursor<'a> {
    events: Events<'a>,
    notes: &'a [Note],
    tick: u64,
    states: States,
    /// The first of `notes` that was not looked at yet.
    next: usize,
    /// The notes that sounded when they were last asked for.
    open: Vec<usize>,
}

impl<'a> Cursor<'a> {
    /// A cursor before the first event.
    pub(in crate::music) const fn new(events: Events<'a>, notes: &'a [Note]) -> Self {
        Self {
            events,
            notes,
            tick: 0,
            states: States::new(),
            next: 0,
            open: Vec::new(),
        }
    }

    /// The tick for which it answers. All events of this tick have been applied.
    #[must_use]
    pub const fn tick(&self) -> u64 {
        self.tick
    }

    /// Moves on to a later tick and applies all events up to it, those at `tick` included. Returns `false` and does nothing if
    /// `tick` is before the present one: call [`Music::state_at`](crate::music::Music::state_at) again for that. After an error do not use
    /// the cursor any more.
    pub fn go_to(&mut self, tick: u64) -> Result<bool, OutOfMemory> {
        if tick < self.tick {
            return Ok(false);
        }
        self.follow(tick, |_| Ok(()))?;
        Ok(true)
    }

    /// The states of all channels. Events after End of Track and damaged messages are ignored, so the value before them stays.
    #[must_use]
    pub const fn states(&self) -> &States {
        &self.states
    }

    /// The notes that sound at this tick, in the order of their starts. A note that ends exactly here is not included. One without
    /// a known end is included from its start on. Notes from events after End of Track are included as in
    /// [`Notes::all`](crate::music::Notes::all), with [`Level::Uncertain`](crate::report::Level::Uncertain).
    pub fn sounding(&mut self) -> Result<impl Iterator<Item = &'a Note>, OutOfMemory> {
        let (notes, tick) = (self.notes, self.tick);
        let sounds = |note: &Note| note.end.is_none_or(|end| end.tick.at > tick);
        self.open
            .retain(|number| notes.get(*number).is_some_and(sounds));
        // Ends: each round goes on by a note.
        while let Some(note) = notes.get(self.next).filter(|note| note.start.at <= tick) {
            if sounds(note) {
                mem::push(&mut self.open, self.next)?;
            }
            // At most the number of notes.
            self.next = self.next.saturating_add(1);
        }
        Ok(self
            .open
            .iter()
            .filter_map(move |number| notes.get(*number)))
    }

    /// Takes all events up to a tick, and gives every remark to `tell`.
    pub(in crate::music) fn follow(
        &mut self,
        tick: u64,
        mut tell: impl FnMut(PlacedRemark) -> Result<(), OutOfMemory>,
    ) -> Result<(), OutOfMemory> {
        self.tick = tick;
        // Ends: each round takes an event, or leaves.
        while self.events.next_tick().is_some_and(|at| at <= tick) {
            let Some(timed) = self.events.next() else {
                break;
            };
            let What::Channel(message) = timed.event.what else {
                continue;
            };
            if timed.after_end {
                continue;
            }
            if let Some(remark) = self.states.apply(timed.port, message)? {
                let (tick, spot, port, channel) =
                    (timed.tick, timed.spot, timed.port, message.channel);
                tell(PlacedRemark {
                    remark,
                    tick,
                    spot,
                    port,
                    channel,
                })?;
            }
        }
        Ok(())
    }
}
