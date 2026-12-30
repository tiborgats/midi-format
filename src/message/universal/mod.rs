//! Universal System Exclusive messages: those that the standard defines for the devices of all manufacturers, such as the
//! master volume, the tuning, or "General MIDI on".
//!
//! [`Universal::read`] reads a message, and [`Universal::write`] writes one. The messages that matter in files are read as
//! values. All others keep their bytes, and [`UniversalNumber::name`] gives their name.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use midi_format::message::universal::{Universal, UniversalMessage};
//!
//! let message = Universal::read(&[0xF0, 0x7F, 0x7F, 0x04, 0x01, 0x00, 0x40, 0xF7]).ok_or("no universal message")?;
//! if let UniversalMessage::MasterVolume(volume) = message.message {
//!     println!("volume {volume} of 16383");
//! }
//! # assert!(matches!(message.message, UniversalMessage::MasterVolume(volume) if volume.get() == 0x2000));
//! # Ok(())
//! # }
//! ```

mod global;
mod list;
mod names;
mod tuning;

pub use global::{GlobalParameter, GlobalParameterIter, GlobalParameters};
pub use list::{Destination, Entry, KeyController, List, ListIter, Signature, Slot, Voices};
pub use names::{
    UniversalNumber, machine_control_command_name, machine_control_response_name, show_control_command_name, show_control_format_name,
};
pub use tuning::{ChannelSet, KeyTuning, Offsets, Tuning, TuningPlace};

use alloc::vec::Vec;

use super::sysex::{Frame, Manufacturer, SysExFault, close, content, is_data, open};
use crate::{
    mem::{self, OutOfMemory},
    smf::FrameRate,
    value::{Channel, U7, U14},
};
use list::sevens;
use tuning::{read_key_change, read_key_dump, read_octave, read_octave_dump, read_request};

/// A universal message. Its lists are borrowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Universal<'a> {
    /// The device that the message is for; [`Universal::ALL_DEVICES`] means all. In messages of MIDI-CI (MIDI Capability
    /// Inquiry) it is a channel (`00` to `0F`), the group (`7E`) or the function block (`7F`).
    pub device: U7,
    /// The content of the message.
    pub message: UniversalMessage<'a>,
    /// Whether the checksum was right when the message was read. [`Universal::write`] ignores this and always writes the right
    /// checksum.
    pub checksum: Checksum,
}

/// The result of testing a checksum. Only the dumps of tunings are tested.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Checksum {
    /// There was nothing to test: the message is not a dump of a tuning, or it was not read from bytes.
    None,
    /// The checksum is right.
    Right,
    /// The checksum is wrong. In the oldest dump (`08 01`) this need not mean damage: manufacturers have calculated it in
    /// different ways, and receivers may ignore it.
    Wrong {
        /// The checksum in the message.
        stated: U7,
        /// The checksum that its bytes give.
        computed: U7,
    },
}

