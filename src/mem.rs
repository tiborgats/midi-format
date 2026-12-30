//! Functions for `Vec` and `String` that return an error when memory runs out, instead of ending the program.
//!
//! `Vec::push` and the like end the program if there is no memory left. This crate therefore takes all its memory through the
//! functions below. Use them if your program must survive this too.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use midi_format::mem;
//!
//! let mut list = Vec::new();
//! mem::push(&mut list, 1)?;
//! mem::extend(&mut list, &[2, 3])?;
//! assert_eq!(list, [1, 2, 3]);
//! # Ok(())
//! # }
//! ```
#![allow(clippy::disallowed_methods)]

use alloc::{string::String, vec::Vec};
use core::cell::Cell;

/// There was too little memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OutOfMemory;

impl core::fmt::Display for OutOfMemory {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("out of memory")
    }
}

impl core::error::Error for OutOfMemory {}

/// Makes room for at least `more` further elements.
pub fn reserve<T>(list: &mut Vec<T>, more: usize) -> Result<(), OutOfMemory> {
    list.try_reserve(more).map_err(|_| OutOfMemory)
}

/// Makes room for exactly `more` further elements, for a list whose final length is known.
pub fn reserve_exact<T>(list: &mut Vec<T>, more: usize) -> Result<(), OutOfMemory> {
    list.try_reserve_exact(more).map_err(|_| OutOfMemory)
}

/// Adds one element at the end.
pub fn push<T>(list: &mut Vec<T>, item: T) -> Result<(), OutOfMemory> {
    if list.len() == list.capacity() {
        reserve(list, 1)?;
    }
    if list.len() < list.capacity() {
        list.push(item);
        Ok(())
    } else {
        Err(OutOfMemory)
    }
}

/// Adds one element at the end, and wastes less memory than [`push`]: a full list grows by an eighth, not to twice its size. In
/// return, the elements are moved more often. For long lists that are kept.
pub fn push_tight<T>(list: &mut Vec<T>, item: T) -> Result<(), OutOfMemory> {
    if list.len() == list.capacity() {
        reserve_exact(list, (list.len() >> 3).max(1))?;
    }
    push(list, item)
}

/// Adds a copy of all `items` at the end.
// Without `#[inline]`: with it, the library's way to the end of the program stays in the code of some callers.
pub fn extend<T: Copy>(list: &mut Vec<T>, items: &[T]) -> Result<(), OutOfMemory> {
    if list.capacity().wrapping_sub(list.len()) < items.len() {
        reserve(list, items.len())?;
    }
    if list.capacity().wrapping_sub(list.len()) >= items.len() {
        list.extend_from_slice(items);
        Ok(())
    } else {
        Err(OutOfMemory)
    }
}

/// A new list with a copy of `items`.
pub fn copy<T: Copy>(items: &[T]) -> Result<Vec<T>, OutOfMemory> {
    let mut list = Vec::new();
    reserve_exact(&mut list, items.len())?;
    extend(&mut list, items)?;
    Ok(list)
}

/// Adds one character at the end.
pub fn push_char(text: &mut String, letter: char) -> Result<(), OutOfMemory> {
    push_str(text, letter.encode_utf8(&mut [0; 4]))
}

/// Adds the text `more` at the end.
pub fn push_str(text: &mut String, more: &str) -> Result<(), OutOfMemory> {
    if text.capacity().wrapping_sub(text.len()) < more.len() {
        reserve_str(text, more.len())?;
    }
    if text.capacity().wrapping_sub(text.len()) >= more.len() {
        text.push_str(more);
        Ok(())
    } else {
        Err(OutOfMemory)
    }
}

/// Makes room for at least `more` further bytes.
pub(crate) fn reserve_str(text: &mut String, more: usize) -> Result<(), OutOfMemory> {
    text.try_reserve(more).map_err(|_| OutOfMemory)
}

