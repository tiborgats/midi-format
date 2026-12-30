//! The texts that a program can show to people: `Display` of findings, changes, events and their parts, in plain English.
//!
//! Each is a part of one line, without a capital letter at the start and without a full stop at the end. Tracks, events and other
//! places are counted from 0, as everywhere in the crate; channels and groups from 1, as people count them. Nothing here allocates
//! memory, and an error of the caller's `Write` is returned at once.

#[cfg(feature = "alloc")]
mod changes;
#[cfg(feature = "alloc")]
mod clips;
#[cfg(feature = "alloc")]
mod events;
#[cfg(feature = "alloc")]
mod findings;
mod habits;
mod messages;
#[cfg(feature = "alloc")]
mod music;
mod packets;
#[cfg(feature = "alloc")]
mod places;

use core::fmt;

/// `Display` for a type each of whose cases has one fixed text.
macro_rules! said {
    ($(#[$doc:meta])* $name:ty, { $($case:pat => $text:expr,)+ }) => {
        $(#[$doc])*
        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.pad(match self {
                    $($case => $text,)+
                })
            }
        }
    };
}

use said;

/// So many things: `1 event`, `2 events`.
pub(crate) struct Many<'a>(pub(crate) usize, pub(crate) &'a str);

impl fmt::Display for Many<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}{}", self.0, self.1, if self.0 == 1 { "" } else { "s" })
    }
}

/// `1 tick`, `96 ticks`. This is not a [`Many`], because on a 32-bit machine a `usize` is too small for some times.
struct Ticks(u64);

impl fmt::Display for Ticks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} tick{}", self.0, if self.0 == 1 { "" } else { "s" })
    }
}