/// The content of a universal message.
///
/// The code after each is how the message begins, in hexadecimal and without the byte for the device: `7E` (not real-time) or
/// `7F` (real-time: acts at once), then the one or two numbers that say which message it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UniversalMessage<'a> {
    /// Asks a device what it is (`7E 06 01`).
    IdentityRequest,
    /// The answer: manufacturer, model and version (`7E 06 02`).
    IdentityReply(Identity),
    /// Changes, sends or asks for a tuning (`7E 08` and `7F 08`).
    Tuning(Tuning<'a>),
    /// Turns General MIDI on or off (`7E 09`).
    GeneralMidi(GeneralMidi),
    /// Asks a device to follow a profile (`7E 0D 22`). It is the only message of MIDI-CI that has a place in a file.
    SetProfileOn(SetProfileOn<'a>),
    /// A whole time of MIDI Time Code (`7F 01 01`).
    MtcFull(MtcTime),
    /// The number of the bar that begins (`7F 03 01`).
    BarNumber(BarNumber),
    /// A new time signature, at once (`7F 03 02`) or from the next bar on (`7F 03 42`).
    TimeSignature(TimeSignatureChange<'a>),
    /// The volume of the whole device (`7F 04 01`), 0 to 16,383.
    MasterVolume(U14),
    /// The balance of the whole device (`7F 04 02`): 0 is left, 8192 the centre.
    MasterBalance(U14),
    /// The fine tuning of the whole device (`7F 04 03`): 8192 is no change, one step is 100/8192 of a cent.
    MasterFineTuning(U14),
    /// The coarse tuning of the whole device (`7F 04 04`): 64 is no change, one step is a semitone.
    MasterCoarseTuning(U7),
    /// Settings of the whole device, such as those of its reverb (`7F 04 05`).
    GlobalParameters(GlobalParameters<'a>),
    /// Sets what a controller acts on (`7F 09`). The new list replaces the old one.
    ControllerDestination {
        /// The controller.
        source: DestinationSource,
        /// The channel.
        channel: Channel,
        /// What the controller acts on, and how strongly.
        targets: List<'a, Destination>,
    },
    /// Sets controllers for a single key, for example for one drum (`7F 0A 01`).
    KeyControl {
        /// The channel.
        channel: Channel,
        /// The key.
        key: U7,
        /// The controllers. The numbers 0, 6, 32, 38, 96 to 101 and 122 to 127 are not allowed. 120 and 121 have another
        /// meaning than usual: fine and coarse tuning.
        controls: List<'a, KeyController>,
    },
    /// How many voices the channels need, the most important channel first (`7F 0B 01`).
    Polyphony(List<'a, Voices>),
    /// Any other message, whether the standard defines it or not: [`UniversalNumber::name`] tells. To write one, give it a second
    /// number exactly if messages with its first number have one; else the error is [`SysExFault::NotDefined`].
    Other {
        /// Its number.
        number: UniversalNumber,
        /// The bytes after the number, without the `F7` at the end.
        contents: &'a [u8],
    },
    /// A message whose number is known, but whose contents cannot be right. Its bytes are kept.
    Unfit {
        /// Its number.
        number: UniversalNumber,
        /// The bytes after the number, without the `F7` at the end.
        contents: &'a [u8],
    },
}

/// Turns General MIDI, a standard set of instruments, on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GeneralMidi {
    /// General MIDI 1 on (`01`).
    On1,
    /// General MIDI off (`02`).
    Off,
    /// General MIDI 2 on (`03`).
    On2,
}

/// What a device says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Identity {
    /// The manufacturer.
    pub manufacturer: Manufacturer,
    /// The family of devices, numbered by the manufacturer.
    pub family: U14,
    /// The model within the family.
    pub member: U14,
    /// The version of its software, in a form that the manufacturer chooses.
    pub revision: [U7; 4],
}

// ----------------------------------------------------------------------------------------- MIDI-CI, time

/// The number (MUID) by which a device is known in MIDI-CI, the messages by which two devices tell each other what they can do.
/// It has 28 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Muid(u32);

impl Muid {
    /// `7F 7F 7F 7F`: all devices.
    pub const BROADCAST: Self = Self(0x0FFF_FFFF);

    /// `None` if the number needs more than 28 bits.
    #[must_use]
    pub const fn new(number: u32) -> Option<Self> {
        if number > Self::BROADCAST.0 { None } else { Some(Self(number)) }
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    fn read([a, b, c, d]: [U7; 4]) -> Self {
        let [a, b, c, d] = [a, b, c, d].map(|byte| u32::from(byte.get()));
        Self(a | (b << 7) | (c << 14) | (d << 21))
    }

    fn to_bytes(self) -> [u8; 4] {
        [self.0, self.0 >> 7, self.0 >> 14, self.0 >> 21].map(low_seven)
    }
}

fn low_seven(value: u32) -> u8 {
    let [.., low] = value.to_be_bytes();
    low & 0x7F
}

/// Asks a device to follow a profile: a set of rules for a kind of instrument, for example for a piano.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SetProfileOn<'a> {
    /// The version of the format of this message, currently 2. 0 is not allowed.
    pub version: U7,
    /// The sender. In a file this is [`Muid::BROADCAST`].
    pub source: Muid,
    /// The receiver. In a file this is [`Muid::BROADCAST`].
    pub destination: Muid,
    /// The profile. One of the standard is `7E`, bank, number, version and level. One of a manufacturer is the manufacturer's
    /// number of three bytes and two bytes that the manufacturer chooses.
    pub profile: [U7; 5],
    /// How many channels are asked for; 0 if the message is for a group or a function block. Must be `None` in version 1, and
    /// must be there from version 2 on.
    pub channels: Option<U14>,
    /// Bytes that a version above 2 has added at the end, as they came. Empty in versions 1 and 2.
    pub more: &'a [u8],
}

impl SetProfileOn<'_> {
    /// Whether it has the fields of its version, and no others.
    const fn fits_version(&self) -> bool {
        match self.version.get() {
            0 => false,
            1 => self.channels.is_none() && self.more.is_empty(),
            2 => self.channels.is_some() && self.more.is_empty(),
            _ => self.channels.is_some(),
        }
    }
}

/// A time of MIDI Time Code: hours, minutes, seconds and frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MtcTime {
    rate: FrameRate,
    hours: u8,
    minutes: u8,
    seconds: u8,
    frames: u8,
}

