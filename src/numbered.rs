//! Counts what an iterator gives, in a way that cannot panic.

/// Gives each item its number, from 0.
///
/// It replaces `enumerate`, `position` and `count` of the library. Their sums can overflow as far as the compiler knows, so
/// they could leave a panic in the compiled code.
pub(crate) struct Numbered<I> {
    items: I,
    next: usize,
}

impl<I: Iterator> Iterator for Numbered<I> {
    type Item = (usize, I::Item);

    // Ends: with the items inside.
    fn next(&mut self) -> Option<Self::Item> {
        let item = self.items.next()?;
        let number = self.next;
        // What is numbered stands in memory, where there is no room for more than a `usize` counts.
        self.next = number.saturating_add(1);
        Some((number, item))
    }
}

/// How many items there are. It replaces the library's `count`, for the same reason as [`Numbered`].
pub(crate) fn count_of(items: impl Iterator) -> usize {
    // At `usize::MAX` it would stop there; no list in memory is so long, and `Lines` gives no more by its own bound.
    items.fold(0, |count: usize, _| count.saturating_add(1))
}

/// Adds `numbered` and `place_of` to every iterator.
pub(crate) trait Numbering: Iterator + Sized {
    /// Each item with its number, from 0.
    fn numbered(self) -> Numbered<Self> {
        Numbered { items: self, next: 0 }
    }

    /// The number of the first item for which `wanted` is true.
    fn place_of(self, wanted: impl Fn(Self::Item) -> bool) -> Option<usize> {
        self.numbered().find_map(|(number, item)| wanted(item).then_some(number))
    }
}

impl<I: Iterator> Numbering for I {}
