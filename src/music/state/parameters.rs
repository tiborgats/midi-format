//! The values of all parameters of a channel.

use alloc::vec::Vec;

use super::{Parameter, ParameterKind, ParameterValue, channel::Setting};
use crate::{
    mem::{self, OutOfMemory},
    value::U14,
};

impl ParameterValue {
    const fn is_known(self) -> bool {
        self.high.is_some() || self.low.is_some()
    }
}

/// How many parameters share a kind and a high byte.
const PAGE: usize = 0x80;

/// What is kept for a parameter, in four bytes. A [`ParameterValue`] alone takes as many.
#[derive(Clone, Copy, Debug)]
struct Entry {
    number: u16,
    high: Setting,
    low: Setting,
}

impl Entry {
    const fn value(self) -> ParameterValue {
        ParameterValue {
            high: self.high.get(),
            low: self.low.get(),
        }
    }
}

/// The values of all parameters of a channel. Room for a page, the 128 parameters that share a kind and a high byte, is made when
/// the first of them is set.
#[derive(Debug)]
pub(super) struct Values {
    /// Page after page in the order in which they were made, each in the order of the numbers.
    entries: Vec<Entry>,
}

impl Values {
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(Self {
            entries: mem::copy(&self.entries)?,
        })
    }

    /// Where the page with this number begins, the number of its first parameter. There are at most 256 to look through.
    fn page(&self, number: u16) -> Option<usize> {
        let mut at = 0_usize;
        // Ends: each round goes on by a page, and behind the last one is no entry.
        while let Some(first) = self.entries.get(at) {
            if first.number == number {
                return Some(at);
            }
            at = at.saturating_add(PAGE);
        }
        None
    }

    /// The value of a parameter. `None` if it is not known.
    pub fn get(&self, parameter: Parameter) -> Option<ParameterValue> {
        let (page, low) = split(parameter);
        // Both are places in a list of at most 256 pages.
        let entry = self.entries.get(self.page(page)?.saturating_add(low))?;
        Some(entry.value()).filter(|value| value.is_known())
    }

    /// Changes the value of a parameter.
    pub fn change(
        &mut self,
        parameter: Parameter,
        to: impl FnOnce(ParameterValue) -> ParameterValue,
    ) -> Result<(), OutOfMemory> {
        let (page, low) = split(parameter);
        let first = match self.page(page) {
            Some(first) => first,
            None => {
                let first = self.entries.len();
                mem::reserve(&mut self.entries, PAGE)?;
                for low in 0..0x80_u16 {
                    mem::push(
                        &mut self.entries,
                        Entry {
                            number: page | low,
                            high: Setting::NONE,
                            low: Setting::NONE,
                        },
                    )?;
                }
                first
            }
        };
        // As in `get`.
        if let Some(entry) = self.entries.get_mut(first.saturating_add(low)) {
            let ParameterValue { high, low } = to(entry.value());
            (entry.high, entry.low) = (Setting::of(high), Setting::of(low));
        }
        Ok(())
    }

    /// All that are known, the registered ones first, each kind in the order of the numbers.
    pub fn all(&self) -> impl Iterator<Item = (Parameter, ParameterValue)> {
        let count = if self.entries.is_empty() {
            0
        } else {
            0x100_u16
        };
        // Ends: `count` is 0 or 256 (one for each possible page of parameters).
        let pages = (0..count).filter_map(|page| self.entries.get(self.page(page << 7)?..));
        let entries = pages.flat_map(|page| page.iter().take(PAGE));
        entries
            .map(|entry| (parameter_of(entry.number), entry.value()))
            .filter(|(_, value)| value.is_known())
    }
}

/// The bit that tells the numbers of the two kinds apart, above the 14 of a number.
const NON_REGISTERED: u16 = 0x4000;

/// The number of the page that a parameter is in, and its place there.
fn split(parameter: Parameter) -> (u16, usize) {
    let kind = match parameter.kind {
        ParameterKind::Registered => 0,
        ParameterKind::NonRegistered => NON_REGISTERED,
    };
    (
        kind | u16::from(parameter.number.high().get()) << 7,
        usize::from(parameter.number.low().get()),
    )
}

const fn parameter_of(number: u16) -> Parameter {
    let kind = if number & NON_REGISTERED == 0 {
        ParameterKind::Registered
    } else {
        ParameterKind::NonRegistered
    };
    Parameter {
        kind,
        number: U14::low_bits(number),
    }
}

/// Equal if the same values are known. A page without any, which a step can leave, does not count.
impl PartialEq for Values {
    fn eq(&self, other: &Self) -> bool {
        self.all().eq(other.all())
    }
}

impl Eq for Values {}
