//! Type 4: the channel messages of MIDI 2.0.

use super::{Packet, PacketMessage, bits::same};
use crate::{
    scale::Pitch,
    value::{Channel, Group, U7, U14},
};

/// A channel message of MIDI 2.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Voice2 {
    /// The group that the message is for.
    pub group: Group,
    /// The channel within the group.
    pub channel: Channel,
    /// The content of the message.
    pub kind: Voice2Kind,
}

/// The fifteen kinds of channel messages of MIDI 2.0. The code after each is its status byte in hexadecimal, `n` being the
/// channel from 0 to 15.
///
/// Values have 32 bits, and velocities 16. A *parameter* is a setting of the channel that is chosen by two numbers, `bank` and
/// `index`. The standard defines the registered ones (RPN), each manufacturer its own assignable ones (NRPN).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
#[non_exhaustive]
pub enum Voice2Kind {
    /// A controller for a single note, one that the standard defines (`0n`).
    RegisteredNoteControl { key: U7, controller: NoteController, value: u32 },
    /// A controller for a single note, one that the manufacturer defines (`1n`).
    AssignableNoteControl { key: U7, controller: u8, value: u32 },
    /// Sets a registered parameter, RPN (`2n`). [`PianoControl`] has the names of those in bank `41`.
    RegisteredControl { bank: U7, index: U7, value: u32 },
    /// Sets a parameter of the manufacturer, NRPN (`3n`).
    AssignableControl { bank: U7, index: U7, value: u32 },
    /// Raises or lowers a registered parameter by `change` (`4n`).
    RelativeRegisteredControl { bank: U7, index: U7, change: i32 },
    /// Raises or lowers a parameter of the manufacturer by `change` (`5n`).
    RelativeAssignableControl { bank: U7, index: U7, change: i32 },
    /// The pitch bend of a single note (`6n`). `8000_0000` is the centre: no bend.
    NotePitchBend { key: U7, bend: u32 },
    /// Ends a note (`8n`).
    NoteOff { key: U7, velocity: u16, attribute: Attribute },
    /// Begins a note (`9n`), even with velocity 0. In MIDI 1.0 velocity 0 would end it.
    NoteOn { key: U7, velocity: u16, attribute: Attribute },
    /// The pressure on a single key that is held down (`An`).
    KeyPressure { key: U7, pressure: u32 },
    /// A controller, such as the damper pedal or the volume (`Bn`).
    Control { controller: U7, value: u32 },
    /// Chooses the instrument (`Cn`), after the bank if there is one. With `None` the bank stays as it is.
    Program { program: U7, bank: Option<U14> },
    /// The pressure on the keys of the whole channel (`Dn`).
    ChannelPressure { pressure: u32 },
    /// The pitch bend of the channel (`En`). `8000_0000` is the centre: no bend.
    PitchBend { bend: u32 },
    /// Per-Note Management (`Fn`). `detach`: notes of this key that already sound no longer follow the controllers for single
    /// notes. `reset`: these controllers get their default values. If both are set, `detach` comes first.
    NoteManagement { key: U7, detach: bool, reset: bool },
}

/// What a Note On or Note Off can state in addition to key and velocity: a type and 16 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Attribute {
    /// Type 0: nothing.
    None,
    /// Type 1: the manufacturer defines the meaning, or the meaning is unknown.
    Manufacturer(u16),
    /// Type 2: the MIDI-CI profile that is on defines the meaning.
    Profile(u16),
    /// Type 3: the exact pitch of this note. The packet has 9 bits for the fraction of a semitone, so a finer pitch is rounded.
    Pitch(Pitch),
    /// Type 4 of a Note On: the speed of the key, in addition to the velocity, which is that of the hammer. Defined by the
    /// Piano Profile (M2-126), which does not define it for a Note Off: there it is read as `Reserved`.
    KeyVelocity(u16),
    /// Any other type. A profile may define its meaning.
    Reserved {
        /// The type: 5 or above, or 4 in a Note Off.
        kind: u8,
        /// The 16 bits.
        value: u16,
    },
}

impl Attribute {
    const fn from_parts(kind: u8, value: u16) -> Self {
        match kind {
            0 => Self::None,
            1 => Self::Manufacturer(value),
            2 => Self::Profile(value),
            3 => Self::Pitch(Pitch::from_7_9(value)),
            4 => Self::KeyVelocity(value),
            _ => Self::Reserved { kind, value },
        }
    }

    const fn parts(self) -> (u8, u16) {
        match self {
            Self::None => (0, 0),
            Self::Manufacturer(value) => (1, value),
            Self::Profile(value) => (2, value),
            Self::Pitch(pitch) => (3, pitch.to_7_9()),
            Self::KeyVelocity(value) => (4, value),
            Self::Reserved { kind, value } => (kind, value),
        }
    }

