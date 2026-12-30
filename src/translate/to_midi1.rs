//! From MIDI 2.0 to MIDI 1.0.

use super::{AsMidi1, Loss, bit, registered_down, registered_up};
use crate::{
    message::{
        ChannelKind, ChannelMessage,
        packet::{Attribute, Packet, PacketMessage, Voice2Kind, is_real_time},
    },
    scale::{down_16_to_7, down_32_to_7, down_32_to_14, down_32_to_16, up_7_to_16, up_7_to_32, up_14_to_32},
    value::{U7, U14},
};

/// Translates MIDI 2.0 packets of all groups into messages of MIDI 1.0.
///
/// MIDI 1.0 has no groups: the results of a packet are for its group, and each group needs a connection of its own.
///
/// - Channel messages of MIDI 1.0 that come in packets are passed on unchanged.
/// - A Note On with velocity 0, which begins a note in MIDI 2.0, gets at least velocity 1, because 0 would end the note.
/// - One packet can become up to four messages, such as the controllers that set a parameter.
/// - A value for the parameter `7F/7F` is not sent ([`Loss::NoParameter`]): in MIDI 1.0 that number means "no parameter".
///
/// ```
/// use midi_format::{live::PacketStream, translate::{AsMidi1, ToMidi1}};
///
/// let mut stream = PacketStream::new();
/// let mut translation = ToMidi1::new();
/// let mut bytes = Vec::new();
/// stream.read(&[0x4090_3C00, 0x8000_0000], |packet| {
///     translation.packet(packet, |result| match result {
///         AsMidi1::Channel(message) => bytes.extend_from_slice(message.to_bytes().as_slice()),
///         AsMidi1::System(message) => bytes.extend_from_slice(message.to_bytes().as_slice()),
///         AsMidi1::SysEx(part) => println!("{} bytes of System Exclusive", part.bytes().len()),
///         AsMidi1::Lost(loss) => println!("cannot be translated: {loss}"),
///     });
/// });
/// assert_eq!(bytes, [0x90, 0x3C, 0x40]);
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct ToMidi1 {
    fine_velocity: bool,
    /// The groups in which a System Exclusive message is open, one bit for each.
    sysex: u16,
}

/// The channel messages that one of MIDI 2.0 becomes, at most four, and what is lost of it.
struct Fallen {
    messages: [Option<ChannelKind>; 4],
    attribute: bool,
    precision: bool,
}

impl Default for ToMidi1 {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl ToMidi1 {
    /// The largest number of results of one packet: a System Exclusive message that was interrupted, four controllers, and two
    /// losses.
    pub const MOST: usize = 7;

    /// A translation that gives velocities 7 bits, which every receiver understands.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self { fine_velocity: false, sysex: 0 }
    }

    /// A translation that gives velocities 14 bits: before each note it sends a controller 88 (High Resolution Velocity Prefix)
    /// with the low seven. Only for receivers that support this controller (CA-031, High Resolution Velocity Prefix).
    #[inline]
    #[must_use]
    pub const fn with_fine_velocity() -> Self {
        Self { fine_velocity: true, sysex: 0 }
    }

    /// Forgets the System Exclusive messages that have begun. Call it after an interruption of the connection.
    #[inline]
    pub const fn reset(&mut self) {
        self.sysex = 0;
    }

    /// Translates a packet. Gives at most [`ToMidi1::MOST`] results.
    pub fn packet(&mut self, packet: Packet, mut each: impl FnMut(AsMidi1)) {
        let message = packet.message();
        let part = match message {
            PacketMessage::SysEx7(part) => Some(part),
            _ => None,
        };
        // Any other packet of the group but one of real time ends the message (M2-104 section 7.7.1), a damaged part too,
        // because the bytes behind it would seem to follow those before it.
        let goes_on = is_real_time(packet) || part.is_some_and(|part| !part.form.is_first());
        // A packet without a group has nothing to do with these messages.
        let group = packet.group().map_or(0, |group| bit(group.get()));
        let was_open = self.sysex & group != 0;
        if was_open && !goes_on {
            each(AsMidi1::Lost(Loss::SysExUnfinished));
        }
        let is_open = match part {
            Some(part) => (was_open || part.form.is_first()) && !part.form.is_last(),
            None => was_open && goes_on,
        };
        self.sysex = if is_open { self.sysex | group } else { self.sysex & !group };
        let loss = match message {
            PacketMessage::Voice2(message) => {
                match self.fall(message.kind) {
                    Ok(fallen) => {
                        for kind in fallen.messages.iter().flatten() {
                            each(AsMidi1::Channel(ChannelMessage { channel: message.channel, kind: *kind }));
                        }
                        if fallen.attribute {
                            each(AsMidi1::Lost(Loss::Attribute));
                        }
                        if fallen.precision {
                            each(AsMidi1::Lost(Loss::Precision));
                        }
                        None
                    }
                    Err(loss) => Some(loss),
                }
            }
            PacketMessage::Voice1(message) => {
                each(AsMidi1::Channel(message.message));
                None
            }
            PacketMessage::System(message) => {
                each(AsMidi1::System(message.message));
                None
            }
            PacketMessage::SysEx7(part) if was_open || part.form.is_first() => {
                each(AsMidi1::SysEx(part));
                None
            }
            PacketMessage::SysEx7(_) => Some(Loss::SysExWithoutStart),
            PacketMessage::Utility(_) => Some(Loss::Utility),
            PacketMessage::SysEx8(_) => Some(Loss::SysEx8),
            PacketMessage::MixedHeader(_) | PacketMessage::MixedPayload(_) => Some(Loss::MixedDataSet),
            PacketMessage::Flex(_) => Some(Loss::Flex),
            PacketMessage::Stream(_) => Some(Loss::Stream),
            PacketMessage::Reserved(_) => Some(Loss::Reserved),
            PacketMessage::Damaged(_) => Some(Loss::Damaged),
        };
        match loss {
            Some(loss) => each(AsMidi1::Lost(loss)),
            None if message.lacks_bits_of(packet) => each(AsMidi1::Lost(Loss::ReservedBits)),
            None => {}
        }
    }