impl MtcTime {
    /// `None` above 23 hours, 59 minutes, 59 seconds, or the last frame of a second. Not tested: whether a time in drop frame,
    /// which skips the numbers of some frames, uses a skipped number.
    #[must_use]
    pub const fn new(rate: FrameRate, hours: u8, minutes: u8, seconds: u8, frames: u8) -> Option<Self> {
        let last_frame = match rate {
            FrameRate::F24 => 23,
            FrameRate::F25 => 24,
            FrameRate::F30Drop | FrameRate::F30 => 29,
        };
        if hours > 23 || minutes > 59 || seconds > 59 || frames > last_frame {
            return None;
        }
        Some(Self { rate, hours, minutes, seconds, frames })
    }

    /// The number of frames in a second.
    #[must_use]
    pub const fn rate(self) -> FrameRate {
        self.rate
    }

    /// The hours, 0 to 23.
    #[must_use]
    pub const fn hours(self) -> u8 {
        self.hours
    }

    /// The minutes, 0 to 59.
    #[must_use]
    pub const fn minutes(self) -> u8 {
        self.minutes
    }

    /// The seconds, 0 to 59.
    #[must_use]
    pub const fn seconds(self) -> u8 {
        self.seconds
    }

    /// The frames, from 0 up to at most 29.
    #[must_use]
    pub const fn frames(self) -> u8 {
        self.frames
    }

    fn read(contents: &[u8]) -> Option<Self> {
        let [rate_and_hours, minutes, seconds, frames] = contents else { return None };
        let rate = match rate_and_hours >> 5 {
            0 => FrameRate::F24,
            1 => FrameRate::F25,
            2 => FrameRate::F30Drop,
            3 => FrameRate::F30,
            _ => return None,
        };
        Self::new(rate, rate_and_hours & 0x1F, *minutes, *seconds, *frames)
    }

    const fn to_bytes(self) -> [u8; 4] {
        let rate = match self.rate {
            FrameRate::F24 => 0,
            FrameRate::F25 => 0x20,
            FrameRate::F30Drop => 0x40,
            FrameRate::F30 => 0x60,
        };
        [rate | self.hours, self.minutes, self.seconds, self.frames]
    }
}

/// The number of the bar that begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BarNumber(U14);

impl BarNumber {
    /// The music does not run (`00 40`).
    pub const NOT_RUNNING: Self = Self(U14::low_bits(0x2000));
    /// The music runs, but the bar is not known (`7F 3F`).
    pub const UNKNOWN: Self = Self(U14::low_bits(0x1FFF));

    /// The first bar is 1. Lower numbers are the bars of a count-in, of which 0 is the last. `None` below -8191 and above 8190.
    #[must_use]
    pub const fn new(number: i16) -> Option<Self> {
        match number {
            // The low 14 bits of a number below 0 are what the message holds.
            -8191..=8190 => Some(Self(U14::low_bits(u16::from_be_bytes(number.to_be_bytes())))),
            _ => None,
        }
    }

    /// The number of the bar. `None` for [`BarNumber::NOT_RUNNING`] and [`BarNumber::UNKNOWN`].
    #[must_use]
    pub const fn number(self) -> Option<i16> {
        // Shifted up and down again, the 14th bit becomes the sign.
        let number = i16::from_be_bytes((self.0.get() << 2).to_be_bytes()) >> 2;
        match number {
            -8191..=8190 => Some(number),
            _ => None,
        }
    }
}

