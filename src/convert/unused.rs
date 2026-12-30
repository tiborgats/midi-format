//! Controllers that are only a part of a later message, for as long as no message has used them.

use alloc::vec::Vec;

use crate::{
    mem::{self, OutOfMemory},
    message::{ChannelKind, ChannelMessage},
    smf::write::{At, Change, ChangeKind},
    value::{Group, U7},
};

/// One half of the number of a parameter.
#[derive(Clone, Copy, Default)]
struct Half {
    /// Where it came from, until something uses it.
    unused: Option<At>,
    /// Whether it is 127. Two of them are the null, which chooses nothing.
    is_null: bool,
}

/// What waits on one channel.
#[derive(Clone, Copy, Default)]
struct InChannel {
    bank_high: Option<At>,
    bank_low: Option<At>,
    velocity_low: Option<At>,
    /// Low and high half, as controllers 98 and 99.
    other: [Half; 2],
    /// Low and high half, as controllers 100 and 101.
    registered: [Half; 2],
    /// Whether the last number was that of a registered parameter.
    is_registered: bool,
}

/// Banks, numbers of parameters and controllers 88 that nothing has used yet.
pub(super) struct Unused {
    /// 16 for each group, up to the last one that has sent a controller of these.
    channels: Vec<InChannel>,
}

fn list(changes: &mut Vec<Change>, unused: Option<At>) -> Result<(), OutOfMemory> {
    unused.map_or(Ok(()), |at| {
        mem::push(
            changes,
            Change {
                at,
                kind: ChangeKind::NotCarried,
            },
        )
    })
}

impl InChannel {
    fn list_all(&mut self, changes: &mut Vec<Change>) -> Result<(), OutOfMemory> {
        let Self {
            bank_high,
            bank_low,
            velocity_low,
            other: [a, b],
            registered: [c, d],
            ..
        } = core::mem::take(self);
        for unused in [
            bank_high,
            bank_low,
            velocity_low,
            a.unused,
            b.unused,
            c.unused,
            d.unused,
        ] {
            list(changes, unused)?;
        }
        Ok(())
    }
}

impl Unused {
    pub const fn new() -> Self {
        Self {
            channels: Vec::new(),
        }
    }

    /// Notes a message that was translated, and lists what it replaces and nothing has used. `is_whole` says that nothing of the
    /// message was lost: a value without a parameter uses no number.
    pub fn take(
        &mut self,
        group: Group,
        message: ChannelMessage,
        at: At,
        is_whole: bool,
        changes: &mut Vec<Change>,
    ) -> Result<(), OutOfMemory> {
        let place = usize::from(group.get() << 4 | message.channel.get());
        if matches!(message.kind, ChannelKind::Control { .. }) {
            // Ends: the table grows by whole groups, of which there are 16, so to 256 at most.
            for _ in self.channels.len()..(place | 15).saturating_add(1) {
                mem::push(&mut self.channels, InChannel::default())?;
            }
        }
        // In a group without any nothing waits.
        let Some(channel) = self.channels.get_mut(place) else {
            return Ok(());
        };
        let (controller, value) = match message.kind {
            ChannelKind::Control { controller, value } => (controller.get(), value),
            ChannelKind::Program { .. } => {
                (channel.bank_high, channel.bank_low) = (None, None);
                return Ok(());
            }
            // It ends the note, and the 88 before it says nothing.
            ChannelKind::NoteOn {
                velocity: U7::MIN, ..
            } => return list(changes, channel.velocity_low.take()),
            ChannelKind::NoteOn { .. } | ChannelKind::NoteOff { .. } => {
                channel.velocity_low = None;
                return Ok(());
            }
            _ => return Ok(()),
        };
        match controller {
            0 => list(changes, channel.bank_high.replace(at)),
            32 => list(changes, channel.bank_low.replace(at)),
            88 => list(changes, channel.velocity_low.replace(at)),
            98..=101 => {
                channel.is_registered = controller >= 100;
                let halves = if channel.is_registered {
                    &mut channel.registered
                } else {
                    &mut channel.other
                };
                let [low, high] = halves;
                let half = if matches!(controller, 98 | 100) {
                    low
                } else {
                    high
                };
                let before = core::mem::replace(
                    half,
                    Half {
                        unused: Some(at),
                        is_null: value == U7::MAX,
                    },
                );
                if halves.iter().all(|half| half.is_null) {
                    for half in halves {
                        half.unused = None;
                    }
                }
                list(changes, before.unused)
            }
            6 | 38 | 96 | 97 if is_whole => {
                for half in if channel.is_registered {
                    &mut channel.registered
                } else {
                    &mut channel.other
                } {
                    half.unused = None;
                }
                Ok(())
            }
            // Reset All Controllers resets RPN/NRPN choice to Null (7F/7F) in ToMidi2.
            121 => {
                for half in channel.registered.iter_mut().chain(&mut channel.other) {
                    list(changes, half.unused.take())?;
                    half.is_null = true;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Lists all that still waits in a group, which is reset now.
    pub fn reset(&mut self, group: Group, changes: &mut Vec<Change>) -> Result<(), OutOfMemory> {
        for channel in self
            .channels
            .iter_mut()
            .skip(usize::from(group.get() << 4))
            .take(16)
        {
            channel.list_all(changes)?;
        }
        Ok(())
    }

    /// Lists all that nothing has used until the end.
    pub fn end(&mut self, changes: &mut Vec<Change>) -> Result<(), OutOfMemory> {
        for channel in &mut self.channels {
            channel.list_all(changes)?;
        }
        Ok(())
    }
}
