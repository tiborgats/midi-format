//! Translates live messages between MIDI 1.0 and the channel messages of MIDI 2.0. To convert a file use `crate::convert`.
//!
//! - [`ToMidi2`] takes the messages of one MIDI 1.0 connection with its 16 channels, and gives the packets of one group.
//! - [`ToMidi1`] takes the packets of all 16 groups, and gives messages of MIDI 1.0.
//!
//! Pass each message as it comes, together with a closure. The closure gets the results in the order in which to send them.
//! There is at least one for every message: a translated message, "nothing to send yet", or what could not be translated.
//! [`AsMidi2`] and [`AsMidi1`] say what to do with each.
//!
//! Use one translator for the whole connection, because several messages of MIDI 1.0 can become one packet of MIDI 2.0. If you
//! have only a single message, put it into a packet as a message of MIDI 1.0: see [`Voice1`](crate::message::packet::Voice1).
//!
//! Both types have a fixed size, allocate no memory and use no clock.
//! ```
//! use midi_format::{
//!     live::{ByteStream, Live},
//!     translate::{AsMidi2, ToMidi2},
//!     value::Group,
//! };
//!
//! fn main() {
//!     let mut stream = ByteStream::new();
//!     let mut translation = ToMidi2::new(Group::MIN);
//!     let mut words = Vec::new();
//!     let mut take = |result| match result {
//!         AsMidi2::Packet(packet) | AsMidi2::Held(packet) | AsMidi2::Stepped(packet) => words.extend_from_slice(packet.words()),
//!         // Nothing to send yet: MIDI 2.0 puts this and later messages into one packet.
//!         AsMidi2::Kept => {}
//!         AsMidi2::Lost(loss) => println!("cannot be translated: {loss}"),
//!     };
//!     stream.read(&[0x90, 0x3C, 0x40], |live| match live {
//!         Live::Channel(message) => translation.channel(message, &mut take),
//!         Live::System(message) => translation.system(message, &mut take),
//!         Live::SysEx(part) => translation.sysex(part, &mut take),
//!         Live::Raw(byte) => println!("{byte:02X} has no meaning here; ignore it"),
//!         Live::Fault(fault) => println!("{fault}"),
//!     });
//!     // The velocity 40 (64 of 127) has become 8000 (32768 of 65535).
//!     assert_eq!(words, [0x4090_3C00, 0x8000_0000]);
//! }
//! ```
//!
//! The rules are those of the *Default Translation* of the standard (M2-104, UMP Format and MIDI 2.0 Protocol, Appendix D),
//! with the values of M2-115, Bit Scaling and Resolution.

mod to_midi1;
mod to_midi2;

pub use crate::parameter::Half;
pub use to_midi1::ToMidi1;
pub use to_midi2::ToMidi2;

use crate::{
    message::{
        ChannelMessage,
        packet::{Packet, SysEx7},
        system::SystemMessage,
    },
    parameter::NotChosen,
    scale::{down_32_to_14, up_14_to_32, zero_down_32_to_14, zero_up_14_to_32},
    value::{U7, U14},
};

/// A result of [`ToMidi2`]. Send the packets of `Packet`, `Held` and `Stepped`, in the order in which they come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AsMidi2 {
    /// Send it. It is the translation of the message just given, and has the same time.
    Packet(Packet),
    /// Send it. It sets a parameter to a value that came earlier, and that was kept because a controller 38 (Data Entry LSB)
    /// with the low half of the value could still follow.
    ///
    /// If you store times: it has the time of the last controller 6 (Data Entry MSB) before this call on the channel of the
    /// packet.
    Held(Packet),
    /// Send it, unless you want exactly the Default Translation of the standard: then leave it out. It has the time of the
    /// message just given.
    ///
    /// It sets a registered parameter to its new value after a controller 96 (Data Increment) or 97 (Data Decrement). The
    /// Default Translation sends only the controller itself, which comes before this as a `Packet`, but in MIDI 2.0 that does
    /// not change the parameter. The new value is calculated as RP-018 (Data Increment and Decrement) says.
    Stepped(Packet),
    /// Send nothing for now. The message just given goes into a later packet. This happens with
    ///
    /// - a bank: controller 0 or 32, sent with the next program change;
    /// - the number of a parameter: controllers 98 to 101, sent with its value. The number `7F 7F`, which means "no parameter",
    ///   is never sent;
    /// - a controller 6 (Data Entry MSB), which waits for a controller 38 (Data Entry LSB): see [`ToMidi2::flush`];
    /// - a controller 88 (High Resolution Velocity Prefix), sent with the next note (or dropped if followed by a Note On with
    ///   velocity 0);
    /// - a part of a System Exclusive message without data bytes.
    Kept,
    /// Something could not be translated: [`Loss`] says what. There is nothing to send; report it to the user or ignore it.
    Lost(Loss),
}

