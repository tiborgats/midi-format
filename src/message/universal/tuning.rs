//! The messages that change, send or ask for a tuning.

use alloc::vec::Vec;

use super::{List, UniversalMessage, UniversalNumber, count, list::sevens};
use crate::{
    mem::{self, OutOfMemory},
    message::sysex::SysExFault,
    scale::TuningWord,
    value::{Channel, U7, U14},
};

/// The place of a tuning in the memory of the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TuningPlace {
    /// The bank. The older messages have none.
    pub bank: Option<U7>,
    /// The program within the bank, 0 to 127.
    pub program: U7,
}

/// The messages that change, send or ask for a tuning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tuning<'a> {
    /// Asks for a tuning (`7E 08 00`, with a bank `7E 08 03`).
    Request(TuningPlace),
    /// The tuning of all 128 keys (`7E 08 01`, with a bank `7E 08 04`).
    KeyDump {
        /// The place where the tuning belongs.
        place: TuningPlace,
        /// 16 ASCII letters.
        name: [U7; 16],
        /// The tuning of each key, from key 0 on. There must be 128.
        keys: List<'a, TuningWord>,
    },
    /// A tuning that is the same in every octave (`7E 08 05` in cents, `7E 08 06` in finer steps).
    OctaveDump {
        /// The bank.
        bank: U7,
        /// The program within the bank.
        program: U7,
        /// 16 ASCII letters.
        name: [U7; 16],
        /// The offsets of the twelve keys.
        offsets: Offsets,
    },
    /// A new tuning for some keys (`7F 08 02`, with a bank `7F 08 07` or `7E 08 07`).
    KeyChange {
        /// Whether notes that already sound change too (`7F`), or only later ones (`7E`). Must be `true` if the place has no
        /// bank.
        sounding: bool,
        /// The place of the tuning in the device.
        place: TuningPlace,
        /// The keys and their new tuning, at most 127.
        changes: List<'a, KeyTuning>,
    },
    /// Offsets for the twelve keys of every octave (`08 08` in cents, `08 09` in finer steps). They count from the tuning that
    /// was chosen, and replace the offsets of an earlier message instead of adding to them.
    Octave {
        /// Whether notes that already sound change too (`7F`), or only later ones (`7E`).
        sounding: bool,
        /// The channels it is for.
        channels: ChannelSet,
        /// The offsets of the twelve keys.
        offsets: Offsets,
    },
}

/// Offsets for the twelve keys of an octave, from C to B.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Offsets {
    /// In cents (hundredths of a semitone): 64 is no change, 0 is -64, 127 is +63.
    Cents([U7; 12]),
    /// In steps of 100/8192 of a cent: 8192 is no change, 0 is -100 cents, 16,383 is almost +100 cents.
    Fine([U14; 12]),
}

/// The new tuning of one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyTuning {
    /// The key.
    pub key: U7,
    /// Its new pitch.
    pub word: TuningWord,
}

/// A set of channels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChannelSet(u16);

impl ChannelSet {
    /// No channel.
    pub const NONE: Self = Self(0);
    /// All sixteen.
    pub const ALL: Self = Self(u16::MAX);

    /// The set with these bits. Bit 0, the lowest, is channel 0, which users know as channel 1.
    #[must_use]
    pub const fn from_bits(bits: u16) -> Self {
        Self(bits)
    }

    /// The set as bits. Bit 0, the lowest, is channel 0, which users know as channel 1.
    #[must_use]
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// This set with `channel` added.
    #[must_use]
    pub const fn with(self, channel: Channel) -> Self {
        Self(self.0 | Self::bit(channel))
    }

    /// Whether `channel` is in it.
    #[must_use]
    pub const fn contains(self, channel: Channel) -> bool {
        self.0 & Self::bit(channel) != 0
    }

    const fn bit(channel: Channel) -> u16 {
        // A channel is below 16, so the wrapping never comes into play.
        1_u16.wrapping_shl(u32::from_be_bytes([0, 0, 0, channel.get()]))
    }

    /// First channels 15 and 16, then 8 to 14, then 1 to 7. `None` if one of the reserved bits is set.
    fn read(first: u8, second: u8, third: u8) -> Option<Self> {
        if first > 3 {
            return None;
        }
        let [second, third] = [U7::new(second)?, U7::new(third)?];
        Some(Self(
            (u16::from(first) << 14) | U14::from_parts(second, third).get(),
        ))
    }

    fn to_bytes(self) -> [u8; 3] {
        let [high, _] = self.0.to_be_bytes();
        let low = U14::low_bits(self.0);
        [high >> 6, low.high().get(), low.low().get()]
    }
}

/// Twelve times two bytes, the high one first; only the tunings have this order.
fn fine_offsets(bytes: &[u8]) -> Option<Offsets> {
    let bytes: [U7; 24] = sevens(bytes)?;
    let mut rest = bytes.iter();
    let mut offsets = [U14::MIN; 12];
    for offset in &mut offsets {
        *offset = U14::from_parts(*rest.next()?, *rest.next()?);
    }
    Some(Offsets::Fine(offsets))
}

fn place(bytes: &[u8], with_bank: bool) -> Option<(TuningPlace, &[u8])> {
    let (bank, bytes) = if with_bank {
        let (bank, rest) = bytes.split_first()?;
        (Some(U7::new(*bank)?), rest)
    } else {
        (None, bytes)
    };
    let (program, rest) = bytes.split_first()?;
    Some((
        TuningPlace {
            bank,
            program: U7::new(*program)?,
        },
        rest,
    ))
}

