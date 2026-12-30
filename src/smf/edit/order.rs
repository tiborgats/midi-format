//! Events of several tracks that come to the same tick by an edit, and so into another order.

use alloc::vec::Vec;

use super::{is_key_signature, is_text, meter_of, tempo_of};
use crate::{
    mem::{self, OutOfMemory},
    numbered::Numbering,
    smf::{
        Format, Smf, What,
        pairs::port_of,
        write::{At, Change, ChangeKind, EventPlace},
    },
};

/// The channels that an event reaches, each with its port as one number: an exclusive message reaches all of its port.
pub(super) fn channels_of(port: u8, what: &What) -> core::ops::Range<usize> {
    let first = usize::from(port) << 4;
    match what {
        What::Channel(message) => {
            let channel = first | usize::from(message.channel.get());
            channel..channel.saturating_add(1)
        }
        What::SysEx(_) | What::Escape(_) => first..first.saturating_add(16),
        _ => 0..0,
    }
}

/// An event whose place among others of its kind matters.
#[derive(Clone, Copy)]
struct Landed {
    /// Its new tick.
    tick: u64,
    /// The port on which it is sent, or a number above all ports for a tempo, a time signature, a key signature and a text.
    kind: u16,
    place: EventPlace,
    old: u64,
    /// The channel of its port. `None`: all of them, as for what has no channel.
    channel: Option<u8>,
}

impl Landed {
    /// `None` if it does not matter where among the others the event is played.
    fn of(what: &What, port: u8, place: EventPlace, old: u64, tick: u64) -> Option<Self> {
        let (kind, channel) = match what {
            What::Channel(message) => (u16::from(port), Some(message.channel.get())),
            What::SysEx(_) | What::Escape(_) => (u16::from(port), None),
            what if tempo_of(what).is_some() => (0x100, None),
            what if meter_of(what).is_some() => (0x101, None),
            what if is_key_signature(what) => (0x102, None),
            what if is_text(what) => (0x103, None),
            _ => return None,
        };
        Some(Self { tick, kind, place, old, channel })
    }
}

/// Lists each event that is now played before one of a later track that it came after, because both are now at the same tick.
///
/// `to` gives the new tick for an old one. It must keep the order of the ticks; from the first `None` on nothing is looked at. The
/// events of each track must be in order. In format 2 no two tracks are played together, so there nothing is listed.
pub(super) fn list_turned(smf: &Smf, to: impl Fn(u64) -> Option<u64>, changes: &mut Vec<Change>) -> Result<(), OutOfMemory> {
    if smf.format == Format::Patterns || smf.tracks.len() < 2 {
        return Ok(());
    }
    let mut landed = Vec::new();
    for (track, content) in smf.tracks.iter().numbered() {
        let mut port = 0;
        for (event, content) in content.events.iter().numbered() {
            let old = content.tick().at;
            let Some(tick) = to(old) else { break };
            port = port_of(&content.what).unwrap_or(port);
            if let Some(one) = Landed::of(&content.what, port, EventPlace { track, event }, old, tick) {
                mem::push(&mut landed, one)?;
            }
        }
    }
    mem::sort_by_key(&mut landed, |one| (one.tick, one.kind, one.place))?;
    list_these(&landed, changes)
}

/// The same for the sorted events.
fn list_these(landed: &[Landed], changes: &mut Vec<Change>) -> Result<(), OutOfMemory> {
    // From the last track to the first. Within a track backwards too, so that no event meets an earlier one of its own track.
    let mut earliest = [u64::MAX; 16];
    let mut here = None;
    for one in landed.iter().rev() {
        let at = (one.tick, one.kind);
        if here.replace(at) != Some(at) {
            earliest = [u64::MAX; 16];
        }
        let mut is_turned = false;
        for (channel, earliest) in (0..16_u8).zip(&mut earliest) {
            if one.channel.is_none_or(|own| own == channel) {
                is_turned |= *earliest < one.old;
                *earliest = one.old.min(*earliest);
            }
        }
        if is_turned {
            mem::push(changes, Change { at: At::Event(one.place), kind: ChangeKind::OrderChanged })?;
        }
    }
    Ok(())
}
