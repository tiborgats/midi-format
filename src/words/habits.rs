//! The mistakes of programs, and the names of these programs.

use super::said;
use crate::{habit::Habit, program::Program};

said!(/// What is wrong in the file.
    Habit, {
    Self::EndOfTrackMissing => "track is missing its End of Track marker",
    Self::StatusLeftOutAfterMeta => "event after a meta event omits its status byte (invalid running status)",
    Self::StatusLeftOutAfterSysEx => "event after a System Exclusive event omits its status byte (invalid running status)",
    Self::TrackLengthWrong => "stated track length is wrong",
    Self::EventsAfterEndOfTrack => "events appear after End of Track",
    Self::DataByteAbove127 => "event data byte is above 127 (0x7F)",
    Self::SystemMessageAsEvent => "live system message is stored as a track event (forbidden in MIDI files)",
    Self::StatusInSysEx => "System Exclusive event contains a byte above 127 (0x7F)",
    Self::DeltaTimeTooLarge => "delta time exceeds the 28-bit maximum",
    Self::LooseBytes => "loose bytes outside chunks",
});

said!(/// The name that its makers give it.
    Program, {
    Self::EzDrummer => "EZdrummer",
    Self::Midifile => "midifile",
    Self::Mido => "mido",
    Self::OcamlMm => "ocaml-mm",
    Self::Opends => "opends",
    Self::PrettyMidi => "pretty_midi",
    Self::Xmi2Mid => "XMI2MID.exe",
});
