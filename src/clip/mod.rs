//! MIDI Clip Files (`.midi2`), the file format of MIDI 2.0: reading, building and writing.
//!
//! The messages in a clip have finer values than those of a `.mid`: a velocity has 65,536 steps instead of 128. A clip has no
//! tracks. It has a single list of messages, most of them for one of 16 *groups* with 16 channels each.
//!
//! A [`Clip`] is a single timeline divided into six sections, with all times in ticks (fractions of a quarter note) from the start
//! of the file:
//!
//! | Field | Section | Purpose |
//! |---|---|---|
//! | [`Clip::ticks_per_quarter`] | Header timing | Tick resolution (`None` if missing or 0 in a damaged clip) |
//! | [`Clip::profiles`] | Profile setup | MIDI-CI `Set Profile On` messages (tick 0) |
//! | [`Clip::before`] | Pre-clip state | Initial tempos, time signatures, programs, and controllers |
//! | [`Clip::start`] | `Start of Clip` | Tick where the musical content begins |
//! | [`Clip::after`] | Clip body | The musical events (notes, controllers, mid-clip tempo and time signature changes) |
//! | [`Clip::end`] / [`Clip::after_end`] | `End of Clip` & trailing | End tick plus any trailing messages found after `End of Clip` |
//!
//! | You want to | Use |
//! |---|---|
//! | read a clip | [`read`](crate::read::read), then [`Reading::into_clip`](crate::read::Reading::into_clip) |
//! | get the time and the values of a message | [`ClipEvent::tick`], [`ClipMessage::message`] |
//! | get the bytes of a long message such as a text | [`ClipMessage::data`] |
//! | get notes with start and end, seconds, bars | convert it first: [`Clip::to_smf`], then [`Smf::music`](crate::smf::Smf::music) |
//! | build a clip | [`Clip::new`], [`Clip::add_before`], [`Clip::add_after`]; what you add is in the clip only after `done()` |
//! | accept what the reader found uncertain | [`Clip::settle`] |
//! | remove what is damaged | [`Clip::leave_out_damaged`] |
//! | keep or remove what comes after the end | [`Clip::take_in_after_end`], [`Clip::leave_out_after_end`] |
//! | close open notes | [`Clip::end_open_notes`] |
//! | move tempos and time signatures to allowed places | [`Clip::settle_places`] |
//! | write a clip | [`Clip::write`] |
//! | convert from and to a `.mid` | [`Smf::to_clip`](crate::smf::Smf::to_clip), [`Clip::to_smf`]: see [`convert`](crate::convert) |
//!
//! **Tempos and time signatures have fixed places:** a tempo is allowed only on a MIDI clock, every 24th of a quarter note, and a
//! time signature only at the start of a bar. [`Clip::write`] refuses a clip that has them elsewhere, and lists them with
//! everything else that the standard (MIDI Clip File, M2-116, version 1.0) forbids.
//!
//! ```
//! use std::num::{NonZeroU8, NonZeroU16};
//!
//! use midi_format::{
//!     clip::{Clip, build::NewClipNote},
//!     read::{ReadOptions, read},
//!     value::{Channel, Group, U7},
//! };
//!
//! /// Ticks in a quarter note: the unit of all times below.
//! const TICKS: NonZeroU16 = NonZeroU16::new(480).unwrap();
//! const THREE: NonZeroU8 = NonZeroU8::new(3).unwrap();
//! const GROUP: Group = Group::from_number(1).unwrap();
//! const CHANNEL: Channel = Channel::from_number(1).unwrap();
//! const MIDDLE_C: U7 = U7::new(60).unwrap();
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let mut clip = Clip::new(TICKS);
//!     // Settings that apply before the music begins: tempo, time signature (here 3/4), instruments, volumes.
//!     let mut before = clip.add_before();
//!     before.tempo_bpm(0, GROUP, 90)?;
//!     before.time_signature(0, GROUP, THREE, 4)?;
//!     before.done()?;
//!     // The music.
//!     let mut music = clip.add_after();
//!     let (group, channel, key) = (GROUP, CHANNEL, MIDDLE_C);
//!     music.note(&NewClipNote::new(0, 480, group, channel, key, 0xC000))?;
//!     music.tempo_bpm(490, GROUP, 120)?;
//!     music.done()?;
//!     // The clip ends with the first bar.
//!     clip.set_end(1440)?;
//!
//!     // The format allows a tempo change only at every 24th of a quarter note, here every 20 ticks. This moves the one at tick 490.
//!     for moved in clip.settle_places()? {
//!         println!("{moved}");
//!     }
//!     let written = clip.write()?;
//!
//!     let clip = read(&written.bytes, &ReadOptions::new(10_000_000))?.into_clip().ok_or("not a clip")?;
//!     for event in clip.before.iter().chain(&clip.after) {
//!         println!("{event}");
//!     }
//!     Ok(())
//! }
//! ```
//!
//! It prints:
//!
//! ```text
//! event 2 after the start: moved from tick 490 to tick 480, 10 ticks earlier
//! tick 0, bytes 0x10 to 0x23: group 1: Set Tempo, 666666.67 µs per quarter note
//! tick 0, bytes 0x24 to 0x37: group 1: Set Time Signature, 3/4
//! tick 0, bytes 0x4c to 0x57: group 1, channel 1: Note On, key 60, velocity 49152
//! tick 480, bytes 0x58 to 0x63: group 1, channel 1: Note Off, key 60, velocity 32768
//! tick 480, bytes 0x64 to 0x77: group 1: Set Tempo, 500000.00 µs per quarter note
//! ```
//!
//! # What a damaged clip does not show
//!
//! The report of the reader is less complete for a clip than for a `.mid`. All packets have a fixed size and there is no checksum,
//! so after a changed byte the rest can still be read, and a key, a value or a time is wrong without a finding. Missing whole
//! packets are mostly not noticed either; a single lost or added byte nearly always is. If a clip must arrive unchanged, send a
//! checksum with it. `docs/unseen-damage.md` has the measurements.

pub mod build;
pub(crate) mod model;
mod parts;
mod plan;
pub(crate) mod read;
mod rules;
pub mod write;

pub use model::{Clip, ClipEvent, ClipMessage, ClipPlace};
pub(crate) use rules::{Beat, Grid, common_divisor};
