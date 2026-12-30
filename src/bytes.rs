//! Reads numbers from a slice of bytes, one after the other, without ever going past its end.
//!
//! The reader of this crate is built on it. You can use it for data that the crate gives you as plain bytes, such as the events
//! of one manufacturer.
//!
//! ```
//! use midi_format::bytes::Cursor;
//!
//! // `81 48` is 200 as a number of variable length, the form that files have for times and lengths.
//! let mut cursor = Cursor::new(&[0x81, 0x48, 0x2A], 0);
//! assert_eq!(cursor.number().map(|number| number.value), Ok(200));
//! assert_eq!(cursor.byte(), Some(0x2A));
//! assert_eq!(cursor.byte(), None);
//! ```

/// The place `count` bytes after `at`.
///
/// Files are smaller than 4 GiB, so every place in one fits into 32 bits. With a number that a damaged file states, the sum may
/// not fit: the result is then the largest place, where no byte is and nothing can be read.
pub(crate) const fn behind(at: u32, count: u32) -> u32 {
    at.saturating_add(count)
}

/// A position in a slice of bytes. Reading moves it forward.
#[derive(Clone, Copy, Debug)]
pub struct Cursor<'a> {
    left: &'a [u8],
    at: u32,
}

/// A number of variable length that was read. In this form, each byte holds seven bits of the number, and all bytes but the
/// last are 80 or more (hexadecimal).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Number {
    /// Its value, at most `0FFF_FFFF`.
    pub value: u32,
    /// How many bytes it has.
    pub len: u32,
}

/// Why no number of variable length could be read. The cursor is then after the bytes that were looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NumberFault {
    /// The bytes end before the number does.
    Cut,
    /// The value is above `0FFF_FFFF`, the largest that a file may have. All bytes of the number were read.
    TooLarge,
}

impl core::fmt::Display for NumberFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Cut => "unexpected end of input inside variable-length quantity (VLQ)",
            Self::TooLarge => "variable-length quantity (VLQ) exceeds 0x0FFFFFFF",
        })
    }
}

impl core::error::Error for NumberFault {}

impl<'a> Cursor<'a> {
    /// Starts at the first of `bytes`. `at` is the position of that byte in your file; [`Self::at`] counts on from it. If you
    /// do not need positions, give 0.
    #[must_use]
    pub const fn new(bytes: &'a [u8], at: u32) -> Self {
        Self { left: bytes, at }
    }

    /// The position of the next byte, counted on from the `at` given to [`Self::new`].
    #[must_use]
    pub const fn at(&self) -> u32 {
        self.at
    }

    /// The bytes that were not read yet.
    #[must_use]
    pub const fn left(&self) -> &'a [u8] {
        self.left
    }

    /// Whether no byte is left.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.left.is_empty()
    }

    /// The next byte, without moving. `None` at the end.
    #[must_use]
    pub fn peek(&self) -> Option<u8> {
        self.left.first().copied()
    }

    /// The next `count` bytes. `None`, without moving, if fewer are left.
    #[inline]
    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, left) = self.left.split_at_checked(count)?;
        self.at = behind(self.at, u32::try_from(count).unwrap_or(u32::MAX));
        self.left = left;
        Some(taken)
    }

    /// The next `N` bytes. `None`, without moving, if fewer are left.
    #[inline]
    pub(crate) fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let array = *self.left.first_chunk::<N>()?;
        self.take(N)?;
        Some(array)
    }

    /// The next byte. `None` at the end.
    #[inline]
    pub fn byte(&mut self) -> Option<u8> {
        self.array::<1>().map(|[byte]| byte)
    }

    /// The next two bytes as a number, the high byte first. `None`, without moving, if fewer are left.
    pub fn be16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    /// The next four bytes as a number, the highest byte first, as in a MIDI file. `None`, without moving, if fewer are left.
    pub fn be32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    /// The next four bytes as a number, the lowest byte first, as in a RIFF file. `None`, without moving, if fewer are left.
    pub fn le32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    /// The next number of variable length: the form that MIDI files use for times and lengths. Bytes in front that only add
    /// zeros are accepted, however many.
    pub fn number(&mut self) -> Result<Number, NumberFault> {
        const MAX: u32 = 0x0FFF_FFFF;
        let (mut value, mut len, mut large) = (0_u32, 0_u32, false);
        // Ends: each round takes a byte.
        while let Some(byte) = self.byte() {
            // Files in this crate are at most `u32::MAX` bytes.
            len = len.saturating_add(1);
            large |= value > MAX >> 7;
            value = (value << 7 | u32::from(byte & 0x7F)) & MAX;
            if byte < 0x80 {
                return if large {
                    Err(NumberFault::TooLarge)
                } else {
                    Ok(Number { value, len })
                };
            }
        }
        Err(NumberFault::Cut)
    }
}