/// A new `String` with a copy of `from`.
pub fn text(from: &str) -> Result<String, OutOfMemory> {
    let mut text = String::new();
    push_str(&mut text, from)?;
    Ok(text)
}

/// Turns the order of a list round. `slice::reverse` contains an assertion, which this crate must not call.
pub(crate) fn reverse<T>(list: &mut [T]) {
    let mut rest = list;
    // Ends: each round makes the list shorter by two.
    while let [first, between @ .., last] = rest {
        core::mem::swap(first, last);
        rest = between;
    }
}

/// Sorts by `key`. Elements with the same key keep their order.
///
/// It needs memory for a second list of the same length, unless the list is already in order. The time is n log n at worst.
pub fn sort_by_key<T: Copy, K: Ord>(
    list: &mut Vec<T>,
    key: impl Fn(&T) -> K,
) -> Result<(), OutOfMemory> {
    if list.is_sorted_by_key(&key) {
        return Ok(());
    }
    let mut other = Vec::new();
    reserve_exact(&mut other, list.len())?;
    let mut run = 1_usize;
    // Ends: `run` is at least 1 and doubles.
    while run < list.len() {
        other.clear();
        let mut rest = list.as_slice();
        // Ends: `run` is at least 1, so each round takes an element from `rest`.
        while !rest.is_empty() {
            let (mut left, behind) = rest.split_at_checked(run).unwrap_or((rest, &[]));
            let (mut right, behind) = behind.split_at_checked(run).unwrap_or((behind, &[]));
            rest = behind;
            // Ends: each round takes an element from one of the two, and the last one leaves.
            loop {
                match (left, right) {
                    ([a, more_left @ ..], [b, more_right @ ..]) => {
                        // Only a smaller one from the right goes first: equal ones keep their order.
                        if key(b) < key(a) {
                            push(&mut other, *b)?;
                            right = more_right;
                        } else {
                            push(&mut other, *a)?;
                            left = more_left;
                        }
                    }
                    (rest_of_one, []) | ([], rest_of_one) => {
                        extend(&mut other, rest_of_one)?;
                        break;
                    }
                }
            }
        }
        core::mem::swap(list, &mut other);
        // Above half of all numbers no list is long enough for another round.
        run = run.saturating_mul(2);
    }
    Ok(())
}

/// How much memory the lists of a reader, or of the view of the music, may hold together at one time, and how much they hold
/// now. Both in bytes.
///
/// A list holds its capacity times the size of an element. While one grows, its old and its new memory both count, because both
/// may be held at once. Whoever frees a list must report it here: the list does not know that it was counted.
pub(crate) struct Limit {
    most: u64,
    held: Cell<u64>,
    is_reached: Cell<bool>,
    has_limit: bool,
}

impl Limit {
    /// `None`: no limit.
    pub(crate) const fn new(most: Option<u64>) -> Self {
        let (most, has_limit) = match most {
            Some(most) => (most, true),
            None => (u64::MAX, false),
        };
        Self {
            most,
            held: Cell::new(0),
            is_reached: Cell::new(false),
            has_limit,
        }
    }

    /// Whether an error came from this limit, and not from the system.
    pub(crate) const fn is_reached(&self) -> bool {
        self.is_reached.get()
    }

    /// What is held now.
    pub(crate) const fn held(&self) -> u64 {
        self.held.get()
    }

    /// Notes that everything taken since `held` was read has been freed.
    pub(crate) fn back_to(&self, held: u64) {
        self.held.set(held);
    }

    /// Notes that a list of this [`size`] was freed.
    pub(crate) fn less(&self, size: u64) {
        // It was added when the list was made.
        self.held.set(self.held.get().saturating_sub(size));
    }