/// A new time signature, with the same four numbers as the time signature event of a `.mid` file (`FF 58`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeSignatureChange<'a> {
    /// Whether it applies from the next bar on, or at once.
    pub next_bar: bool,
    /// The time signature.
    pub signature: Signature,
    /// How many MIDI clocks there are in a click of the metronome. A quarter note has 24.
    pub clocks_in_click: U7,
    /// How many notated 1/32 notes there are in 24 MIDI clocks, usually 8.
    pub thirty_seconds: U7,
    /// Further time signatures in the same bar, at most 61.
    pub more: List<'a, Signature>,
}

// --------------------------------------------------------------------------------------------- controllers

/// The controller for which [`UniversalMessage::ControllerDestination`] sets what it acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DestinationSource {
    /// The pressure on the whole channel (`09 01`).
    ChannelPressure,
    /// The pressure on a single key (`09 02`).
    KeyPressure,
    /// The controller with this number (`09 03`): 1 to 31 or 64 to 95. Others are not allowed.
    Controller(U7),
}

impl DestinationSource {
    fn is_allowed(self) -> bool {
        match self {
            Self::Controller(number) => matches!(number.get(), 0x01..=0x1F | 0x40..=0x5F),
            Self::ChannelPressure | Self::KeyPressure => true,
        }
    }
}

// ------------------------------------------------------------------------------------------------- reading

/// Two bytes, the low one first, as nearly everywhere.
fn low_first(bytes: &[u8]) -> Option<U14> {
    let [low, high] = sevens(bytes)?;
    Some(U14::from_parts(high, low))
}

fn read_identity(contents: &[u8]) -> Option<UniversalMessage<'_>> {
    let (manufacturer, rest) = Manufacturer::split(contents)?;
    let [family_low, family_high, member_low, member_high, revision @ ..] = rest else { return None };
    Some(UniversalMessage::IdentityReply(Identity {
        manufacturer,
        family: low_first(&[*family_low, *family_high])?,
        member: low_first(&[*member_low, *member_high])?,
        revision: sevens(revision)?,
    }))
}

fn read_profile(contents: &[u8]) -> Option<UniversalMessage<'_>> {
    let (version, rest) = contents.split_first()?;
    let (source, rest) = rest.split_at_checked(4)?;
    let (destination, rest) = rest.split_at_checked(4)?;
    let (profile, rest) = rest.split_at_checked(5)?;
    let (channels, more) = match rest {
        [] => (None, rest),
        [low, high, more @ ..] => (Some(low_first(&[*low, *high])?), more),
        [_] => return None,
    };
    let message = SetProfileOn {
        version: U7::new(*version)?,
        source: Muid::read(sevens(source)?),
        destination: Muid::read(sevens(destination)?),
        profile: sevens(profile)?,
        channels,
        more,
    };
    message.fits_version().then_some(UniversalMessage::SetProfileOn(message))
}

fn read_time_signature(contents: &[u8], next_bar: bool) -> Option<UniversalMessage<'_>> {
    let [stated, numerator, denominator_power, clocks_in_click, thirty_seconds, more @ ..] = contents else { return None };
    // The stated length counts all that follows it: these four and the rest.
    if usize::from(*stated) != more.len().checked_add(4)? {
        return None;
    }
    Some(UniversalMessage::TimeSignature(TimeSignatureChange {
        next_bar,
        signature: Signature { numerator: U7::new(*numerator)?, denominator_power: U7::new(*denominator_power)? },
        clocks_in_click: U7::new(*clocks_in_click)?,
        thirty_seconds: U7::new(*thirty_seconds)?,
        more: List::read(more)?,
    }))
}

fn read_destination(contents: &[u8], sub2: u8) -> Option<UniversalMessage<'_>> {
    let (channel, rest) = contents.split_first()?;
    let (source, rest) = match sub2 {
        1 => (DestinationSource::ChannelPressure, rest),
        2 => (DestinationSource::KeyPressure, rest),
        _ => {
            let (controller, rest) = rest.split_first()?;
            (DestinationSource::Controller(U7::new(*controller)?), rest)
        }
    };
    let message = UniversalMessage::ControllerDestination { source, channel: Channel::new(*channel)?, targets: List::read(rest)? };
    source.is_allowed().then_some(message)
}

