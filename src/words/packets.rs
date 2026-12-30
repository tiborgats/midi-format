//! What the packets of MIDI 2.0 contain.

use core::{
    fmt,
    num::{NonZeroU8, NonZeroU32},
};

use super::{Many, Ticks};
use crate::{
    message::packet::{
        Accidental, Address, Attribute, BassNote, Chord, ChordKind, Denominator, Flex, FlexKind,
        FlexTimeSignature, Packet, PacketMessage, SysEx8Part, Tonic, Utility, Voice2, Voice2Kind,
    },
    names::{controller_name, registered_parameter_name},
    value::Channel,
};

/// The words of the packet in hexadecimal digits: `40903C00 C0000000`.
impl fmt::Display for Packet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut between = "";
        for word in self.words() {
            write!(f, "{between}{word:08X}")?;
            between = " ";
        }
        Ok(())
    }
}

/// The group and the channel, counted from 1, the name in the standard, and the values: `group 1, channel 1: Note On, key 60,
/// velocity 49152`. For a part of a long message the number of bytes is printed, for messages about the connection itself (UMP
/// Stream) only the name.
impl fmt::Display for PacketMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(group) = self.packet().group() {
            write!(f, "group {}", group.number())?;
            match channel_of(self) {
                Some(channel) => write!(f, ", channel {}: ", channel.number())?,
                None => f.write_str(": ")?,
            }
        }
        match self {
            Self::Utility(message) => utility(message, f),
            Self::System(system) => write!(f, "{}", system.message),
            Self::Voice1(voice) => voice.message.kind.fmt(f),
            Self::Voice2(voice) => voice2(&voice.kind, f),
            Self::SysEx7(part) => write!(
                f,
                "System Exclusive (7-Bit), {} ({})",
                Many(part.bytes().len(), "byte"),
                part.form
            ),
            Self::SysEx8(message) => match &message.part {
                SysEx8Part::Data(form, bytes) => write!(
                    f,
                    "System Exclusive 8, {} ({form})",
                    Many(bytes.len(), "byte")
                ),
                SysEx8Part::BrokenOff => f.write_str("System Exclusive 8, cancelled by the sender"),
            },
            Self::MixedHeader(_) => f.write_str("Mixed Data Set Header"),
            Self::MixedPayload(_) => f.write_str("Mixed Data Set Payload"),
            Self::Flex(message) => flex(&message.kind, f),
            Self::Stream(message) => write!(f, "{message}"),
            Self::Reserved(packet) => write!(f, "reserved packet {packet}"),
            Self::Damaged(packet) => write!(f, "damaged packet {packet}"),
        }
    }
}

/// The channel in the group. `None` for messages that are not for a single channel.
pub(super) const fn channel_of(message: &PacketMessage) -> Option<Channel> {
    match message {
        PacketMessage::Voice1(voice) => Some(voice.message.channel),
        PacketMessage::Voice2(voice) => Some(voice.channel),
        PacketMessage::Flex(Flex {
            address: Address::Channel(channel),
            ..
        }) => Some(*channel),
        _ => None,
    }
}

/// The group, the channel, and the message.
impl fmt::Display for Voice2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        PacketMessage::Voice2(*self).fmt(f)
    }
}

fn utility(message: &Utility, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{message}")?;
    match message {
        Utility::Noop => Ok(()),
        Utility::JrClock(time) | Utility::JrTimestamp(time) => {
            write!(f, ", {time} (units of 1/31,250 s)")
        }
        Utility::TicksPerQuarter(Some(ticks)) => write!(f, ", {ticks}"),
        Utility::TicksPerQuarter(None) => f.write_str(", 0 (invalid)"),
        Utility::DeltaClockstamp(ticks) => write!(f, ", {}", Ticks(ticks.get().into())),
    }
}

