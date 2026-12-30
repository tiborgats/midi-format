//! Converts ticks to seconds and to bars and beats, and back.

mod bars;
mod fraction;
mod silences;
mod tempo;

use core::num::{NonZeroU16, NonZeroU64};

pub use bars::{BarBeat, BarMap, Line, Lines, MeterChange};
pub(crate) use bars::{
    MeterTracker, OpenBar, beats_at_least, begins_bar, bridge_meter, other_beats,
};
pub use fraction::Fraction;
pub use silences::{Silence, Silences};
pub(super) use tempo::Clock;
pub(crate) use tempo::in_ten_nanos;
pub use tempo::{TempoChange, TempoMap};

use super::TimedEvent;
use crate::{report::Level, smf::Division};

/// A constant that is not 0.
const fn whole(number: u64) -> NonZeroU64 {
    match NonZeroU64::new(number) {
        Some(number) => number,
        None => NonZeroU64::MIN,
    }
}

/// Ticks in a quarter note. `None` if a tick is no part of a note.
pub(super) fn ticks_in_quarter(division: Division) -> Option<NonZeroU16> {
    match division {
        Division::Quarter(ticks) => Some(ticks),
        Division::Frames(..) | Division::Unknown(_) => None,
    }
}

fn earlier(doubt: Option<u64>, tick: u64) -> Option<u64> {
    Some(doubt.map_or(tick, |doubt| doubt.min(tick)))
}

/// From where a tempo or time signature leaves doubt: from its tick on, or everywhere if that tick is not certain.
fn with_doubt(doubt: Option<u64>, timed: &TimedEvent<'_>, readable: bool) -> Option<u64> {
    if !timed.tick.certain {
        earlier(doubt, 0)
    } else if !readable || timed.after_end || timed.event.level() > Level::Repaired {
        earlier(doubt, timed.tick.at)
    } else {
        doubt
    }
}
