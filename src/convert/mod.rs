//! Converts a `.mid` (Standard MIDI File) to a `.midi2` (MIDI Clip File) and back.
//!
//! - [`Smf::to_clip`](crate::smf::Smf::to_clip) makes a clip, with the options in [`ToClip`].
//! - [`Clip::to_smf`](crate::clip::Clip::to_smf) makes a Standard MIDI File, with the options in [`ToSmf`].
//!
//! The two formats cannot hold the same things. So both functions return the new file and a list of
//! [`Change`]s: all that the new file says differently or not at all. The places in the list are those
//! in the old file.
//!
//! Three things are left out without an entry in the list, because nothing is lost: the events that name the port or the channel of
//! the next events (in a clip each message has its own group and channel), the end of each single track, and the parameter number
//! `7F 7F`, which means "no parameter".
//!
//! Uncertain or damaged content and notes without an end are refused, as [`Smf::write`](crate::smf::Smf::write) and
//! [`Clip::write`](crate::clip::Clip::write) refuse them. Decide about them first: `settle` accepts what is uncertain,
//! `leave_out_damaged` removes what is damaged, and [`Smf::end_notes`](crate::smf::Smf::end_notes) gives notes an end.
//!
//! Values are converted as the standard prescribes, for example velocity 64 of 127 to 32768 of 65535. (Default Translation: M2-104,
//! appendix D; scaling of values: M2-115.)
//!
//! ```
//! use midi_format::{
//!     convert::{ToClip, ToSmf},
//!     read::{ReadOptions, read},
//! };
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     // A file with a track name, a marker, a tempo of 100, a time signature of 3/4, and one note.
//!     let bytes = b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0MTrk\0\0\0\x2E\0\xFF\x03\x05Waltz\0\xFF\x06\x05Verse\0\xFF\x51\x03\x09\x27\xC0\
//!         \0\xFF\x58\x04\x03\x02\x18\x08\0\x90\x3C\x40\x83\x60\x80\x3C\x40\0\xFF\x2F\0";
//!     let smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("this is a clip")?;
//!
//!     let (clip, changes) = smf.to_clip(&ToClip::default())?;
//!     for event in clip.before.iter().chain(&clip.after) {
//!         println!("{event}");
//!     }
//!     for change in &changes {
//!         println!("to a clip, {change}");
//!     }
//!
//!     let (back, changes) = clip.to_smf(&ToSmf::default())?;
//!     for event in back.tracks.iter().flat_map(|track| &track.events) {
//!         println!("{event}");
//!     }
//!     for change in &changes {
//!         println!("to a standard file, {change}");
//!     }
//!     Ok(())
//! }
//! ```
//!
//! It prints:
//!
//! ```text
//! tick 0: group 1: Set Tempo, 600000.00 µs per quarter note
//! tick 0: group 1: Set Time Signature, 3/4
//! tick 0: group 1: MIDI Clip Name "Waltz"
//! tick 0: group 1: Set Metronome, click every 24 MIDI clocks
//! tick 0: group 1, channel 1: Note On, key 60, velocity 32768
//! tick 480: group 1, channel 1: Note Off, key 60, velocity 32768
//! to a clip, track 0, event 1: left out (not representable in the target format)
//! tick 0: name "Waltz"
//! tick 0: tempo, 600000 µs per quarter note
//! tick 0: time signature 3/4
//! tick 480: End of Track
//! tick 0: channel 1: Note On, key 60, velocity 64
//! tick 480: channel 1: Note Off, key 60, velocity 64
//! tick 480: End of Track
//! ```

mod channels;
mod ends;
mod keys;
mod lyrics;
mod to_clip;
mod to_smf;
mod unused;

pub use to_clip::{Groups, ToClip};
pub use to_smf::ToSmf;

#[doc(no_inline)]
pub use crate::smf::write::{At, Change, ChangeKind, EventPlace, LeftOut, NoLetter, Refusal, Why, WriteError, Written};

use alloc::vec::Vec;

use crate::{
    mem::{self, OutOfMemory},
    message::packet::Tonic,
    smf::build::BuildError,
};

/// What was made, or `None` if the format cannot hold it. Too little memory stays an error.
fn possible<T>(made: Result<T, BuildError>) -> Result<Option<T>, OutOfMemory> {
    match made {
        Ok(made) => Ok(Some(made)),
        Err(BuildError::Memory) => Err(OutOfMemory),
        Err(_) => Ok(None),
    }
}

/// Unwraps what was found possible before. If it is refused all the same, the whole conversion is refused, so that nothing gets
/// lost without an entry in the list.
fn needed<T>(made: Result<T, BuildError>, at: At) -> Result<T, WriteError> {
    if let Some(made) = possible(made)? {
        return Ok(made);
    }
    refused_for(at, Why::Impossible)
}

/// Refuses the conversion, with all reasons in the order of the file.
fn refused<T>(mut refusals: Vec<Refusal>) -> Result<T, WriteError> {
    mem::sort_by_key(&mut refusals, |refusal| refusal.at)?;
    Err(WriteError::Refused(refusals))
}

/// Refuses it for a single reason.
fn refused_for<T>(at: At, why: Why) -> Result<T, WriteError> {
    let mut refusals = Vec::new();
    mem::push(&mut refusals, Refusal { at, why })?;
    Err(WriteError::Refused(refusals))
}

/// The letter of the tonic of a major or minor key with so many sharps, or flats below 0.
fn tonic(sharps: i8, minor: bool) -> Option<Tonic> {
    // Each sharp more moves the tonic one place on in this row; without any it is C or A.
    const ROW: [Tonic; 7] = [Tonic::F, Tonic::C, Tonic::G, Tonic::D, Tonic::A, Tonic::E, Tonic::B];
    let place = sharps.checked_add(if minor { 4 } else { 1 })?.checked_rem_euclid(7)?;
    ROW.get(usize::try_from(place).ok()?).copied()
}
