//! Which channels of the file become which channels of the clip, if the caller splits or joins them.

use alloc::vec::Vec;

use crate::{
    mem::{self, OutOfMemory},
    message::{ChannelKind, ChannelMessage},
    smf::write::{At, Change, ChangeKind},
    value::{Group, U7},
};

/// A channel of a port of the file.
#[derive(Clone, Copy, Default)]
struct InChannel {
    /// The groups that got messages of it, one bit for each.
    groups: u16,
    /// What controller 88 gave for the next note message.
    velocity_low: Option<U7>,
}

/// All channels of the file.
pub(super) struct Channels {
    /// 16 for each port, up to the last one that has sent something.
    channels: Vec<InChannel>,
    /// For each group the channels that have got something, one bit for each.
    taken: [u16; 16],
    /// For each port, up to the last one that plays, the groups that its channel messages go to, one bit for each.
    ports: Vec<u16>,
}

/// Sets one of 16 bits. Whether it was not set before.
fn set(bits: &mut u16, number: u8) -> bool {
    // The numbers of groups and channels have four bits.
    let before = core::mem::replace(bits, *bits | 1_u16.wrapping_shl(u32::from(number)));
    before != *bits
}

impl Channels {
    pub const fn new() -> Self {
        Self { channels: Vec::new(), taken: [0; 16], ports: Vec::new() }
    }

    /// Notes beforehand that a channel message of this port goes to this group.
    pub fn plays(&mut self, port: u8, group: Group) -> Result<(), OutOfMemory> {
        // Ends: a port has a number of 8 bits, so at 256 at most.
        for _ in self.ports.len()..usize::from(port).saturating_add(1) {
            mem::push(&mut self.ports, 0)?;
        }
        if let Some(groups) = self.ports.get_mut(usize::from(port)) {
            set(groups, group.get());
        }
        Ok(())
    }

    /// The groups that play the events on this port, one bit for each.
    pub fn groups(&self, port: u8) -> u16 {
        self.ports.get(usize::from(port)).copied().unwrap_or(0)
    }

    /// Notes where a message goes, and lists it if its channel is split or joined there. Gives the low bits that controller 88 has
    /// set in the file for the velocity of this message.
    pub fn take(
        &mut self, port: u8, message: ChannelMessage, group: Group, at: At, changes: &mut Vec<Change>,
    ) -> Result<Option<U7>, OutOfMemory> {
        let place = usize::from(port) << 4 | usize::from(message.channel.get());
        // Ends: the table grows by whole ports, of which there are 256, so to 4096 at most.
        for _ in self.channels.len()..(place | 15).saturating_add(1) {
            mem::push(&mut self.channels, InChannel::default())?;
        }
        let Some(channel) = self.channels.get_mut(place) else { return Ok(None) };
        let is_parted = channel.groups != 0;
        if set(&mut channel.groups, group.get()) {
            if is_parted {
                mem::push(changes, Change { at, kind: ChangeKind::ChannelParted(group) })?;
            }
            if let Some(taken) = self.taken.get_mut(usize::from(group.get()))
                && !set(taken, message.channel.get())
            {
                mem::push(changes, Change { at, kind: ChangeKind::ChannelJoined(group) })?;
            }
        }
        match message.kind {
            ChannelKind::Control { controller, value } if controller.get() == 88 => channel.velocity_low = Some(value),
            ChannelKind::NoteOn { .. } | ChannelKind::NoteOff { .. } => return Ok(channel.velocity_low.take()),
            _ => {}
        }
        Ok(None)
    }

    /// A System Reset came on this port: no controller waits any more.
    pub fn reset(&mut self, port: u8) {
        for channel in self.channels.iter_mut().skip(usize::from(port) << 4).take(16) {
            channel.velocity_low = None;
        }
    }
}
