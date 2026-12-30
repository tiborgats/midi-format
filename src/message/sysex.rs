//! System Exclusive messages: from which manufacturer they are, for which device, and their data.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use midi_format::message::sysex::SysEx;
//!
//! let message = SysEx::split(&[0xF0, 0x43, 0x10, 0x4C, 0xF7]).ok_or("no manufacturer")?;
//! assert_eq!(message.manufacturer.to_bytes().as_slice(), [0x43]);
//! assert_eq!(message.data, [0x10, 0x4C]);
//! # Ok(())
//! # }
//! ```

#[cfg(feature = "alloc")]
mod write;

#[cfg(feature = "alloc")]
pub use write::{Frame, SysExFault};
#[cfg(feature = "alloc")]
pub(crate) use write::{close, open};

use super::system::ShortBytes;
use crate::value::U7;

/// The manufacturer number at the beginning of a System Exclusive message: one byte, or three bytes of which the first is 0.
///
/// The crate does not have the names of the manufacturers. The MIDI Association publishes the list and keeps adding to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Manufacturer(Number);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Number {
    One(U7),
    Three(U7, U7),
}

/// The region in which a manufacturer number was given out, or the special meaning of a number that is not for a manufacturer.
/// The numbers are in hexadecimal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Region {
    /// `01` to `1F`, `00 00 01` to `00 1F 7F`
    America,
    /// `20` to `3F`, `00 20 00` to `00 3F 7F`. The current list calls this region "European and Asian".
    Europe,
    /// `40` to `5F`, `00 40 00` to `00 5F 7F`
    Japan,
    /// `60` to `7C`, `00 60 00` to `00 7F 7F`
    Other,
    /// `7D`: for schools and research, not for products that are sold.
    NotCommercial,
    /// `7E`: a universal message, not real-time. See `Universal`.
    UniversalNonRealTime,
    /// `7F`: a universal message, real-time: it acts at once. See `Universal`.
    UniversalRealTime,
    /// `00 00 00`: not used.
    NotUsed,
}

impl Manufacturer {
    /// `7D`: for schools and research.
    pub const NOT_COMMERCIAL: Self = Self(Number::One(U7::low_bits(0x7D)));
    /// `7E`: universal messages, not real-time.
    pub const UNIVERSAL_NON_REAL_TIME: Self = Self(Number::One(U7::low_bits(0x7E)));
    /// `7F`: universal messages, real-time.
    pub const UNIVERSAL_REAL_TIME: Self = Self(Number::One(U7::low_bits(0x7F)));

    /// A number of one byte, 1 to 127. `None` for 0, because a number that begins with 0 has three bytes, and above 127.
    #[must_use]
    pub const fn one(number: u8) -> Option<Self> {
        match U7::new(number) {
            Some(number) if number.get() != 0 => Some(Self(Number::One(number))),
            _ => None,
        }
    }

    /// A number of three bytes: 0, `second` and `third`.
    #[must_use]
    pub const fn three(second: U7, third: U7) -> Self {
        Self(Number::Three(second, third))
    }

    /// Splits `bytes` into the manufacturer number at the beginning and the rest. `None` if there is no whole number at the
    /// beginning.
    #[must_use]
    pub fn split(bytes: &[u8]) -> Option<(Self, &[u8])> {
        match bytes {
            [0, second, third, rest @ ..] => Some((Self::three(U7::new(*second)?, U7::new(*third)?), rest)),
            [number, rest @ ..] => Some((Self::one(*number)?, rest)),
            [] => None,
        }
    }

    /// The one or three bytes of the number.
    #[must_use]
    pub const fn to_bytes(self) -> ShortBytes {
        match self.0 {
            Number::One(number) => ShortBytes::one(number.get()),
            Number::Three(second, third) => ShortBytes::three(0, second, third),
        }
    }

    /// The region of the number, or its special meaning.
    #[must_use]
    pub const fn region(self) -> Region {
        match self.0 {
            Number::Three(second, third) => match (second.get(), third.get()) {
                (0, 0) => Region::NotUsed,
                (0..=0x1F, _) => Region::America,
                (0x20..=0x3F, _) => Region::Europe,
                (0x40..=0x5F, _) => Region::Japan,
                _ => Region::Other,
            },
            Number::One(number) => match number.get() {
                // `one` lets no 0 in.
                0..=0x1F => Region::America,
                0x20..=0x3F => Region::Europe,
                0x40..=0x5F => Region::Japan,
                0x60..=0x7C => Region::Other,
                0x7D => Region::NotCommercial,
                0x7E => Region::UniversalNonRealTime,
                _ => Region::UniversalRealTime,
            },
        }
    }

    /// Whether it is `7E` or `7F`. `Universal` can then read the message.
    #[must_use]
    pub const fn is_universal(self) -> bool {
        matches!(self.region(), Region::UniversalNonRealTime | Region::UniversalRealTime)
    }
}

/// The bytes between `F0` and `F7`, whether these two are given or not. Neither can be data.
pub(crate) fn content(bytes: &[u8]) -> &[u8] {
    let bytes = bytes.strip_prefix(&[0xF0]).unwrap_or(bytes);
    bytes.strip_suffix(&[0xF7]).unwrap_or(bytes)
}

/// A System Exclusive message split into its fields. The data are borrowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SysEx<'a> {
    /// The manufacturer number at the beginning.
    pub manufacturer: Manufacturer,
    /// The device that the message is for; `7F` means all. Only universal messages have this byte by the standard. For all
    /// others, and for a universal message that lacks it, this is `None`. Many manufacturers use the first byte of `data` for
    /// the same purpose.
    pub device: Option<U7>,
    /// The rest of the message, without the `F7` at the end.
    pub data: &'a [u8],
}

impl<'a> SysEx<'a> {
    /// Splits a whole message, given with or without its `F0` and `F7`. `None` if it does not begin with a manufacturer number.
    #[must_use]
    pub fn split(bytes: &'a [u8]) -> Option<Self> {
        let (manufacturer, rest) = Manufacturer::split(content(bytes))?;
        if manufacturer.is_universal()
            && let Some((device, data)) = rest.split_first()
            && let Some(device) = U7::new(*device)
        {
            return Some(Self { manufacturer, device: Some(device), data });
        }
        Some(Self { manufacturer, device: None, data: rest })
    }

    /// Whether all bytes of `data` are below 128, as they must be. If not, the message is damaged, and `SysEx::write` refuses
    /// it.
    #[must_use]
    pub fn is_sound(&self) -> bool {
        is_data(self.data)
    }
}

pub(crate) fn is_data(bytes: &[u8]) -> bool {
    bytes.iter().all(|byte| *byte < 0x80)
}