/// A result of [`ToMidi1`]. It belongs to the packet just given: it has the same time, and is for the group of that packet.
/// MIDI 1.0 has no groups, so each group needs a connection of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AsMidi1 {
    /// Send this channel message.
    Channel(ChannelMessage),
    /// Send this system message.
    System(SystemMessage),
    /// Send this System Exclusive message, or part of one, with `F0` before the first part and `F7` after the last.
    /// [`ByteWriter::sysex`](crate::live::ByteWriter::sysex) does this: pass it `SysExPart::from(&part)`.
    SysEx(SysEx7),
    /// Something could not be translated: [`Loss`] says what. Report it to the user or ignore it; only after
    /// [`Loss::SysExUnfinished`] you may have to act.
    Lost(Loss),
}

/// What a translation could not carry over. "To 2.0" is a loss that [`ToMidi2`] reports, "to 1.0" one that [`ToMidi1`] reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Loss {
    /// To 2.0: a status byte to which MIDI 1.0 gives no meaning (`F4`, `F5`, `F9` or `FD`). It was not sent.
    UndefinedStatus,
    /// To 2.0: a controller 6 (Data Entry MSB), 38 (Data Entry LSB), 96 (Data Increment) or 97 (Data Decrement) while no
    /// parameter is chosen. A 6 or 38 was not sent. A 96 or 97 was sent, but changes nothing in MIDI 2.0.
    ///
    /// To 1.0: a value for the parameter `7F/7F`, a number that means "no parameter" in MIDI 1.0. It was not sent.
    NoParameter,
    /// To 2.0: like [`Loss::NoParameter`], but only one half of the number of the parameter was chosen.
    ParameterHalf {
        /// The half that did not come.
        missing: Half,
    },
    /// To 2.0: a controller 38 (Data Entry LSB), which is the low half of a value, while the high half, controller 6 (Data
    /// Entry MSB), is not known. It was not sent, because one packet holds both.
    LowWithoutHigh,
    /// To 2.0: a controller 96 (Data Increment) or 97 (Data Decrement) for a parameter whose value is not known. The controller
    /// was sent, but changes nothing in MIDI 2.0.
    ///
    /// Only the value of the parameter that was set last on the channel is known. After such a step of a parameter of the
    /// manufacturer (NRPN) its value is not known either, because only the manufacturer knows how far a step goes (RP-018, Data
    /// Increment and Decrement).
    StepFromUnknown,
    /// To 2.0: nothing was lost, but a program change was sent with 0 for one half of the bank, because that half never came
    /// and the packet must state both.
    BankHalf {
        /// The half that did not come.
        missing: Half,
    },
    /// Both ways: a System Exclusive message ended before its last part, because another message interrupted it or its `F7` is
    /// missing. This comes before the results of the other message.
    ///
    /// If you send the results of [`ToMidi1`] with a [`ByteWriter`](crate::live::ByteWriter), first end the interrupted message
    /// there: pass [`ByteWriter::sysex`](crate::live::ByteWriter::sysex) an empty part that is not the first, with
    /// [`SysExEnd::Complete`](crate::live::SysExEnd::Complete) to write `F7` or [`SysExEnd::Cut`](crate::live::SysExEnd::Cut) to
    /// leave it out. Until then the writer refuses all but real-time messages.
    SysExUnfinished,
    /// Both ways: a part of a System Exclusive message whose beginning did not come, or that has already ended. It was not
    /// sent.
    SysExWithoutStart,
    /// To 2.0: a System Exclusive message without any data (`F0 F7`). It was not sent, because packets cannot express it.
    SysExEmpty,
    /// To 2.0: a part of a System Exclusive message with a byte above 127. The part was not sent, and the message ends there.
    SysExByte,
    /// To 1.0: the low bits of a value, because MIDI 1.0 has fewer. The message was sent, but translated back it would have a
    /// different value.
    Precision,
    /// To 1.0: the attribute of a note, such as its exact pitch. The note was sent.
    Attribute,
    /// To 1.0: a relative change of a parameter.
    RelativeController,
    /// To 1.0: a controller for a single note.
    NoteController,
    /// To 1.0: the pitch bend of a single note.
    NotePitchBend,
    /// To 1.0: a Per-Note Management message, which detaches a note from its controllers or resets them.
    NoteManagement,
    /// To 1.0: a utility packet (type 0), which holds a time or nothing.
    Utility,
    /// To 1.0: a System Exclusive 8 message or a part of one.
    SysEx8,
    /// To 1.0: a part of a Mixed Data Set.
    MixedDataSet,
    /// To 1.0: a tempo, time signature, metronome setting, key signature, chord or text (Flex Data).
    Flex,
    /// To 1.0: a message about the connection between two devices, or the start or end of a clip (UMP Stream).
    Stream,
    /// To 1.0: a packet to which the standard gives no meaning.
    Reserved,
    /// To 1.0: a packet with a value that is not allowed in it.
    Damaged,
    /// To 1.0: reserved bits that were set. The rest of the packet was translated.
    ReservedBits,
}