fn read_key_control(contents: &[u8]) -> Option<UniversalMessage<'_>> {
    let [channel, key, rest @ ..] = contents else { return None };
    let controls: List<'_, KeyController> = List::read(rest)?;
    let message = UniversalMessage::KeyControl { channel: Channel::new(*channel)?, key: U7::new(*key)?, controls };
    controls.iter().all(KeyController::is_allowed).then_some(message)
}

/// Reads the contents as values. `None` if this number is not read as values, `Some(None)` if it is, but the contents cannot be
/// right.
fn read_values(number: UniversalNumber, contents: &[u8]) -> Option<Option<UniversalMessage<'_>>> {
    use UniversalMessage as M;
    let sounding = number.real_time;
    let empty = |message| contents.is_empty().then_some(message);
    Some(match (number.real_time, number.sub1.get(), number.sub2?.get()) {
        (false, 0x06, 0x01) => empty(M::IdentityRequest),
        (false, 0x06, 0x02) => read_identity(contents),
        (false, 0x08, sub2 @ (0x00 | 0x03)) => read_request(contents, sub2 == 0x03),
        (false, 0x08, sub2 @ (0x01 | 0x04)) => read_key_dump(contents, sub2 == 0x04),
        (false, 0x08, sub2 @ (0x05 | 0x06)) => read_octave_dump(contents, sub2 == 0x06),
        (true, 0x08, 0x02) => read_key_change(contents, false, sounding),
        (_, 0x08, 0x07) => read_key_change(contents, true, sounding),
        (_, 0x08, sub2 @ (0x08 | 0x09)) => read_octave(contents, sub2 == 0x09, sounding),
        (false, 0x09, 0x01) => empty(M::GeneralMidi(GeneralMidi::On1)),
        (false, 0x09, 0x02) => empty(M::GeneralMidi(GeneralMidi::Off)),
        (false, 0x09, 0x03) => empty(M::GeneralMidi(GeneralMidi::On2)),
        (false, 0x0D, 0x22) => read_profile(contents),
        (true, 0x01, 0x01) => MtcTime::read(contents).map(M::MtcFull),
        (true, 0x03, 0x01) => low_first(contents).map(|bar| M::BarNumber(BarNumber(bar))),
        (true, 0x03, sub2 @ (0x02 | 0x42)) => read_time_signature(contents, sub2 == 0x42),
        (true, 0x04, 0x01) => low_first(contents).map(M::MasterVolume),
        (true, 0x04, 0x02) => low_first(contents).map(M::MasterBalance),
        (true, 0x04, 0x03) => low_first(contents).map(M::MasterFineTuning),
        // The low byte is always 0.
        (true, 0x04, 0x04) => low_first(contents).filter(|value| value.low() == U7::MIN).map(|value| M::MasterCoarseTuning(value.high())),
        (true, 0x04, 0x05) => GlobalParameters::read(number, contents),
        (true, 0x09, sub2 @ 0x01..=0x03) => read_destination(contents, sub2),
        (true, 0x0A, 0x01) => read_key_control(contents),
        (true, 0x0B, 0x01) => List::read(contents).map(M::Polyphony),
        _ => return None,
    })
}

/// All bytes from `7E` to the last one before the checksum, joined by exclusive or.
fn checksum(bytes: &[u8]) -> U7 {
    U7::low_bits(bytes.iter().fold(0_u8, |sum, byte| sum ^ byte))
}

/// How many entries a list has, for the byte that states it.
fn count(entries: usize) -> Result<u8, SysExFault> {
    match u8::try_from(entries) {
        Ok(count @ 0..=127) => Ok(count),
        _ => Err(SysExFault::Count),
    }
}

impl<'a> Universal<'a> {
    /// `7F`: the message is for all devices.
    pub const ALL_DEVICES: U7 = U7::MAX;

    /// A message to write.
    #[must_use]
    pub const fn new(device: U7, message: UniversalMessage<'a>) -> Self {
        Self { device, message, checksum: Checksum::None }
    }

