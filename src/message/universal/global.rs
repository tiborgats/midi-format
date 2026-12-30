//! Settings of the whole device: the message `7F 04 05`.

use alloc::vec::Vec;

use super::{
    List, Slot, UniversalMessage, UniversalNumber, count,
    list::{Entry, Source},
};
use crate::{mem, message::sysex::SysExFault, numbered::count_of};

/// Settings of the whole device, or of a part of it such as its reverb.
///
/// Each setting has a number and a value. The numbers all have the same width in bytes, and so do the values.
#[derive(Clone, Copy, Debug)]
pub struct GlobalParameters<'a> {
    path: List<'a, Slot>,
    number_width: u8,
    value_width: u8,
    parameters: Source<'a, GlobalParameter>,
}

/// A setting in [`GlobalParameters`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlobalParameter {
    /// Which setting it is.
    pub number: u64,
    /// The new value.
    pub value: u64,
}

impl<'a> GlobalParameters<'a> {
    /// The largest width that a number or a value can have here, in bytes. The standard sets no limit: a message with wider
    /// ones is read as [`UniversalMessage::Other`].
    pub const WIDEST: u8 = 9;

    /// `path` leads to the part of the device, from the outside inwards. It is empty for the device itself. Only General MIDI 2
    /// may use a path of one slot whose `high` is 1. The widths are in bytes, each of which holds 7 bits.
    ///
    /// `None` if a width is 0 or above [`GlobalParameters::WIDEST`], if a number or a value does not fit into its width, or if
    /// `path` has more than 127 slots.
    #[must_use]
    pub fn new(path: &'a [Slot], number_width: u8, value_width: u8, parameters: &'a [GlobalParameter]) -> Option<Self> {
        let widths = 1..=Self::WIDEST;
        let fit = widths.contains(&number_width)
            && widths.contains(&value_width)
            && path.len() <= 127
            && parameters.iter().all(|one| fits(one.number, number_width) && fits(one.value, value_width));
        fit.then_some(Self { path: List::new(path), number_width, value_width, parameters: Source::Values(parameters) })
    }

    /// The path to the part of the device.
    #[must_use]
    pub const fn path(&self) -> List<'a, Slot> {
        self.path
    }

    /// The width of the numbers in bytes, 1 to 9.
    #[must_use]
    pub const fn number_width(&self) -> u8 {
        self.number_width
    }

    /// The width of the values in bytes, 1 to 9.
    #[must_use]
    pub const fn value_width(&self) -> u8 {
        self.value_width
    }

    /// The settings with their values.
    #[must_use]
    pub const fn parameters(&self) -> GlobalParameterIter<'a> {
        GlobalParameterIter { number_width: self.number_width, value_width: self.value_width, rest: self.parameters }
    }

    pub(super) fn read(number: UniversalNumber, contents: &'a [u8]) -> Option<UniversalMessage<'a>> {
        let [slots, number_width, value_width, rest @ ..] = contents else { return None };
        if *number_width == 0 || *value_width == 0 {
            return None;
        }
        let (path, pairs) = rest.split_at_checked(usize::from(*slots).checked_mul(Slot::SIZE)?)?;
        let both = usize::from(*number_width).checked_add(usize::from(*value_width))?;
        if pairs.len().checked_rem(both)? != 0 {
            return None;
        }
        let path = List::read(path)?;
        if *number_width > Self::WIDEST || *value_width > Self::WIDEST {
            return Some(UniversalMessage::Other { number, contents });
        }
        Some(UniversalMessage::GlobalParameters(Self {
            path,
            number_width: *number_width,
            value_width: *value_width,
            parameters: Source::Bytes(pairs),
        }))
    }

    pub(super) fn append(&self, out: &mut Vec<u8>) -> Result<(), SysExFault> {
        mem::extend(out, &[count(self.path.len())?, self.number_width, self.value_width])?;
        self.path.append(out)?;
        if let Source::Bytes(pairs) = self.parameters {
            return Ok(mem::extend(out, pairs)?);
        }
        for GlobalParameter { number, value } in self.parameters() {
            let number = sevens_of(number);
            mem::extend(out, last(&number, self.number_width))?;
            // The number stands with its high part first, the value with its low part first.
            for byte in last(&sevens_of(value), self.value_width).iter().rev() {
                mem::push(out, *byte)?;
            }
        }
        Ok(())
    }
}

impl PartialEq for GlobalParameters<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.number_width == other.number_width
            && self.value_width == other.value_width
            && self.parameters().eq(other.parameters())
    }
}

impl Eq for GlobalParameters<'_> {}

/// An iterator over the settings of [`GlobalParameters`].
#[derive(Debug)]
pub struct GlobalParameterIter<'a> {
    number_width: u8,
    value_width: u8,
    rest: Source<'a, GlobalParameter>,
}

impl Clone for GlobalParameterIter<'_> {
    fn clone(&self) -> Self {
        Self { ..*self }
    }
}

impl Iterator for GlobalParameterIter<'_> {
    type Item = GlobalParameter;

    // Ends: each call takes a value, or the bytes of one; neither width is 0.
    fn next(&mut self) -> Option<GlobalParameter> {
        match &mut self.rest {
            Source::Values(rest) => {
                let (one, more) = rest.split_first()?;
                *rest = more;
                Some(*one)
            }
            Source::Bytes(rest) => {
                let (number, more) = rest.split_at_checked(usize::from(self.number_width))?;
                let (value, more) = more.split_at_checked(usize::from(self.value_width))?;
                *rest = more;
                Some(GlobalParameter { number: join(number.iter()), value: join(value.iter().rev()) })
            }
        }
    }

    fn count(self) -> usize {
        count_of(self)
    }
}

/// Joins bytes of seven bits, the highest first. At most nine come in, so nothing is lost at the top.
fn join<'a>(bytes: impl Iterator<Item = &'a u8>) -> u64 {
    bytes.fold(0, |all, byte| (all << 7) | u64::from(byte & 0x7F))
}

/// The value in nine bytes of seven bits, the highest first.
fn sevens_of(value: u64) -> [u8; 9] {
    let mut rest = value;
    let mut bytes = [0; 9];
    for byte in bytes.iter_mut().rev() {
        let [.., low] = rest.to_be_bytes();
        *byte = low & 0x7F;
        rest >>= 7;
    }
    bytes
}

/// The last `width` of the nine bytes. The width is at most nine.
fn last(bytes: &[u8; 9], width: u8) -> &[u8] {
    bytes.get(bytes.len().saturating_sub(usize::from(width))..).unwrap_or(bytes)
}

fn fits(value: u64, width: u8) -> bool {
    // Ends: at most at 255.
    (0..width).fold(value, |rest, _| rest >> 7) == 0
}