fn voice2(kind: &Voice2Kind, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{kind}")?;
    match kind {
        Voice2Kind::RegisteredNoteControl {
            key,
            controller,
            value,
        } => write!(f, ", key {}, {controller}, value {value}", key.get()),
        Voice2Kind::AssignableNoteControl {
            key,
            controller,
            value,
        } => {
            write!(
                f,
                ", key {}, controller {controller}, value {value}",
                key.get()
            )
        }
        Voice2Kind::RegisteredControl { bank, index, value } => {
            write!(f, " {}/{}", bank.get(), index.get())?;
            named(registered_parameter_name(*bank, *index), f)?;
            write!(f, ", value {value}")
        }
        Voice2Kind::AssignableControl { bank, index, value } => {
            write!(f, " {}/{}, value {value}", bank.get(), index.get())
        }
        Voice2Kind::RelativeRegisteredControl {
            bank,
            index,
            change,
        } => {
            write!(f, " {}/{}", bank.get(), index.get())?;
            named(registered_parameter_name(*bank, *index), f)?;
            write!(f, ", by {change}")
        }
        Voice2Kind::RelativeAssignableControl {
            bank,
            index,
            change,
        } => write!(f, " {}/{}, by {change}", bank.get(), index.get()),
        Voice2Kind::NotePitchBend { key, bend } => {
            let offset = i64::from(*bend).saturating_sub(0x8000_0000);
            write!(f, ", key {}, {bend} ({offset:+})", key.get())
        }
        Voice2Kind::NoteOff {
            key,
            velocity,
            attribute,
        }
        | Voice2Kind::NoteOn {
            key,
            velocity,
            attribute,
        } => {
            write!(f, ", key {}, velocity {velocity}", key.get())?;
            match (attribute, attribute.name()) {
                (Attribute::None, _) => Ok(()),
                (_, Some(name)) => write!(f, ", with {name}"),
                (_, None) => f.write_str(", with a reserved attribute type"),
            }
        }
        Voice2Kind::KeyPressure { key, pressure } => {
            write!(f, ", key {}, pressure {pressure}", key.get())
        }
        Voice2Kind::Control { controller, value } => {
            write!(f, ", controller {}", controller.get())?;
            named(controller_name(*controller), f)?;
            write!(f, ", value {value}")
        }
        Voice2Kind::Program { program, bank } => {
            write!(f, ", program {}", program.get())?;
            bank.map_or(Ok(()), |bank| write!(f, ", bank {}", bank.get()))
        }
        Voice2Kind::ChannelPressure { pressure } => write!(f, ", pressure {pressure}"),
        Voice2Kind::PitchBend { bend } => {
            let offset = i64::from(*bend).saturating_sub(0x8000_0000);
            write!(f, ", {bend} ({offset:+})")
        }
        Voice2Kind::NoteManagement { key, detach, reset } => {
            write!(f, ", key {}", key.get())?;
            f.write_str(if *detach { ", detach controllers" } else { "" })?;
            f.write_str(if *reset { ", reset controllers" } else { "" })
        }
    }
}

/// A name in brackets, where there is one.
fn named(name: Option<&str>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    name.map_or(Ok(()), |name| write!(f, " ({name})"))
}

fn flex(kind: &FlexKind, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    /// Units of 10 ns in a microsecond.
    const UNITS: NonZeroU32 = match NonZeroU32::new(100) {
        Some(units) => units,
        None => NonZeroU32::MIN,
    };
    write!(f, "{kind}")?;
    match kind {
        FlexKind::Tempo(None) => f.write_str(", 0 (invalid tempo)"),
        FlexKind::Tempo(Some(tempo)) => {
            write!(
                f,
                ", {}.{:02} µs per quarter note",
                tempo.get() / UNITS,
                tempo.get() % UNITS
            )
        }
        FlexKind::TimeSignature(meter) => write!(f, ", {meter}"),
        FlexKind::Metronome(metronome) => write!(
            f,
            ", click every {}",
            Many(metronome.clocks_in_click.into(), "MIDI clock")
        ),
        FlexKind::KeySignature(key) => {
            match key.sharps.get() {
                Some(sharps @ ..0) => {
                    write!(f, ", {}", Many(sharps.unsigned_abs().into(), "flat"))?
                }
                Some(sharps) => write!(f, ", {}", Many(sharps.unsigned_abs().into(), "sharp"))?,
                None => f.write_str(", not a standard key signature")?,
            }
            f.write_str(", tonic ")?;
            note(
                key.tonic,
                key.accidental().unwrap_or(Accidental::Natural),
                f,
            )
        }
        FlexKind::Chord(name) => {
            f.write_str(", ")?;
            chord(name, f)
        }
        FlexKind::Text { form, bytes, .. } => write!(f, ", {} ({form})", Many(bytes.len(), "byte")),
    }
}

/// The upper and the lower number: `6/8`.
impl fmt::Display for FlexTimeSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/", self.numerator.map_or(0, NonZeroU8::get))?;
        match (self.denominator, self.denominator.number()) {
            (_, Some(number)) => write!(f, "{number}"),
            (Denominator::Power(power), None) => write!(f, "2^{}", power.get()),
            (Denominator::NotStandard, None) => f.write_str("(no standard note value)"),
        }
    }
}

/// A letter and its accidental, as `C` and `F Sharp`.
fn note(tonic: Tonic, accidental: Accidental, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{tonic}")?;
    if accidental == Accidental::Natural {
        Ok(())
    } else {
        write!(f, " {accidental}")
    }
}

/// The root, the kind and the bass. Whether there are alterations is printed, but not which.
fn chord(chord: &Chord, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if chord.kind == ChordKind::None && chord.bass == BassNote::SameAsTonic {
        return write!(f, "{}", chord.kind);
    }
    note(chord.tonic, chord.accidental, f)?;
    write!(f, " {}", chord.kind)?;
    let altered = chord
        .alterations
        .iter()
        .chain(&chord.bass_alterations)
        .any(|one| one.kind.bits().get() != 0);
    f.write_str(if altered { " with alterations" } else { "" })?;
    match chord.bass {
        BassNote::SameAsTonic => Ok(()),
        BassNote::Note { accidental, tonic } => {
            f.write_str(" over ")?;
            note(tonic, accidental, f)
        }
    }
}
