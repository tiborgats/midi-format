//! The small parts that packets are made of: short numbers, names of numbers, bytes in a packet.

use super::Form;
use crate::value::number;

number!(/// Two bits, 0 to 3.
    U2, u8, 0x03);
number!(/// Three bits, 0 to 7.
    U3, u8, 0x07);
number!(/// Four bits, 0 to 15.
    U4, u8, 0x0F);
number!(/// Twenty bits, 0 to 1,048,575: the ticks of a Delta Clockstamp.
    U20, u32, 0x000F_FFFF);

/// An enum for a field whose numbers have names in the standard. Any other number is `Reserved`.
/// `$plain` turns the type of the field into a plain number, `$make` a plain number into that type.
macro_rules! names {
    ($(#[$doc:meta])* $name:ident, $of:ty, $plain:path, $make:path, { $($variant:ident = $number:literal $text:literal,)+ }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $name {
            $(#[doc = $text] $variant,)+
            /// A number to which the standard gives no meaning.
            Reserved($of),
        }

        impl $name {
            /// The meaning of this number in a packet.
            #[must_use]
            pub const fn from_bits(bits: $of) -> Self {
                match $plain(bits) {
                    $($number => Self::$variant,)+
                    _ => Self::Reserved(bits),
                }
            }

            /// The number in the packet.
            #[must_use]
            pub const fn bits(self) -> $of {
                match self {
                    $(Self::$variant => $make($number),)+
                    Self::Reserved(bits) => bits,
                }
            }

            /// The name in the standard. `None` for a reserved number.
            #[must_use]
            pub const fn name(self) -> Option<&'static str> {
                match self {
                    $(Self::$variant => Some($text),)+
                    Self::Reserved(_) => None,
                }
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                match self.name() {
                    Some(name) => f.pad(name),
                    None => write!(f, "reserved ({:02X})", $plain(self.bits())),
                }
            }
        }
    };
}

/// `Display` for types whose `name()` always gives one.
macro_rules! shown {
    ($($name:ty),+) => {
        $(impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.pad(self.name())
            }
        })+
    };
}

/// For `names!`, where the field is a whole byte.
pub(super) const fn same(byte: u8) -> u8 {
    byte
}

mod sealed {
    pub trait Sealed {}
}

/// The sizes that [`Bytes`] can have: 3, 6, 12, 13 and 14 bytes. There are no others.
pub trait Room: sealed::Sealed {}

macro_rules! rooms {
    ($($size:literal),+) => {
        $(impl sealed::Sealed for [u8; $size] {}
        impl Room for [u8; $size] {})+
    };
}

rooms!(3, 6, 12, 13, 14);

/// Up to `N` bytes from a packet.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Bytes<const N: usize>
where
    [u8; N]: Room,
{
    // Those behind `len` are 0, so that `==` compares only what counts.
    bytes: [u8; N],
    len: u8,
}

impl<const N: usize> Bytes<N>
where
    [u8; N]: Room,
{
    /// No bytes.
    pub const EMPTY: Self = Self { bytes: [0; N], len: 0 };

    /// A copy of `from`. `None` if it is longer than `N`.
    #[must_use]
    pub fn new(from: &[u8]) -> Option<Self> {
        if from.len() > N {
            return None;
        }
        let mut bytes = [0; N];
        for (to, from) in bytes.iter_mut().zip(from) {
            *to = *from;
        }
        Some(Self { bytes, len: u8::try_from(from.len()).ok()? })
    }

    /// The text in a packet. Zeros at the end of the last packet are only filling and are left out. In a packet that is not the
    /// last they do not belong there, and are kept.
    pub(super) fn text(bytes: &[u8; N], form: Form) -> Option<Self> {
        let used = match form {
            Form::Start | Form::Continue => bytes.as_slice(),
            Form::Complete | Form::End => {
                let mut used = bytes.as_slice();
                // Ends: each round takes a byte away.
                while let Some((0, before)) = used.split_last() {
                    used = before;
                }
                used
            }
        };
        Self::new(used)
    }

    /// The bytes.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        // `len` is never above `N`, so there always is such a part.
        self.bytes.get(..self.len()).unwrap_or(&self.bytes)
    }

    /// How many bytes there are.
    #[must_use]
    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    /// Whether there are no bytes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// All `N` bytes; those that are not used are 0.
    pub(super) const fn filled(self) -> [u8; N] {
        self.bytes
    }

    /// How many bytes there are, for the field of a packet.
    pub(super) const fn count(self) -> u8 {
        self.len
    }
}

impl<const N: usize> core::fmt::Debug for Bytes<N>
where
    [u8; N]: Room,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:02X?}", self.as_slice())
    }
}

/// Splits bytes into parts of `N`, the last one shorter. No bytes make one empty complete part.
pub(super) struct Cut<'a, const N: usize> {
    left: &'a [u8],
    begun: bool,
    done: bool,
}

impl<'a, const N: usize> Cut<'a, N> {
    pub(super) const fn new(bytes: &'a [u8]) -> Self {
        Self { left: bytes, begun: false, done: false }
    }
}

impl<const N: usize> Iterator for Cut<'_, N>
where
    [u8; N]: Room,
{
    type Item = (Form, Bytes<N>);

    // Ends: `done` is set as soon as nothing is left, and no room has the size 0.
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let (part, left) = self.left.split_at_checked(self.left.len().min(N))?;
        self.left = left;
        self.done = left.is_empty();
        let form = Form::from_ends(!self.begun, self.done);
        self.begun = true;
        Some((form, Bytes::new(part)?))
    }
}
