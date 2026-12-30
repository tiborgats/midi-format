//! What the crate may be built of. All of it must pass clippy and the check of the compiled code.

use crate::{
    mem::{self, OutOfMemory},
    numbered::Numbering,
};
use alloc::{string::String, vec::Vec};
use core::num::NonZeroU32;

/// A value that takes memory, so that it has to be dropped.
#[derive(Debug, PartialEq, Eq)]
pub struct Held {
    /// Some bytes.
    pub bytes: Vec<u8>,
    /// A number.
    pub number: u32,
}

/// A choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Choice {
    /// With nothing.
    Plain,
    /// With a number.
    Number(u16),
}

impl core::fmt::Display for Choice {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Plain => f.write_str("plain"),
            Self::Number(number) => core::fmt::Display::fmt(number, f),
        }
    }
}

/// Counts with a bound.
pub fn sum(bytes: &[u8]) -> u32 {
    let mut sum = 0_u32;
    for byte in bytes {
        sum = sum.saturating_add(u32::from(*byte));
    }
    sum
}

/// Counts, or says that it cannot.
pub fn product(a: u32, b: u32) -> Option<u32> {
    a.checked_mul(b)?.checked_sub(1)?.checked_shl(b)
}

/// Shifts by a constant and masks.
pub const fn bits(a: u32) -> u32 {
    (a << 7 | a >> 25) & !1
}

/// Divides by what is never 0.
pub fn quotient(a: u32, b: NonZeroU32) -> (u32, u32) {
    (a / b, a % b)
}

/// Takes a number of fixed length from the front.
pub fn be32(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let (head, rest) = bytes.split_first_chunk::<4>()?;
    Some((u32::from_be_bytes(*head), rest))
}

/// Takes a part, if it is there.
pub fn part(bytes: &[u8], from: usize, to: usize) -> Option<&[u8]> {
    let (head, _) = bytes.split_at_checked(to)?;
    head.get(from..)
}

/// Moves forward in a loop.
pub fn number(mut bytes: &[u8]) -> Option<u32> {
    let mut value = 0_u32;
    // Ends: each round takes a byte away.
    while let Some((byte, rest)) = bytes.split_first() {
        value = value << 7 | u32::from(byte & 0x7F);
        if *byte < 0x80 {
            return Some(value);
        }
        bytes = rest;
    }
    None
}

/// Counts with a loop's own numbers, and finds a place, from both ends.
pub fn places(bytes: &[u8]) -> (Option<usize>, Option<&u8>) {
    (bytes.iter().place_of(|byte| *byte == 0), bytes.iter().rev().find(|byte| **byte > 9))
}

/// Walks through two lists at once and changes one.
pub fn both(to: &mut [u8], from: &[u8]) {
    for (to, from) in to.iter_mut().zip(from) {
        *to ^= *from;
    }
}

/// Makes a list of values that hold memory, and ends early where there is none.
pub fn list(bytes: &[u8]) -> Result<Vec<Held>, OutOfMemory> {
    let mut list = Vec::new();
    for byte in bytes {
        let mut held = Held { bytes: mem::copy(bytes)?, number: u32::from(*byte) };
        mem::push(&mut held.bytes, *byte)?;
        mem::extend(&mut held.bytes, &[1, 2, 3])?;
        mem::push(&mut list, held)?;
    }
    Ok(list)
}

/// Makes a text.
pub fn text(bytes: &[u8]) -> Result<Option<String>, OutOfMemory> {
    let Ok(from) = core::str::from_utf8(bytes) else { return Ok(None) };
    let mut text = mem::text(from)?;
    for letter in from.chars() {
        mem::push_char(&mut text, letter)?;
    }
    mem::push_str(&mut text, "end")?;
    Ok(Some(text))
}

/// Puts a list in order; equal ones keep theirs.
pub fn in_order(list: &mut Vec<(u8, u32)>) -> Result<(), OutOfMemory> {
    mem::sort_by_key(list, |(key, _)| *key)
}
