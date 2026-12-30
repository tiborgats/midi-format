//! Standard MIDI Files (`.mid`, `.rmi`): what is in one, and how to create, change and write it.
//!
//! [`read`](crate::read::read) gives you a file as an [`Smf`]; [`Smf::new`] gives you an empty one.
//!
//! | Part | What it is |
//! |---|---|
//! | [`Smf::tracks`] | the list of [`Track`]s. A track has a list of [`Event`]s, in the order of the file |
//! | [`Event`] | when something happens ([`Event::tick`]) and what ([`What`]): a note begins or ends, the tempo changes, a lyric ... |
//! | [`Tick`] | a time in ticks, always counted from the start of the track |
//! | [`Division`] | how long a tick is: mostly a fraction of a quarter note, such as 1/480. Tempo events say how long a quarter note is |
//! | [`Format`] | how the tracks belong together: they play at the same time, or each is a piece of its own |
//!
//! A note is two events: its start and its end. For whole notes with a length, seconds, bars and lyrics as text use
//! [`Smf::music`].
//!
//! - [`build`] creates a file, adds notes and other events, and accepts or removes what the reader found uncertain or
//!   damaged.
//! - [`edit`] changes a whole file: cut, join, transpose, move in time, change the format.
//! - [`write`](mod@write) gives the bytes of the file, and explains the lists of changes and of refusals.

pub mod build;
pub mod edit;
pub(crate) mod event;
pub(crate) mod frame;
mod held;
pub(crate) mod meta;
mod model;
pub(crate) mod read;
mod pairs;
mod remake;
mod repair;
mod texts;
mod track;
mod wrapped;
pub mod write;

pub use event::{DamageReason, Event, KeySignature, Meta, SmpteOffset, Tempo, TextKind, Tick, TimeSignature, What};
pub use model::{Chunk, Division, Format, FrameRate, Smf, Track};
