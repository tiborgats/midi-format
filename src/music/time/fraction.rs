//! Exact fractions.

use core::{
    fmt,
    num::{NonZeroU64, NonZeroU128},
};

use crate::music::print::Digits;

/// An exact fraction, always in lowest terms: 4/6 becomes 2/3.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fraction {
    numerator: u128,
    denominator: NonZeroU64,
}

impl Fraction {
    /// 0
    pub const ZERO: Self = Self { numerator: 0, denominator: NonZeroU64::MIN };

    /// Makes a fraction. `None` if the denominator is 0.
    #[must_use]
    pub fn new(numerator: u128, denominator: u64) -> Option<Self> {
        NonZeroU64::new(denominator).map(|denominator| Self::over(numerator, denominator))
    }

    pub(super) fn over(numerator: u128, denominator: NonZeroU64) -> Self {
        // Euclid: the rest gets smaller each time, and at least by half in two rounds.
        let (mut common, mut rest) = (NonZeroU128::from(denominator), numerator % NonZeroU128::from(denominator));
        // Ends: `rest` is what `next` leaves over, so it gets smaller each round.
        while let Some(next) = NonZeroU128::new(rest) {
            rest = common.get() % next;
            common = next;
        }
        let below = u64::try_from(u128::from(denominator.get()) / common).ok().and_then(NonZeroU64::new);
        // `common` divides the denominator, so the result is there and is not 0.
        below.map_or(Self { numerator, denominator }, |denominator| Self { numerator: numerator / common, denominator })
    }

    /// The number above the line.
    #[must_use]
    pub const fn numerator(self) -> u128 {
        self.numerator
    }

    /// The number below the line.
    #[must_use]
    pub const fn denominator(self) -> NonZeroU64 {
        self.denominator
    }
}

impl fmt::Display for Fraction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", Digits(self.numerator), self.denominator)
    }
}

impl fmt::Debug for Fraction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Fraction({self})")
    }
}
