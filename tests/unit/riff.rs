//! The largest RMID file: RIFF sizes have 32 bits, and no reader of this crate takes a longer file.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

use super::size;

#[test]
fn the_whole_file_stays_below_32_bits() {
    // Before the MIDI file stand 20 bytes, 12 of them counted in the size: FFFFFFEA + 20 is FFFFFFFE.
    assert_eq!(size(0xFFFF_FFEA, &[]), Some(0xFFFF_FFF6));
    // An odd length gets a byte more, so these two are the same file length, 2^32.
    assert_eq!(size(0xFFFF_FFEB, &[]), None);
    assert_eq!(size(0xFFFF_FFEC, &[]), None);
    // The size itself would still fit.
    assert_eq!(size(0xFFFF_FFF3, &[]), None);
    assert_eq!(size(u64::MAX, &[]), None);
}
