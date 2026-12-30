//! Remembers what was sent and not ended yet.

use crate::{
    message::{
        channel::{ChannelKind, ChannelMessage},
        packet::{Attribute, Voice2, Voice2Kind},
    },
    value::{Channel, Group, U7},
};

/// Remembers which notes sound and which pedals are down, so that you can end them when playback stops or jumps, or when the
/// connection is lost.
///
/// Pass every message that you send to [`Sounding::sent`]. To silence the receiver, send what [`Sounding::end_all`] gives.
///
/// - It covers 16 channels. For MIDI 2.0 packets use one for each group.
/// - A key that was started twice is ended twice. At most 65,535 open notes are counted for each key.
/// - Controllers 120 to 127, such as All Notes Off, end nothing here, because a receiver may ignore them. A Note Off too many
///   does no harm.
/// - It has a fixed size, a little over 4 KiB.
///
/// ```
/// use midi_format::{live::Sounding, message::{ChannelKind, ChannelMessage}, value::{Channel, U7}};
///
/// let mut sounding = Sounding::new();
/// const KEY: U7 = U7::new(60).unwrap();
/// const VELOCITY: U7 = U7::new(64).unwrap();
/// let note = ChannelKind::NoteOn { key: KEY, velocity: VELOCITY };
/// sounding.sent(ChannelMessage { channel: Channel::MIN, kind: note });
///
/// // The user presses stop: end what still sounds.
/// let mut bytes = Vec::new();
/// sounding.end_all(|still| bytes.extend_from_slice(still.message().to_bytes().as_slice()));
/// assert_eq!(bytes, [0x90, 60, 0]);
/// assert!(sounding.is_silent());
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct Sounding {
    notes: [[u16; 128]; 16],
    /// How many notes sound on each channel: the sum of its row, at most 128 times 65,535.
    open: [u32; 16],
    /// For each channel the bits of the pedals that are down.
    pedals: [u8; 16],
}

/// Damper, sostenuto, soft pedal and hold 2. The switches 65 (portamento) and 68 (legato) are left out: they neither hold nor
/// change a sounding note.
const PEDALS: [U7; 4] = [U7::low_bits(64), U7::low_bits(66), U7::low_bits(67), U7::low_bits(69)];

/// A note or a pedal that was sent and must be ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Still {
    /// A note.
    Note {
        /// Its channel.
        channel: Channel,
        /// Its key.
        key: U7,
    },
    /// A pedal that is not fully up.
    Pedal {
        /// Its channel.
        channel: Channel,
        /// Its controller number: 64 (damper), 66 (sostenuto), 67 (soft pedal) or 69 (hold 2).
        controller: U7,
    },
}

impl Still {
    /// The MIDI 1.0 message that ends it. For a pedal this is the value 0; for a note it is a Note On with velocity 0, because
    /// a Note Off would state a release velocity, and none is known.
    #[must_use]
    pub const fn message(self) -> ChannelMessage {
        match self {
            Self::Note { channel, key } => ChannelMessage { channel, kind: ChannelKind::NoteOn { key, velocity: U7::MIN } },
            Self::Pedal { channel, controller } => {
                ChannelMessage { channel, kind: ChannelKind::Control { controller, value: U7::MIN } }
            }
        }
    }

    /// The MIDI 2.0 message that ends it. For a pedal this is the value 0; for a note it is a Note Off with the middle velocity
    /// (32768 of 65535), because the real one is not known.
    #[must_use]
    pub const fn voice2(self, group: Group) -> Voice2 {
        let (channel, kind) = match self {
            Self::Note { channel, key } => (channel, Voice2Kind::NoteOff { key, velocity: 0x8000, attribute: Attribute::None }),
            Self::Pedal { channel, controller } => (channel, Voice2Kind::Control { controller, value: 0 }),
        };
        Voice2 { group, channel, kind }
    }
}

impl Default for Sounding {
    fn default() -> Self {
        Self::new()
    }
}

impl Sounding {
    /// Nothing sounds and no pedal is down.
    #[must_use]
    pub const fn new() -> Self {
        Self { notes: [[0; 128]; 16], open: [0; 16], pedals: [0; 16] }
    }

