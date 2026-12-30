//! Lists inside a message, and what can stand in them.

use alloc::vec::Vec;

use super::KeyTuning;
use crate::{
    mem::{self, OutOfMemory},
    numbered::count_of,
    scale::TuningWord,
    value::{Channel, U7},
};

mod sealed {
    pub trait Sealed {}
}

/// A type that a [`List`] can hold. You cannot implement it for types of your own.
pub trait Entry: sealed::Sealed + Copy + PartialEq {
    /// How many bytes an entry takes, at least 1.
    const SIZE: usize;

    /// Reads an entry from exactly [`Entry::SIZE`] bytes. `None` if the bytes cannot be right.
    fn from_bytes(bytes: &[u8]) -> Option<Self>;

    /// Appends the bytes of the entry to `out`.
    fn append(self, out: &mut Vec<u8>) -> Result<(), OutOfMemory>;
}

/// A list inside a message. A message that was read gives you one; make one with [`List::new`] for a message to write.
#[derive(Copy, Debug)]
pub struct List<'a, T>(Source<'a, T>);

impl<T: Copy> Clone for List<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

#[derive(Copy, Debug)]
pub(super) enum Source<'a, T> {
    // Tested when it was read: every entry in it can be read.
    Bytes(&'a [u8]),
    Values(&'a [T]),
}

impl<T: Copy> Clone for Source<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<'a, T> List<'a, T> {
    /// A list of these values.
    #[must_use]
    pub const fn new(values: &'a [T]) -> Self {
        Self(Source::Values(values))
    }
}

impl<'a, T: Entry> List<'a, T> {
    /// `None` if an entry cannot be right, or if bytes are left over.
    pub(super) fn read(bytes: &'a [u8]) -> Option<Self> {
        let mut rest = bytes;
        // Ends: no entry has the size 0, so each round takes bytes.
        while !rest.is_empty() {
            let (one, more) = rest.split_at_checked(T::SIZE)?;
            T::from_bytes(one)?;
            rest = more;
        }
        Some(Self(Source::Bytes(bytes)))
    }

    /// How many entries it has.
    #[must_use]
    pub fn len(&self) -> usize {
        match self.0 {
            // No entry has 0 bytes.
            Source::Bytes(bytes) => bytes.len().checked_div(T::SIZE).unwrap_or(0),
            Source::Values(values) => values.len(),
        }
    }

    /// Whether it has no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// An iterator over the entries.
    #[must_use]
    pub const fn iter(&self) -> ListIter<'a, T> {
        ListIter(self.0)
    }

    pub(super) fn append(&self, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
        match self.0 {
            // Tested when they were read: the entries would give the same bytes again.
            Source::Bytes(bytes) => mem::extend(out, bytes),
            Source::Values(values) => {
                for entry in values {
                    entry.append(out)?;
                }
                Ok(())
            }
        }
    }
}

impl<T: Entry> PartialEq for List<'_, T> {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}

impl<T: Entry + Eq> Eq for List<'_, T> {}

impl<'a, T: Entry> IntoIterator for List<'a, T> {
    type Item = T;
    type IntoIter = ListIter<'a, T>;

    fn into_iter(self) -> ListIter<'a, T> {
        self.iter()
    }
}

/// An iterator over the entries of a [`List`].
#[derive(Debug)]
pub struct ListIter<'a, T>(Source<'a, T>);

impl<T: Copy> Clone for ListIter<'_, T> {
    fn clone(&self) -> Self {
        Self(self.0)
    }
}

impl<T: Entry> Iterator for ListIter<'_, T> {
    type Item = T;

    // Ends: each call takes an entry, and none has the size 0.
    fn next(&mut self) -> Option<T> {
        match &mut self.0 {
            Source::Bytes(rest) => {
                let (one, more) = rest.split_at_checked(T::SIZE)?;
                *rest = more;
                T::from_bytes(one)
            }
            Source::Values(rest) => {
                let (one, more) = rest.split_first()?;
                *rest = more;
                Some(*one)
            }
        }
    }

    fn count(self) -> usize {
        count_of(self)
    }
}

