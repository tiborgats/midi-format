//! Range-checked MIDI integers: [`U7`] (0–127), [`U14`] (0–16,383), [`Channel`], and [`Group`].
//!
//! **0-based vs 1-based numbering:** On the wire, channels and groups are `0..=15` (`.get()`, `::new()`, and `Display` on
//! `Channel`/`Group` directly). Musicians and UIs count them `1..=16` (`.number()` and `::from_number()`). Message and event
//! `Display` outputs in this crate print 1-based channels and groups.
//!
//! ```
//! use midi_format::value::{Channel, U7};
//!
//! assert_eq!(U7::new(127), Some(U7::MAX));
//! assert_eq!(U7::new(128), None);
//! // Channels are 0 to 15 in the bytes, and 1 to 16 for people.
//! assert_eq!(Channel::from_number(10).map(Channel::get), Some(9));
//! ```
//!
//! `new` returns an `Option`, because a calculated number may be too large. For a fixed number, use a constant: the compiler
//! then checks it, and the `unwrap` cannot fail at run time.
//!
//! ```
//! use midi_format::value::{Channel, U7};
//!
//! const MIDDLE_C: U7 = U7::new(60).unwrap();
//! const DRUMS: Channel = Channel::from_number(10).unwrap();
//! // The same in the middle of a line.
//! let velocity = const { U7::new(80).unwrap() };
//! # assert_eq!((MIDDLE_C.get(), DRUMS.get(), velocity.get()), (60, 9, 80));
//! ```
//!
//! ```compile_fail
//! # use midi_format::value::U7;
//! const TOO_LARGE: U7 = U7::new(200).unwrap(); // This is no program: 200 has eight bits.
//! # let _ = TOO_LARGE;
//! ```
//!
//! Where a function hands its errors on, `try_from` gives one that says what is wrong:
//!
//! ```
//! use midi_format::value::{OutOfRange, U7};
//!
//! assert_eq!(U7::try_from(127), Ok(U7::MAX));
//! assert_eq!(U7::try_from(200), Err(OutOfRange { value: 200, most: 127 }));
//! assert_eq!(OutOfRange { value: 200, most: 127 }.to_string(), "200 is above 127, the largest value allowed");
//! ```

/// The order of a type, by what is given for a value of it. In place of `derive`, whose `clamp` is that of the library:
/// it panics if the lower end is above the upper one.
macro_rules! ordered {
    ($name:ty, |$one:ident| $by:expr) => {
        impl Ord for $name {
            fn cmp(&self, other: &Self) -> core::cmp::Ordering {
                let by = |$one: &Self| $by;
                by(self).cmp(&by(other))
            }

            /// Limits the value to `lower` first, then to `upper`. If `lower` is above `upper`, the result is `upper`: this
            /// never panics.
            fn clamp(self, lower: Self, upper: Self) -> Self {
                self.max(lower).min(upper)
            }
        }

        impl PartialOrd for $name {
            fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
                Some(self.cmp(other))
            }
        }
    };
}

pub(crate) use ordered;

/// The error of `try_from` for the numbers in this module: the value is too large.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OutOfRange {
    /// The value that was given.
    pub value: u32,
    /// The largest value allowed.
    pub most: u32,
}

impl core::fmt::Display for OutOfRange {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "{} is above {}, the largest value allowed",
            self.value, self.most
        )
    }
}

impl core::error::Error for OutOfRange {}

macro_rules! number {
    ($(#[$doc:meta])* $name:ident, $of:ty, $max:expr) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub struct $name($of);

        impl $name {
            /// The smallest value, 0.
            pub const MIN: Self = Self(0);
            /// The largest value.
            pub const MAX: Self = Self($max);

            /// Checks the value. `None` if it is above [`Self::MAX`].
            #[must_use]
            pub const fn new(value: $of) -> Option<Self> {
                if value <= $max { Some(Self(value)) } else { None }
            }

            /// Takes the low bits of `value` and drops those above the range, without an error. Use it only if the upper bits
            /// belong to something else.
            #[must_use]
            pub const fn low_bits(value: $of) -> Self {
                Self(value & $max)
            }

            /// The value as an ordinary integer.
            #[must_use]
            pub const fn get(self) -> $of {
                self.0
            }
        }

        $crate::value::ordered!($name, |one| one.0);

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                core::fmt::Display::fmt(&self.0, f)
            }
        }

        impl TryFrom<$of> for $name {
            type Error = $crate::value::OutOfRange;

            /// As [`Self::new`], with an error in place of `None`.
            fn try_from(value: $of) -> Result<Self, Self::Error> {
                Self::new(value).ok_or($crate::value::OutOfRange { value: value.into(), most: $max })
            }
        }

        impl From<$name> for $of {
            fn from(value: $name) -> $of {
                value.0
            }
        }
    };
}

pub(crate) use number;

number!(
    /// Seven bits, 0 to 127: a data byte.
    ///
    /// A fixed one is checked when the program is compiled: `const KEY: U7 = U7::new(60).unwrap();`
    U7,
    u8,
    0x7F
);
number!(
    /// Fourteen bits, 0 to 16,383: two data bytes.
    ///
    /// A fixed one is checked when the program is compiled: `const CENTRE: U14 = U14::new(8192).unwrap();`
    U14,
    u16,
    0x3FFF
);
number!(
    /// A channel, 0 to 15 as in the bytes. People count from 1: see [`Channel::number`].
    ///
    /// A fixed one is checked when the program is compiled: `const DRUMS: Channel = Channel::from_number(10).unwrap();`
    Channel,
    u8,
    0x0F
);
number!(
    /// A group of MIDI 2.0 packets, 0 to 15 as in the bytes. People count from 1: see [`Group::number`].
    ///
    /// A fixed one is checked when the program is compiled: `const GROUP: Group = Group::from_number(1).unwrap();`
    Group,
    u8,
    0x0F
);

impl U14 {
    /// Joins the upper and the lower seven bits, as two data bytes hold them.
    #[must_use]
    pub const fn from_parts(high: U7, low: U7) -> Self {
        // Both parts are below 128, so nothing is lost.
        #[allow(clippy::as_conversions)]
        Self((high.0 as u16) << 7 | low.0 as u16)
    }

    /// The upper seven bits.
    #[must_use]
    pub const fn high(self) -> U7 {
        let [_, low] = (self.0 >> 7).to_be_bytes();
        U7::low_bits(low)
    }

    /// The lower seven bits.
    #[must_use]
    pub const fn low(self) -> U7 {
        let [_, low] = self.0.to_be_bytes();
        U7::low_bits(low)
    }
}

impl Group {
    /// The number that people use, 1 to 16.
    #[must_use]
    pub const fn number(self) -> u8 {
        // At most 15.
        self.0.saturating_add(1)
    }

    /// The group with the number that people use. `None` if it is not 1 to 16.
    #[must_use]
    pub const fn from_number(number: u8) -> Option<Self> {
        match number.checked_sub(1) {
            Some(value) => Self::new(value),
            None => None,
        }
    }
}

impl Channel {
    /// The number that people use, 1 to 16.
    #[must_use]
    pub const fn number(self) -> u8 {
        // At most 15.
        self.0.saturating_add(1)
    }

    /// The channel with the number that people use. `None` if it is not 1 to 16.
    #[must_use]
    pub const fn from_number(number: u8) -> Option<Self> {
        match number.checked_sub(1) {
            Some(value) => Self::new(value),
            None => None,
        }
    }
}