    /// Reads a whole message, given with or without its `F0` and `F7`.
    ///
    /// `None` if it is not a universal message: it must begin with `7E` or `7F`, a byte for the device and a number. If its
    /// contents are wrong, you get it as [`UniversalMessage::Unfit`].
    #[must_use]
    pub fn read(bytes: &'a [u8]) -> Option<Self> {
        let bytes = content(bytes);
        let [area, device, sub1, rest @ ..] = bytes else { return None };
        let real_time = match area {
            0x7E => false,
            0x7F => true,
            _ => return None,
        };
        let (device, sub1) = (U7::new(*device)?, U7::new(*sub1)?);
        let mut number = UniversalNumber { real_time, sub1, sub2: None };
        let mut contents = rest;
        if number.has_second() {
            let second = rest.split_first().and_then(|(sub2, more)| Some((U7::new(*sub2)?, more)));
            let Some((sub2, more)) = second else {
                return Some(Self::new(device, UniversalMessage::Unfit { number, contents }));
            };
            number.sub2 = Some(sub2);
            contents = more;
        }
        let message = if is_data(contents) {
            match read_values(number, contents) {
                Some(Some(message)) => message,
                Some(None) => UniversalMessage::Unfit { number, contents },
                None => UniversalMessage::Other { number, contents },
            }
        } else {
            UniversalMessage::Unfit { number, contents }
        };
        let mut universal = Self::new(device, message);
        if message.has_checksum()
            && let Some((stated, summed)) = bytes.split_last()
        {
            let (stated, computed) = (U7::low_bits(*stated), checksum(summed));
            universal.checksum = if stated == computed { Checksum::Right } else { Checksum::Wrong { stated, computed } };
        }
        Some(universal)
    }

    /// Appends the message to `out`, with the right checksum if it needs one. After an error `out` is unchanged.
    pub fn write(&self, frame: Frame, out: &mut Vec<u8>) -> Result<(), SysExFault> {
        let before = out.len();
        let result = self.append(frame, out);
        if result.is_err() {
            out.truncate(before);
        }
        result
    }

    fn append(&self, frame: Frame, out: &mut Vec<u8>) -> Result<(), SysExFault> {
        let number = self.message.number().ok_or(SysExFault::NotDefined)?;
        open(frame, out)?;
        let first = out.len();
        mem::extend(out, &[if number.real_time { 0x7F } else { 0x7E }, self.device.get(), number.sub1.get()])?;
        if let Some(sub2) = number.sub2 {
            mem::push(out, sub2.get())?;
        }
        self.message.append(out)?;
        if self.message.has_checksum() {
            let sum = checksum(out.get(first..).unwrap_or(&[]));
            mem::push(out, sum.get())?;
        }
        Ok(close(frame, out)?)
    }
}

// ------------------------------------------------------------------------------------------------- writing