impl core::fmt::Display for Loss {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::UndefinedStatus => "undefined MIDI 1.0 status byte",
            Self::NoParameter => {
                "parameter value or step with no selectable parameter (none selected or 7F/7F null)"
            }
            Self::ParameterHalf {
                missing: Half::High,
            } => "parameter value or step without the high half of its number",
            Self::ParameterHalf { missing: Half::Low } => {
                "parameter value or step without the low half of its number"
            }
            Self::LowWithoutHigh => {
                "Data Entry LSB (CC 38) received without a preceding MSB (CC 6)"
            }
            Self::StepFromUnknown => "Data Increment/Decrement from an unknown parameter value",
            Self::BankHalf {
                missing: Half::High,
            } => "bank select missing its high half (filled with 0)",
            Self::BankHalf { missing: Half::Low } => {
                "bank select missing its low half (filled with 0)"
            }
            Self::SysExUnfinished => {
                "System Exclusive message interrupted before its terminating 0xF7"
            }
            Self::SysExWithoutStart => "System Exclusive continuation without a starting part",
            Self::SysExEmpty => "empty System Exclusive message (cannot be represented in UMP)",
            Self::SysExByte => {
                "byte above 127 (0x7F) inside a System Exclusive message, terminating it"
            }
            Self::Precision => "lower precision bits truncated to fit MIDI 1.0",
            Self::Attribute => "MIDI 2.0 note attribute (no MIDI 1.0 equivalent)",
            Self::RelativeController => {
                "MIDI 2.0 relative parameter change (no MIDI 1.0 equivalent)"
            }
            Self::NoteController => "MIDI 2.0 per-note controller (no MIDI 1.0 equivalent)",
            Self::NotePitchBend => "MIDI 2.0 per-note pitch bend (no MIDI 1.0 equivalent)",
            Self::NoteManagement => "MIDI 2.0 per-note management message (no MIDI 1.0 equivalent)",
            Self::Utility => "UMP utility packet (timing/NOOP)",
            Self::SysEx8 => "System Exclusive 8 message (8-bit SysEx, no MIDI 1.0 equivalent)",
            Self::MixedDataSet => "Mixed Data Set packet (no MIDI 1.0 equivalent)",
            Self::Flex => {
                "Flex Data message (tempo, meter, chord, or text; no MIDI 1.0 equivalent)"
            }
            Self::Stream => "UMP Stream message (endpoint or clip control; no MIDI 1.0 equivalent)",
            Self::Reserved => "reserved UMP packet",
            Self::Damaged => "damaged UMP packet",
            Self::ReservedBits => "non-zero reserved bits dropped",
        })
    }
}

impl Loss {
    const fn of(reason: NotChosen) -> Self {
        match reason {
            NotChosen::NoNumber => Self::NoParameter,
            NotChosen::HalfNumber { missing } => Self::ParameterHalf { missing },
        }
    }
}

/// Registered parameters with an index of 0 to 31 hold units, so zeros are appended to them (M2-115 section 4.1).
const fn has_units(index: U7) -> bool {
    index.get() < 32
}

const fn registered_up(index: U7, value: U14) -> u32 {
    if has_units(index) {
        zero_up_14_to_32(value)
    } else {
        up_14_to_32(value)
    }
}

const fn registered_down(bank: U7, index: U7, value: u32) -> U14 {
    // The low bits of these are undefined and shall be ignored (M2-104 section 7.4.7.1), so they must not round it up.
    let ignores_low_bits = bank.get() == 0 && matches!(index.get(), 0 | 2 | 3 | 4 | 6);
    if has_units(index) && !ignores_low_bits {
        zero_down_32_to_14(value)
    } else {
        down_32_to_14(value)
    }
}

/// The bit of a channel or a group, whose number has four bits.
fn bit(number: u8) -> u16 {
    1_u16.wrapping_shl(u32::from(number))
}
