//! The key signatures of several tracks that become those of one group.

use alloc::vec::Vec;

use crate::{
    mem::{self, OutOfMemory},
    numbered::Numbering,
    smf::{
        KeySignature,
        write::{At, Change, ChangeKind, EventPlace},
    },
    value::{Channel, Group},
};

/// A key signature that was sent.
#[derive(Clone, Copy)]
struct Stated {
    /// The group, and the channel or 16 for all of them.
    address: (u8, u8),
    tick: u64,
    key: KeySignature,
    place: EventPlace,
}

/// All of them in the order of sending.
#[derive(Default)]
pub(super) struct Keys(Vec<Stated>);

/// The number of a key, below 30. One of another number of sharps is no right one and was not sent.
fn number(key: KeySignature) -> usize {
    usize::from(key.sharps.wrapping_add(7).cast_unsigned()) << 1 | usize::from(key.minor)
}

impl Keys {
    pub fn take(
        &mut self, group: Group, channel: Option<Channel>, tick: u64, key: KeySignature, place: EventPlace,
    ) -> Result<(), OutOfMemory> {
        let address = (group.get(), channel.map_or(16, Channel::get));
        mem::push(&mut self.0, Stated { address, tick, key, place })
    }

    /// Lists each that applies at the end of its tick, while another track with the same address has another one.
    pub fn list(mut self, tracks: usize, changes: &mut Vec<Change>) -> Result<(), OutOfMemory> {
        if self.0.is_empty() {
            return Ok(());
        }
        mem::sort_by_key(&mut self.0, |stated| stated.address)?;
        // The key of each track, and the address for which it was stated.
        let mut keys: Vec<Option<((u8, u8), KeySignature)>> = Vec::new();
        mem::reserve_exact(&mut keys, tracks)?;
        // Ends: at the number of tracks in memory.
        for _ in 0..tracks {
            mem::push(&mut keys, None)?;
        }
        // How many tracks have a key at this address, and how many each of the 30.
        let (mut all, mut having) = (0_usize, [0_usize; 30]);
        let mut last = None;
        for (at, stated) in self.0.iter().numbered() {
            let Stated { address, tick, key, place } = *stated;
            if last.replace(address) != Some(address) {
                (all, having) = (0, [0; 30]);
            }
            let Some(own) = keys.get_mut(place.track) else { continue };
            let before = own.replace((address, key)).filter(|(before, _)| *before == address);
            // Both numbers are at most that of the tracks, and what is taken away was added before.
            match before.and_then(|(_, before)| having.get_mut(number(before))) {
                Some(having) => *having = having.saturating_sub(1),
                None => all = all.saturating_add(1),
            }
            let Some(same) = having.get_mut(number(key)) else { continue };
            *same = same.saturating_add(1);
            let next = self.0.get(at.saturating_add(1));
            if *same < all && next.is_none_or(|next| (next.address, next.tick) != (address, tick)) {
                mem::push(changes, Change { at: At::Event(place), kind: ChangeKind::KeySignatureForAll })?;
            }
        }
        Ok(())
    }
}
