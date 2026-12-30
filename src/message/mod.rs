//! The messages of MIDI 1.0 and 2.0: what they can contain. The same types are used for files and for live messages.
//!
//! - [`ChannelMessage`]: a note, controller, program change or the like, for one of 16 channels.
//! - [`SystemMessage`](system::SystemMessage): clock, start, stop and other short messages for the whole device.
//! - [`SysEx`](sysex::SysEx): a System Exclusive message, which has any length and mostly holds data for the devices of one
//!   manufacturer.
//! - `Universal`: a System Exclusive message that the standard defines for all manufacturers, such as
//!   the master volume.
//! - [`Packet`](packet::Packet): any message of MIDI 2.0.

pub mod channel;
pub mod packet;
pub mod system;
pub mod sysex;
#[cfg(feature = "alloc")]
pub mod universal;

pub use channel::{ChannelKind, ChannelMessage};
