//! Prints numbers that the library prints only with an index or an assertion in its code.

use core::{fmt, num::NonZeroU128, time::Duration};

/// A number of up to 39 digits.
pub(crate) struct Digits(pub u128);

/// Nineteen digits, the most that always fit in 64 bits.
const PART: NonZeroU128 = match NonZeroU128::new(10_000_000_000_000_000_000) {
    Some(part) => part,
    None => NonZeroU128::MIN,
};

/// The last nineteen digits of a number.
fn part(number: u128) -> u64 {
    // The upper half of what is below `PART` is 0.
    let [_, _, _, _, _, _, _, _, a, b, c, d, e, f, g, h] = u128::to_be_bytes(number % PART);
    u64::from_be_bytes([a, b, c, d, e, f, g, h])
}

impl fmt::Display for Digits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let above = self.0 / PART;
        match (part(above / PART), part(above), part(self.0)) {
            (0, 0, last) => write!(f, "{last}"),
            (0, middle, last) => write!(f, "{middle}{last:019}"),
            (first, middle, last) => write!(f, "{first}{middle:019}{last:019}"),
        }
    }
}

/// A time in seconds, or `no time`.
pub(super) struct Seconds(pub Option<Duration>);

impl fmt::Display for Seconds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(time) => write!(f, "{}.{:09} s", time.as_secs(), time.subsec_nanos()),
            None => f.write_str("no time"),
        }
    }
}