macro_rules! pair {
    ($(#[$doc:meta])* $name:ident { $(#[$first_doc:meta])* $first:ident, $(#[$second_doc:meta])* $second:ident }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $name {
            $(#[$first_doc])*
            pub $first: U7,
            $(#[$second_doc])*
            pub $second: U7,
        }

        impl sealed::Sealed for $name {}

        impl Entry for $name {
            const SIZE: usize = 2;

            fn from_bytes(bytes: &[u8]) -> Option<Self> {
                let [first, second] = sevens(bytes)?;
                Some(Self { $first: first, $second: second })
            }

            fn append(self, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
                mem::extend(out, &[self.$first.get(), self.$second.get()])
            }
        }
    };
}

pair!(/// Upper and lower number of a time signature.
    Signature {
        /// The upper number: how many beats.
        numerator,
        /// The lower number as a power of two: 2 is a quarter note, 3 an eighth note.
        denominator_power
    });
pair!(/// One step on the way to a part of the device. For General MIDI 2: 1 and 1 is the reverb, 1 and 2 the chorus.
    Slot {
        /// The high seven bits, usually the kind of the part.
        high,
        /// The low seven bits, usually which part of that kind.
        low
    });
pair!(/// A controller of one key, with its value.
    KeyController {
        /// The number of the controller. 120 is fine tuning and 121 coarse tuning.
        controller,
        /// Its value. For most controllers 64 leaves the sound as it is.
        value
    });
pair!(/// What a controller acts on, and how far.
    Destination {
        /// The number of what the controller acts on: see [`Destination::name`].
        target,
        /// How strongly. The message does not define the size of a step: General MIDI 2 or another standard does.
        range
    });

impl KeyController {
    pub(super) fn is_allowed(self) -> bool {
        !matches!(self.controller.get(), 0x00 | 0x20 | 0x06 | 0x26 | 0x60..=0x65 | 0x7A..=0x7F)
    }
}

impl Destination {
    /// The name of what the controller acts on. `None` for the numbers from 6 on, which are reserved.
    #[must_use]
    pub const fn name(self) -> Option<&'static str> {
        Some(match self.target.get() {
            0 => "Pitch",
            1 => "Filter cutoff",
            2 => "Amplitude",
            3 => "LFO on pitch",
            4 => "LFO on filter",
            5 => "LFO on amplitude",
            _ => return None,
        })
    }
}

/// How many voices are needed for a channel and all channels before it in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Voices {
    /// The channel.
    pub channel: Channel,
    /// The number of voices.
    pub voices: U7,
}

impl sealed::Sealed for Voices {}

impl Entry for Voices {
    const SIZE: usize = 2;

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let [channel, voices] = bytes else { return None };
        Some(Self { channel: Channel::new(*channel)?, voices: U7::new(*voices)? })
    }

    fn append(self, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
        mem::extend(out, &[self.channel.get(), self.voices.get()])
    }
}

impl sealed::Sealed for TuningWord {}

impl Entry for TuningWord {
    const SIZE: usize = 3;

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        Some(Self(sevens(bytes)?))
    }

    fn append(self, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
        mem::extend(out, &self.0.map(U7::get))
    }
}

impl sealed::Sealed for KeyTuning {}

impl Entry for KeyTuning {
    const SIZE: usize = 4;

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let [key, a, b, c] = sevens(bytes)?;
        Some(Self { key, word: TuningWord([a, b, c]) })
    }

    fn append(self, out: &mut Vec<u8>) -> Result<(), OutOfMemory> {
        mem::push(out, self.key.get())?;
        self.word.append(out)
    }
}

/// Exactly `N` data bytes.
pub(super) fn sevens<const N: usize>(bytes: &[u8]) -> Option<[U7; N]> {
    if bytes.len() != N {
        return None;
    }
    let mut values = [U7::MIN; N];
    for (value, byte) in values.iter_mut().zip(bytes) {
        *value = U7::new(*byte)?;
    }
    Some(values)
}
