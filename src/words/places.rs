//! What stands before and behind the content of an event or a finding: times, places and bytes.

use core::{fmt, ops::Range};

use super::Many;
use crate::{report::Level, smf::Tick};

/// What comes before the content of an event: the tick; the bytes, if it was read from a file; the level, if that is not `Exact`.
pub(super) struct Head {
    pub tick: Tick,
    pub bytes: Range<u32>,
    pub level: Level,
}

impl fmt::Display for Head {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.tick)?;
        if !self.bytes.is_empty() {
            write!(f, ", {}", Bytes(&self.bytes))?;
        }
        if self.level > Level::Exact { write!(f, ", {}", self.level) } else { Ok(()) }
    }
}

/// Bytes of a file: the first and the last of them. If there are none, the byte before which something is missing.
pub(super) struct Bytes<'a>(pub &'a Range<u32>);

impl fmt::Display for Bytes<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Range { start, end } = self.0;
        match end.checked_sub(*start) {
            None | Some(0) => write!(f, "before byte {start:#x}"),
            Some(1) => write!(f, "byte {start:#x}"),
            // The end is above the start.
            Some(_) => write!(f, "bytes {start:#x} to {:#x}", end.saturating_sub(1)),
        }
    }
}

/// The first bytes of an event after a colon, as `: 90 3C 40`. Nothing if there are none.
pub(super) struct Hex<'a>(pub &'a [u8]);

impl fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const SHOWN: usize = 16;
        f.write_str(if self.0.is_empty() { "" } else { ":" })?;
        for byte in self.0.iter().take(SHOWN) {
            write!(f, " {byte:02X}")?;
        }
        match self.0.len().checked_sub(SHOWN) {
            None | Some(0) => Ok(()),
            Some(more) => write!(f, " and {}", Many(more, "more byte")),
        }
    }
}