impl UniversalMessage<'_> {
    const fn has_checksum(&self) -> bool {
        matches!(self, Self::Tuning(Tuning::KeyDump { .. } | Tuning::OctaveDump { .. }))
    }

    /// The number of the message. `None` for a message that the standard does not have: [`Tuning::KeyChange`] without a bank
    /// and with `sounding` false.
    #[must_use]
    pub const fn number(&self) -> Option<UniversalNumber> {
        let (real_time, sub1, sub2) = match self {
            Self::IdentityRequest => (false, 0x06, 0x01),
            Self::IdentityReply(_) => (false, 0x06, 0x02),
            Self::Tuning(tuning) => return tuning.number(),
            Self::GeneralMidi(GeneralMidi::On1) => (false, 0x09, 0x01),
            Self::GeneralMidi(GeneralMidi::Off) => (false, 0x09, 0x02),
            Self::GeneralMidi(GeneralMidi::On2) => (false, 0x09, 0x03),
            Self::SetProfileOn(_) => (false, 0x0D, 0x22),
            Self::MtcFull(_) => (true, 0x01, 0x01),
            Self::BarNumber(_) => (true, 0x03, 0x01),
            Self::TimeSignature(TimeSignatureChange { next_bar: false, .. }) => (true, 0x03, 0x02),
            Self::TimeSignature(TimeSignatureChange { next_bar: true, .. }) => (true, 0x03, 0x42),
            Self::MasterVolume(_) => (true, 0x04, 0x01),
            Self::MasterBalance(_) => (true, 0x04, 0x02),
            Self::MasterFineTuning(_) => (true, 0x04, 0x03),
            Self::MasterCoarseTuning(_) => (true, 0x04, 0x04),
            Self::GlobalParameters(_) => (true, 0x04, 0x05),
            Self::ControllerDestination { source: DestinationSource::ChannelPressure, .. } => (true, 0x09, 0x01),
            Self::ControllerDestination { source: DestinationSource::KeyPressure, .. } => (true, 0x09, 0x02),
            Self::ControllerDestination { source: DestinationSource::Controller(_), .. } => (true, 0x09, 0x03),
            Self::KeyControl { .. } => (true, 0x0A, 0x01),
            Self::Polyphony(_) => (true, 0x0B, 0x01),
            Self::Other { number, .. } | Self::Unfit { number, .. } => return Some(*number),
        };
        Some(UniversalNumber::of(real_time, sub1, sub2))
    }

    /// Appends what comes after the number, without the checksum.
    fn append(&self, out: &mut Vec<u8>) -> Result<(), SysExFault> {
        match self {
            Self::IdentityRequest | Self::GeneralMidi(_) => {}
            Self::IdentityReply(identity) => {
                mem::extend(out, identity.manufacturer.to_bytes().as_slice())?;
                append_low_first(identity.family, out)?;
                append_low_first(identity.member, out)?;
                mem::extend(out, &identity.revision.map(U7::get))?;
            }
            Self::Tuning(tuning) => tuning.append(out)?,
            Self::SetProfileOn(profile) => {
                if !profile.fits_version() {
                    return Err(SysExFault::NotDefined);
                }
                if !is_data(profile.more) {
                    return Err(SysExFault::StatusByte);
                }
                mem::push(out, profile.version.get())?;
                mem::extend(out, &profile.source.to_bytes())?;
                mem::extend(out, &profile.destination.to_bytes())?;
                mem::extend(out, &profile.profile.map(U7::get))?;
                if let Some(channels) = profile.channels {
                    append_low_first(channels, out)?;
                }
                mem::extend(out, profile.more)?;
            }
            Self::MtcFull(time) => mem::extend(out, &time.to_bytes())?,
            Self::BarNumber(BarNumber(value)) | Self::MasterVolume(value) | Self::MasterBalance(value) | Self::MasterFineTuning(value) => {
                append_low_first(*value, out)?;
            }
            Self::MasterCoarseTuning(value) => mem::extend(out, &[0, value.get()])?,
            Self::TimeSignature(change) => {
                let bytes = change.more.len().checked_mul(Signature::SIZE).and_then(|more| more.checked_add(4));
                mem::push(out, count(bytes.ok_or(SysExFault::Count)?)?)?;
                change.signature.append(out)?;
                mem::extend(out, &[change.clocks_in_click.get(), change.thirty_seconds.get()])?;
                change.more.append(out)?;
            }
            Self::GlobalParameters(parameters) => parameters.append(out)?,
            Self::ControllerDestination { source, channel, targets } => {
                if !source.is_allowed() {
                    return Err(SysExFault::NotDefined);
                }
                mem::push(out, channel.get())?;
                if let DestinationSource::Controller(number) = source {
                    mem::push(out, number.get())?;
                }
                targets.append(out)?;
            }
            Self::KeyControl { channel, key, controls } => {
                if !controls.iter().all(KeyController::is_allowed) {
                    return Err(SysExFault::NotDefined);
                }
                mem::extend(out, &[channel.get(), key.get()])?;
                controls.append(out)?;
            }
            Self::Polyphony(voices) => voices.append(out)?,
            Self::Other { number, contents } | Self::Unfit { number, contents } => {
                if !is_data(contents) {
                    return Err(SysExFault::StatusByte);
                }
                // One that ends before its second number is read as `Unfit`, and can be written again.
                let is_cut = matches!(self, Self::Unfit { .. }) && contents.is_empty();
                if number.sub2.is_some() != number.has_second() && !(is_cut && number.sub2.is_none()) {
                    return Err(SysExFault::NotDefined);
                }
                mem::extend(out, contents)?;
            }
        }
        Ok(())
    }
}

fn append_low_first(value: U14, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
    mem::extend(out, &[value.low().get(), value.high().get()])
}