    /// Records a message that you have sent.
    pub fn sent(&mut self, message: ChannelMessage) {
        let channel = message.channel;
        match message.kind {
            ChannelKind::NoteOn { key, .. } | ChannelKind::NoteOff { key, .. } => self.note(channel, key, message.is_note_start()),
            ChannelKind::Control { controller, value } => self.pedal(channel, controller, value != U7::MIN),
            _ => {}
        }
    }

    /// Records a MIDI 2.0 message that you have sent. Its group is ignored: use one `Sounding` for each group.
    pub fn sent_voice2(&mut self, message: Voice2) {
        let channel = message.channel;
        match message.kind {
            Voice2Kind::NoteOn { key, .. } => self.note(channel, key, true),
            Voice2Kind::NoteOff { key, .. } => self.note(channel, key, false),
            Voice2Kind::Control { controller, value } => self.pedal(channel, controller, value != 0),
            _ => {}
        }
    }

    /// How many notes of this key have begun and not ended.
    #[must_use]
    pub fn notes(&self, channel: Channel, key: U7) -> u16 {
        let row = self.notes.get(usize::from(channel.get()));
        row.and_then(|row| row.get(usize::from(key.get()))).copied().unwrap_or(0)
    }

    /// Whether this pedal is down, even if only partly: its last value was above 0. Always `false` for controllers other than
    /// 64, 66, 67 and 69.
    #[must_use]
    pub fn is_down(&self, channel: Channel, controller: U7) -> bool {
        self.pedals.get(usize::from(channel.get())).is_some_and(|pedals| pedals & bit(controller) != 0)
    }

    /// Whether there is nothing to end: no note sounds and no pedal is down.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.pedals == [0; 16] && self.open == [0; 16]
    }

    /// Calls `each` for everything that must be ended on one channel, and forgets it: first the notes, each as often as it was
    /// started, then the pedals.
    pub fn end_channel(&mut self, channel: Channel, mut each: impl FnMut(Still)) {
        let place = usize::from(channel.get());
        // Most channels are silent most of the time, and their keys need not be looked at.
        if let Some(open) = self.open.get_mut(place).filter(|open| **open > 0) {
            for (key, count) in (0..=127).map(U7::low_bits).zip(self.notes.get_mut(place).into_iter().flatten()) {
                let ends = core::mem::take(count);
                // Before the calls: if `each` panics, it is still the sum of the counts.
                *open = open.saturating_sub(u32::from(ends));
                // Ends: 16 bits count the notes that were sent.
                for _ in 0..ends {
                    each(Still::Note { channel, key });
                }
            }
        }
        let pedals = self.pedals.get_mut(place).map_or(0, core::mem::take);
        for controller in PEDALS.into_iter().filter(|controller| pedals & bit(*controller) != 0) {
            each(Still::Pedal { channel, controller });
        }
    }

    /// Like [`Sounding::end_channel`], for all channels, one after the other.
    pub fn end_all(&mut self, mut each: impl FnMut(Still)) {
        for channel in (0..=15).map(Channel::low_bits) {
            self.end_channel(channel, &mut each);
        }
    }

    fn note(&mut self, channel: Channel, key: U7, begins: bool) {
        let place = usize::from(channel.get());
        let count = self.notes.get_mut(place).and_then(|row| row.get_mut(usize::from(key.get())));
        let (Some(count), Some(open)) = (count, self.open.get_mut(place)) else { return };
        // A Note Off without a note ends nothing. The upper bound is told to the user of the type.
        let now = if begins { count.checked_add(1) } else { count.checked_sub(1) };
        if let Some(now) = now {
            *count = now;
            // It is the sum of the counts, so there is room above it, and it is above 0 if one of them is.
            *open = if begins { open.saturating_add(1) } else { open.saturating_sub(1) };
        }
    }

    fn pedal(&mut self, channel: Channel, controller: U7, is_down: bool) {
        if let Some(pedals) = self.pedals.get_mut(usize::from(channel.get())) {
            let bit = bit(controller);
            *pedals = if is_down { *pedals | bit } else { *pedals & !bit };
        }
    }
}

/// The bit of one of [`PEDALS`], 0 for any other controller.
const fn bit(controller: U7) -> u8 {
    match controller.get() {
        64 => 1,
        66 => 2,
        67 => 4,
        69 => 8,
        _ => 0,
    }
}