    /// The name of the type in the standard. `None` for a reserved type.
    #[must_use]
    pub const fn name(&self) -> Option<&'static str> {
        Some(match self {
            Self::None => "No Attribute Data",
            Self::Manufacturer(_) => "Manufacturer Specific",
            Self::Profile(_) => "Profile Specific",
            Self::Pitch(_) => "Pitch 7.9",
            Self::KeyVelocity(_) => "Key Velocity",
            Self::Reserved { .. } => return None,
        })
    }
}

names!(
    /// The controllers for a single note that the standard defines (M2-104, Appendix A). Numbers 13 to 15 are from the Piano
    /// Profile (M2-126).
    NoteController, u8, same, same, {
        Modulation = 1 "Modulation",
        Breath = 2 "Breath",
        Pitch = 3 "Pitch 7.25",
        Volume = 7 "Volume",
        Balance = 8 "Balance",
        Pan = 10 "Pan",
        Expression = 11 "Expression",
        KeyPosition = 13 "Per Note Key Position",
        HammerPosition = 14 "Per Note Hammer Position",
        DamperPosition = 15 "Per Note Damper Position",
        SoundVariation = 70 "Sound Variation",
        Timbre = 71 "Timbre/Harmonic Intensity",
        ReleaseTime = 72 "Release Time",
        AttackTime = 73 "Attack Time",
        Brightness = 74 "Brightness",
        DecayTime = 75 "Decay Time",
        VibratoRate = 76 "Vibrato Rate",
        VibratoDepth = 77 "Vibrato Depth",
        VibratoDelay = 78 "Vibrato Delay",
        SoundController10 = 79 "Sound Controller 10",
        ReverbSend = 91 "Reverb Send Level",
        Effects2 = 92 "Effects 2 Depth",
        ChorusSend = 93 "Chorus Send Level",
        Effects4 = 94 "Effects 4 Depth",
        Effects5 = 95 "Effects 5 Depth",
    }
);

names!(
    /// The registered parameters of the Piano Profile. The number is the index in the bank [`PianoControl::BANK`] (M2-126,
    /// section 8.3).
    PianoControl, U7, U7::get, U7::low_bits, {
        Size = 0x00 "Piano Size",
        Type = 0x01 "Piano Type",
        ScaleTuning = 0x02 "Scale Tuning (Temperament)",
        ScaleTonic = 0x03 "Scale Tonic (Temperament Key)",
        MinimumVelocity = 0x04 "Minimum Velocity to Render",
        DynamicRange = 0x05 "Dynamic Range",
        ReverbType = 0x06 "Simple Reverb Type",
        LidPosition = 0x07 "Lid Position",
        RenderingDelay = 0x08 "Rendering Delay",
        SoundGenerator = 0x09 "Sound Generator Selector",
        HighestDamper = 0x0A "Set Highest Note With a Damper",
        Mute = 0x20 "Sordino/Mute",
        StretchTuning = 0x21 "Stretch Tuning",
        UnisonWidth = 0x22 "Unison Width (Detune)",
        PedalNoise = 0x23 "Sustain Pedal Noise",
        DamperNoise = 0x24 "Damper Noise",
        HammerThump = 0x25 "Hammer Thump Amount",
        KeyReleaseNoise = 0x26 "Key Release Action Noise Amount",
        KeyDownNoise = 0x27 "Key Down Action Noise Amount",
        HammerHardness = 0x28 "Hammer Hardness",
        SoundBoardResonance = 0x29 "Sound Board Resonance Amount",
        StringResonance = 0x2A "Sympathetic String Resonance Amount",
        VelocityCurveOffset = 0x2B "Velocity Curve Offset Select",
        FixedVelocity = 0x2C "Set Fixed Velocity",
        ReverbSend = 0x2D "Simple Reverb Send Level",
    }
);

impl PianoControl {
    /// The bank that contains all of them, `41`.
    pub const BANK: U7 = U7::low_bits(0x41);
}

