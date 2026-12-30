//! Programs whose files always have a certain mistake, and what to accept to read their files.
//!
//! A program is listed only if its mistake is documented, and only if it is a [`Habit`], a mistake that the reader would
//! otherwise take for damage. Files with other mistakes need no setting.

use crate::habit::{Habit, Habits};

/// A program or library whose files always have a certain mistake.
///
/// If you know that a file comes from one of them, read it with `options.with_accept(program.habits())`: see
/// `ReadOptions`.
///
/// ```
/// use midi_format::program::Program;
///
/// for program in Program::ALL {
///     println!("{program}: see {}", program.source());
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Program {
    /// EZdrummer by Toontrack: leaves out the status byte of an event after a meta event.
    EzDrummer,
    /// The C++ library midifile before October 2016: delta times of five bytes, which are too large.
    Midifile,
    /// The Python library mido: writes the live message Active Sensing (`FE`) into the file. It also writes Reset (`FF`), which
    /// reads as a meta event and cannot be accepted.
    Mido,
    /// The library ocaml-mm of Savonet, with which Liquidsoap writes its files: no End of Track.
    OcamlMm,
    /// The game music converter opends: Note Offs after End of Track. It also writes System Exclusive events without their
    /// length, which cannot be accepted.
    Opends,
    /// Old versions of the Python library `pretty_midi`: delta times above the limit.
    PrettyMidi,
    /// The game music converter XMI2MID.exe: tracks that are a few bytes shorter than they state.
    Xmi2Mid,
}

impl Program {
    /// All programs in this list.
    pub const ALL: &[Self] = &[
        Self::EzDrummer,
        Self::Midifile,
        Self::Mido,
        Self::OcamlMm,
        Self::Opends,
        Self::PrettyMidi,
        Self::Xmi2Mid,
    ];

    /// What to put into `ReadOptions::accept` for files of this program.
    #[must_use]
    pub const fn habits(self) -> Habits {
        Habits::NONE.with(match self {
            Self::EzDrummer => Habit::StatusLeftOutAfterMeta,
            Self::Midifile | Self::PrettyMidi => Habit::DeltaTimeTooLarge,
            Self::Mido => Habit::SystemMessageAsEvent,
            Self::OcamlMm => Habit::EndOfTrackMissing,
            Self::Opends => Habit::EventsAfterEndOfTrack,
            Self::Xmi2Mid => Habit::TrackLengthWrong,
        })
    }

    /// The address of the web page that documents its mistake.
    #[must_use]
    pub const fn source(self) -> &'static str {
        match self {
            Self::EzDrummer => "https://github.com/stump/libsmf/issues/8",
            Self::Midifile => "https://github.com/craigsapp/midifile/issues/27",
            Self::Mido => "https://github.com/mido/mido/issues/685",
            Self::OcamlMm => "https://github.com/savonet/ocaml-mm/issues/22",
            Self::Opends => "https://github.com/VirInvictus/opends/issues/40",
            Self::PrettyMidi => "https://github.com/craffel/pretty-midi/issues/49",
            Self::Xmi2Mid => "https://github.com/mido/mido/issues/480",
        }
    }
}