    /// Makes room for exactly `more` further elements.
    pub(crate) fn reserve_exact<T>(
        &self,
        list: &mut Vec<T>,
        more: usize,
    ) -> Result<(), OutOfMemory> {
        if list.capacity().wrapping_sub(list.len()) >= more {
            return Ok(());
        }
        let before = size(list);
        // Saturation here only trips `look_for` above `self.most` (or fails in `reserve_exact`).
        self.look_for(size_of_elements::<T>(list.len().saturating_add(more)))?;
        reserve_exact(list, more)?;
        self.grew(before, list);
        Ok(())
    }

    /// As [`reserve`]: where there is no room it makes at least twice as much.
    pub(crate) fn reserve<T>(&self, list: &mut Vec<T>, more: usize) -> Result<(), OutOfMemory> {
        if list.capacity().wrapping_sub(list.len()) >= more {
            return Ok(());
        }
        self.reserve_exact(list, more.max(list.len()))
    }

    /// Checks whether the limit allows this many bytes more.
    fn look_for(&self, bytes: u64) -> Result<(), OutOfMemory> {
        if !self.has_limit {
            return Ok(());
        }
        if self
            .held()
            .checked_add(bytes)
            .is_some_and(|held| held <= self.most)
        {
            Ok(())
        } else {
            self.is_reached.set(true);
            Err(OutOfMemory)
        }
    }

    /// Counts a list that held `before` until now.
    fn grew<T>(&self, before: u64, list: &Vec<T>) {
        // `before` was counted, and all lists together lie in memory.
        self.back_to(
            self.held()
                .saturating_sub(before)
                .saturating_add(size(list)),
        );
    }

    /// As [`push`]: where there is no room it makes twice as much.
    #[inline]
    pub(crate) fn push<T>(&self, list: &mut Vec<T>, item: T) -> Result<(), OutOfMemory> {
        const FIRST: usize = 4;
        if list.len() == list.capacity() {
            // Saturation at `list.len() >= FIRST` yields 0, where `list.len()` wins `.max`.
            self.reserve_exact(list, list.len().max(FIRST.saturating_sub(list.len())))?;
        }
        push(list, item)
    }

    /// As [`push_tight`].
    pub(crate) fn push_tight<T>(&self, list: &mut Vec<T>, item: T) -> Result<(), OutOfMemory> {
        if list.len() == list.capacity() {
            self.reserve_exact(list, (list.len() >> 3).max(1))?;
        }
        push(list, item)
    }

    /// As [`extend`].
    pub(crate) fn extend<T: Copy>(
        &self,
        list: &mut Vec<T>,
        items: &[T],
    ) -> Result<(), OutOfMemory> {
        self.reserve(list, items.len())?;
        extend(list, items)
    }

    /// As [`copy`].
    pub(crate) fn copy<T: Copy>(&self, items: &[T]) -> Result<Vec<T>, OutOfMemory> {
        let mut list = Vec::new();
        self.reserve_exact(&mut list, items.len())?;
        extend(&mut list, items)?;
        Ok(list)
    }

    /// As [`sort_by_key`], which takes a second list of the same length, unless the first is in order already, and may leave
    /// that in place of the first.
    pub(crate) fn sort_by_key<T: Copy, K: Ord>(
        &self,
        list: &mut Vec<T>,
        key: impl Fn(&T) -> K,
    ) -> Result<(), OutOfMemory> {
        if list.is_sorted_by_key(&key) {
            return Ok(());
        }
        let before = size(list);
        self.look_for(size_of_elements::<T>(list.len()))?;
        sort_by_key(list, key)?;
        self.grew(before, list);
        Ok(())
    }
}

/// How many bytes a list holds, without what its elements hold.
pub(crate) fn size<T>(list: &Vec<T>) -> u64 {
    size_of_elements::<T>(list.capacity())
}

/// How many bytes so many elements take, below the largest number for all that lie in memory.
fn size_of_elements<T>(count: usize) -> u64 {
    let of_one = u64::try_from(size_of::<T>()).unwrap_or(u64::MAX);
    u64::try_from(count)
        .unwrap_or(u64::MAX)
        .saturating_mul(of_one)
}