#[inline]
pub(super) fn read(packet: Packet) -> PacketMessage {
    let ([head, status, first, second], [a, b, c, d]) = (packet.first(), packet.second());
    let (key, low, value) = (U7::low_bits(first), U7::low_bits(second), u32::from_be_bytes([a, b, c, d]));
    // Start and end of a note share one path: a processor cannot predict which of the two comes, and a wrong guess costs more time
    // than all the rest of this function.
    if let 0x8 | 0x9 = status >> 4 {
        let (starts, velocity, data) = (status & 0x10 != 0, u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
        let attribute = match Attribute::from_parts(second, data) {
            Attribute::KeyVelocity(value) if !starts => Attribute::Reserved { kind: second, value },
            other => other,
        };
        let kind = if starts { Voice2Kind::NoteOn { key, velocity, attribute } } else { Voice2Kind::NoteOff { key, velocity, attribute } };
        return PacketMessage::Voice2(Voice2 { group: Group::low_bits(head), channel: Channel::low_bits(status), kind });
    }
    let kind = match status >> 4 {
        0x0 => Voice2Kind::RegisteredNoteControl { key, controller: NoteController::from_bits(second), value },
        0x1 => Voice2Kind::AssignableNoteControl { key, controller: second, value },
        0x2 => Voice2Kind::RegisteredControl { bank: key, index: low, value },
        0x3 => Voice2Kind::AssignableControl { bank: key, index: low, value },
        0x4 => Voice2Kind::RelativeRegisteredControl { bank: key, index: low, change: value.cast_signed() },
        0x5 => Voice2Kind::RelativeAssignableControl { bank: key, index: low, change: value.cast_signed() },
        0x6 => Voice2Kind::NotePitchBend { key, bend: value },
        0xA => Voice2Kind::KeyPressure { key, pressure: value },
        0xB => Voice2Kind::Control { controller: key, value },
        0xC => Voice2Kind::Program {
            program: U7::low_bits(a),
            bank: (second & 1 != 0).then_some(U14::from_parts(U7::low_bits(c), U7::low_bits(d))),
        },
        0xD => Voice2Kind::ChannelPressure { pressure: value },
        0xE => Voice2Kind::PitchBend { bend: value },
        0xF => Voice2Kind::NoteManagement { key, detach: second & 2 != 0, reset: second & 1 != 0 },
        _ => return PacketMessage::Reserved(packet),
    };
    PacketMessage::Voice2(Voice2 { group: Group::low_bits(head), channel: Channel::low_bits(status), kind })
}

impl Voice2 {
    /// The packet with this message.
    #[inline]
    #[must_use]
    pub fn packet(self) -> Packet {
        let note = |status: u8, key: U7, velocity: u16, attribute: Attribute| {
            let (kind, value) = attribute.parts();
            let ([a, b], [c, d]) = (velocity.to_be_bytes(), value.to_be_bytes());
            (status, key.get(), kind, [a, b, c, d])
        };
        let (status, first, second, data) = match self.kind {
            Voice2Kind::RegisteredNoteControl { key, controller, value } => (0x00, key.get(), controller.bits(), value.to_be_bytes()),
            Voice2Kind::AssignableNoteControl { key, controller, value } => (0x10, key.get(), controller, value.to_be_bytes()),
            Voice2Kind::RegisteredControl { bank, index, value } => (0x20, bank.get(), index.get(), value.to_be_bytes()),
            Voice2Kind::AssignableControl { bank, index, value } => (0x30, bank.get(), index.get(), value.to_be_bytes()),
            Voice2Kind::RelativeRegisteredControl { bank, index, change } => (0x40, bank.get(), index.get(), change.to_be_bytes()),
            Voice2Kind::RelativeAssignableControl { bank, index, change } => (0x50, bank.get(), index.get(), change.to_be_bytes()),
            Voice2Kind::NotePitchBend { key, bend } => (0x60, key.get(), 0, bend.to_be_bytes()),
            Voice2Kind::NoteOff { key, velocity, attribute } => note(0x80, key, velocity, attribute),
            Voice2Kind::NoteOn { key, velocity, attribute } => note(0x90, key, velocity, attribute),
            Voice2Kind::KeyPressure { key, pressure } => (0xA0, key.get(), 0, pressure.to_be_bytes()),
            Voice2Kind::Control { controller, value } => (0xB0, controller.get(), 0, value.to_be_bytes()),
            Voice2Kind::Program { program, bank: None } => (0xC0, 0, 0, [program.get(), 0, 0, 0]),
            Voice2Kind::Program { program, bank: Some(bank) } => (0xC0, 0, 1, [program.get(), 0, bank.high().get(), bank.low().get()]),
            Voice2Kind::ChannelPressure { pressure } => (0xD0, 0, 0, pressure.to_be_bytes()),
            Voice2Kind::PitchBend { bend } => (0xE0, 0, 0, bend.to_be_bytes()),
            Voice2Kind::NoteManagement { key, detach, reset } => (0xF0, key.get(), u8::from(detach) << 1 | u8::from(reset), [0; 4]),
        };
        Packet::two([0x40 | self.group.get(), status | self.channel.get(), first, second], data)
    }
}

impl Voice2Kind {
    /// The name in the standard.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::RegisteredNoteControl { .. } => "Registered Per-Note Controller",
            Self::AssignableNoteControl { .. } => "Assignable Per-Note Controller",
            Self::RegisteredControl { .. } => "Registered Controller (RPN)",
            Self::AssignableControl { .. } => "Assignable Controller (NRPN)",
            Self::RelativeRegisteredControl { .. } => "Relative Registered Controller (RPN)",
            Self::RelativeAssignableControl { .. } => "Relative Assignable Controller (NRPN)",
            Self::NotePitchBend { .. } => "Per-Note Pitch Bend",
            Self::NoteOff { .. } => "Note Off",
            Self::NoteOn { .. } => "Note On",
            Self::KeyPressure { .. } => "Poly Pressure",
            Self::Control { .. } => "Control Change",
            Self::Program { .. } => "Program Change",
            Self::ChannelPressure { .. } => "Channel Pressure",
            Self::PitchBend { .. } => "Pitch Bend",
            Self::NoteManagement { .. } => "Per-Note Management",
        }
    }
}

shown!(Voice2Kind);