    fn fall(&self, message: Voice2Kind) -> Result<Fallen, Loss> {
        // A value is exact if the way up gives it back.
        let one = |kind, exact: bool| Fallen { messages: [Some(kind), None, None, None], attribute: false, precision: !exact };
        Ok(match message {
            Voice2Kind::NoteOff { key, velocity, attribute } => {
                self.note(velocity, U14::MIN, attribute, |velocity| ChannelKind::NoteOff { key, velocity })
            }
            // Velocity 0 would end the note, so the smallest is 1 (D.2.1).
            Voice2Kind::NoteOn { key, velocity, attribute } => {
                self.note(velocity, U14::from_parts(U7::low_bits(1), U7::MIN), attribute, |velocity| ChannelKind::NoteOn { key, velocity })
            }
            Voice2Kind::KeyPressure { key, pressure } => {
                let low = down_32_to_7(pressure);
                one(ChannelKind::KeyPressure { key, pressure: low }, up_7_to_32(low) == pressure)
            }
            Voice2Kind::Control { controller, value } => {
                let low = down_32_to_7(value);
                one(control(controller.get(), low), up_7_to_32(low) == value)
            }
            Voice2Kind::ChannelPressure { pressure } => {
                let low = down_32_to_7(pressure);
                one(ChannelKind::ChannelPressure { pressure: low }, up_7_to_32(low) == pressure)
            }
            Voice2Kind::PitchBend { bend } => {
                let low = down_32_to_14(bend);
                one(ChannelKind::PitchBend { bend: low }, up_14_to_32(low) == bend)
            }
            Voice2Kind::Program { program, bank: None } => one(ChannelKind::Program { program }, true),
            Voice2Kind::Program { program, bank: Some(bank) } => Fallen {
                messages: [Some(control(0, bank.high())), Some(control(32, bank.low())), Some(ChannelKind::Program { program }), None],
                attribute: false,
                precision: false,
            },
            // In MIDI 1.0 this number chooses no parameter (null), so a receiver ignores the value.
            Voice2Kind::RegisteredControl { bank: U7::MAX, index: U7::MAX, .. }
            | Voice2Kind::AssignableControl { bank: U7::MAX, index: U7::MAX, .. } => return Err(Loss::NoParameter),
            Voice2Kind::RegisteredControl { bank, index, value } => {
                let low = registered_down(bank, index, value);
                parameter([control(101, bank), control(100, index)], low, registered_up(index, low) == value)
            }
            Voice2Kind::AssignableControl { bank, index, value } => {
                let low = down_32_to_14(value);
                parameter([control(99, bank), control(98, index)], low, up_14_to_32(low) == value)
            }
            Voice2Kind::RelativeRegisteredControl { .. } | Voice2Kind::RelativeAssignableControl { .. } => {
                return Err(Loss::RelativeController);
            }
            Voice2Kind::RegisteredNoteControl { .. } | Voice2Kind::AssignableNoteControl { .. } => return Err(Loss::NoteController),
            Voice2Kind::NotePitchBend { .. } => return Err(Loss::NotePitchBend),
            Voice2Kind::NoteManagement { .. } => return Err(Loss::NoteManagement),
        })
    }

    /// A note with its velocity in 7 bits, or in 14 with controller 88 before it, but not below `smallest`.
    fn note(&self, velocity: u16, smallest: U14, attribute: Attribute, note: impl FnOnce(U7) -> ChannelKind) -> Fallen {
        let (messages, exact) = if self.fine_velocity {
            let [high, low] = velocity.to_be_bytes();
            let fine = down_32_to_14(u32::from_be_bytes([high, low, 0, 0])).max(smallest);
            ([Some(control(88, fine.low())), Some(note(fine.high())), None, None], down_32_to_16(up_14_to_32(fine)) == velocity)
        } else {
            let coarse = down_16_to_7(velocity).max(smallest.high());
            ([Some(note(coarse)), None, None, None], up_7_to_16(coarse) == velocity)
        };
        Fallen { messages, attribute: attribute != Attribute::None, precision: !exact }
    }
}

const fn control(number: u8, value: U7) -> ChannelKind {
    ChannelKind::Control { controller: U7::low_bits(number), value }
}

const fn parameter(number: [ChannelKind; 2], value: U14, exact: bool) -> Fallen {
    let [high, low] = number;
    let messages = [Some(high), Some(low), Some(control(6, value.high())), Some(control(38, value.low()))];
    Fallen { messages, attribute: false, precision: !exact }
}