fn name(bytes: &[u8]) -> Option<([U7; 16], &[u8])> {
    let (name, rest) = bytes.split_at_checked(16)?;
    Some((sevens(name)?, rest))
}

pub(super) fn read_request(contents: &[u8], with_bank: bool) -> Option<UniversalMessage<'_>> {
    let (place, rest) = place(contents, with_bank)?;
    rest.is_empty()
        .then_some(UniversalMessage::Tuning(Tuning::Request(place)))
}

pub(super) fn read_key_dump(contents: &[u8], with_bank: bool) -> Option<UniversalMessage<'_>> {
    let (_checksum, contents) = contents.split_last()?;
    let (place, rest) = place(contents, with_bank)?;
    let (name, rest) = name(rest)?;
    let keys: List<'_, TuningWord> = List::read(rest)?;
    (keys.len() == 128).then_some(UniversalMessage::Tuning(Tuning::KeyDump {
        place,
        name,
        keys,
    }))
}

pub(super) fn read_octave_dump(contents: &[u8], fine: bool) -> Option<UniversalMessage<'_>> {
    let (_checksum, contents) = contents.split_last()?;
    let [bank, program, rest @ ..] = contents else {
        return None;
    };
    let (name, rest) = name(rest)?;
    let offsets = if fine {
        fine_offsets(rest)?
    } else {
        Offsets::Cents(sevens(rest)?)
    };
    Some(UniversalMessage::Tuning(Tuning::OctaveDump {
        bank: U7::new(*bank)?,
        program: U7::new(*program)?,
        name,
        offsets,
    }))
}

pub(super) fn read_key_change(
    contents: &[u8],
    with_bank: bool,
    sounding: bool,
) -> Option<UniversalMessage<'_>> {
    let (place, rest) = place(contents, with_bank)?;
    let (stated, rest) = rest.split_first()?;
    let changes: List<'_, KeyTuning> = List::read(rest)?;
    (changes.len() == usize::from(*stated)).then_some(UniversalMessage::Tuning(Tuning::KeyChange {
        sounding,
        place,
        changes,
    }))
}

pub(super) fn read_octave(
    contents: &[u8],
    fine: bool,
    sounding: bool,
) -> Option<UniversalMessage<'_>> {
    let [first, second, third, rest @ ..] = contents else {
        return None;
    };
    let channels = ChannelSet::read(*first, *second, *third)?;
    let offsets = if fine {
        fine_offsets(rest)?
    } else {
        Offsets::Cents(sevens(rest)?)
    };
    Some(UniversalMessage::Tuning(Tuning::Octave {
        sounding,
        channels,
        offsets,
    }))
}

impl TuningPlace {
    fn append(self, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
        if let Some(bank) = self.bank {
            mem::push(out, bank.get())?;
        }
        mem::push(out, self.program.get())
    }
}

impl Offsets {
    fn append(&self, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
        match self {
            Self::Cents(offsets) => mem::extend(out, &offsets.map(U7::get)),
            Self::Fine(offsets) => {
                for offset in offsets {
                    mem::extend(out, &[offset.high().get(), offset.low().get()])?;
                }
                Ok(())
            }
        }
    }
}

impl Tuning<'_> {
    pub(super) const fn number(&self) -> Option<UniversalNumber> {
        let (real_time, sub2) = match self {
            Self::Request(TuningPlace { bank: None, .. }) => (false, 0x00),
            Self::Request(TuningPlace { bank: Some(_), .. }) => (false, 0x03),
            Self::KeyDump {
                place: TuningPlace { bank: None, .. },
                ..
            } => (false, 0x01),
            Self::KeyDump {
                place: TuningPlace { bank: Some(_), .. },
                ..
            } => (false, 0x04),
            Self::OctaveDump {
                offsets: Offsets::Cents(_),
                ..
            } => (false, 0x05),
            Self::OctaveDump {
                offsets: Offsets::Fine(_),
                ..
            } => (false, 0x06),
            Self::KeyChange {
                place: TuningPlace { bank: None, .. },
                sounding: true,
                ..
            } => (true, 0x02),
            Self::KeyChange {
                place: TuningPlace { bank: None, .. },
                sounding: false,
                ..
            } => return None,
            Self::KeyChange {
                place: TuningPlace { bank: Some(_), .. },
                sounding,
                ..
            } => (*sounding, 0x07),
            Self::Octave {
                sounding,
                offsets: Offsets::Cents(_),
                ..
            } => (*sounding, 0x08),
            Self::Octave {
                sounding,
                offsets: Offsets::Fine(_),
                ..
            } => (*sounding, 0x09),
        };
        Some(UniversalNumber::of(real_time, 0x08, sub2))
    }

    pub(super) fn append(&self, out: &mut Vec<u8>) -> Result<(), SysExFault> {
        match self {
            Self::Request(place) => place.append(out)?,
            Self::KeyDump { place, name, keys } => {
                if keys.len() != 128 {
                    return Err(SysExFault::Count);
                }
                place.append(out)?;
                mem::extend(out, &name.map(U7::get))?;
                keys.append(out)?;
            }
            Self::OctaveDump {
                bank,
                program,
                name,
                offsets,
            } => {
                mem::extend(out, &[bank.get(), program.get()])?;
                mem::extend(out, &name.map(U7::get))?;
                offsets.append(out)?;
            }
            Self::KeyChange { place, changes, .. } => {
                place.append(out)?;
                mem::push(out, count(changes.len())?)?;
                changes.append(out)?;
            }
            Self::Octave {
                channels, offsets, ..
            } => {
                mem::extend(out, &channels.to_bytes())?;
                offsets.append(out)?;
            }
        }
        Ok(())
    }
}
