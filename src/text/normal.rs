//! Joins letters and their accents into one character, as Clip Files require it.

use alloc::{string::String, vec::Vec};

use super::tables::normal::{CLASSES, JOINS, SPLITS};
use crate::mem::{self, OutOfMemory};

/// A letter with its class: 0 begins a new group, the others are marks on the letter before.
type Classed = (char, u8);

/// Joins each letter and its accents into one character, where there is one: `e` followed by U+0301 becomes `é`. The texts of a
/// `.midi2` must have this form; [`Clip::write`](crate::clip::Clip::write) does it for you.
///
/// For Latin, Cyrillic, modern Greek, Japanese kana, the compatibility kanji producible from Shift-JIS, Korean Hangul, and
/// combining marks `U+0300..=U+036F`, the result is Unicode Normalisation Form C (NFC). Other scripts, ancient Greek, and
/// combining marks outside `U+0300..=U+036F` stay as they are without a report; normalise such texts with another crate first.
pub fn compose(text: &str) -> Result<String, OutOfMemory> {
    // No character below U+0300 changes, and none is a mark.
    if text.is_ascii() || text.chars().all(|letter| letter < '\u{300}') {
        return mem::text(text);
    }
    let mut letters = Vec::new();
    mem::reserve(&mut letters, text.len())?;
    for letter in text.chars() {
        split(letter, &mut letters)?;
    }
    let mut spare = Vec::new();
    for marks in letters.split_mut(|(_, class)| *class == 0) {
        order(marks, &mut spare)?;
    }
    join(&letters, text.len())
}

const LOW: u32 = 0x1F_FFFF;

/// The one or two characters that a letter consists of, or `None`.
fn split_once(letter: char) -> Option<(char, Option<char>)> {
    let code = u64::from(u32::from(letter));
    let place = SPLITS.binary_search_by_key(&code, |entry| entry >> 42).ok()?;
    let entry = *SPLITS.get(place)?;
    let second = low(entry).filter(|second| *second != '\0');
    Some((low(entry >> 21)?, second))
}

/// The character in the lowest 21 bits.
fn low(entry: u64) -> Option<char> {
    u32::try_from(entry & u64::from(LOW)).ok().and_then(char::from_u32)
}

/// Adds a letter in its smallest parts.
fn split(letter: char, letters: &mut Vec<Classed>) -> Result<(), OutOfMemory> {
    if letter < '\u{C0}' {
        return mem::push(letters, (letter, 0));
    }
    if let Some((first, second, third)) = split_hangul(letter) {
        mem::push(letters, (first, 0))?;
        mem::push(letters, (second, 0))?;
        return third.map_or(Ok(()), |third| mem::push(letters, (third, 0)));
    }
    // Only the first of the two parts can consist of parts again, so they are found from the last to
    // the first and then turned round.
    let start = letters.len();
    let mut first = letter;
    // Ends: no letter is among its own parts. The table has at most three in a chain; a test takes all letters apart.
    while let Some((next, second)) = split_once(first) {
        if let Some(second) = second {
            mem::push(letters, (second, class(second)))?;
        }
        first = next;
    }
    mem::push(letters, (first, class(first)))?;
    mem::reverse(letters.get_mut(start..).unwrap_or_default());
    Ok(())
}

fn class(letter: char) -> u8 {
    let code = u32::from(letter);
    let behind = CLASSES.partition_point(|(first, _, _)| *first <= code);
    let range = behind.checked_sub(1).and_then(|place| CLASSES.get(place));
    match range {
        Some((first, more, class)) if code.checked_sub(*first).is_some_and(|place| place <= u32::from(*more)) => *class,
        _ => 0,
    }
}

/// Sorts the marks on one letter by their class; those of one class keep their order.
///
/// Class by class, since a hostile text can have a million of them on one letter, but there are few classes.
fn order(marks: &mut [Classed], spare: &mut Vec<Classed>) -> Result<(), OutOfMemory> {
    if marks.is_sorted_by_key(|(_, class)| *class) {
        return Ok(());
    }
    spare.clear();
    mem::extend(spare, marks)?;
    let mut slots = marks.iter_mut();
    let mut done = 0_u8;
    // Ends: `done` gets higher each round. The table has ten classes above 0, and no mark has 0.
    while let Some(next) = spare.iter().map(|(_, class)| *class).filter(|class| *class > done).min() {
        for (mark, slot) in spare.iter().filter(|(_, class)| *class == next).zip(slots.by_ref()) {
            *slot = *mark;
        }
        done = next;
    }
    Ok(())
}

/// Joins what can be joined. `size` is about how many bytes the result has.
fn join(letters: &[Classed], size: usize) -> Result<String, OutOfMemory> {
    let mut text = String::new();
    mem::reserve_str(&mut text, size)?;
    let mut base: Option<char> = None;
    // The marks on `base` that did not join it, and the class of the last of them.
    let mut marks = String::new();
    let mut last = 0_u8;
    for &(letter, class) in letters {
        let reaches = marks.is_empty() || last < class;
        if let Some(joined) = base.filter(|_| reaches).and_then(|base| join_two(base, letter)) {
            base = Some(joined);
        } else if class == 0 {
            if let Some(base) = base.replace(letter) {
                mem::push_char(&mut text, base)?;
            }
            mem::push_str(&mut text, &marks)?;
            marks.clear();
        } else {
            mem::push_char(&mut marks, letter)?;
            last = class;
        }
    }
    if let Some(base) = base {
        mem::push_char(&mut text, base)?;
    }
    mem::push_str(&mut text, &marks)?;
    Ok(text)
}

fn join_two(first: char, second: char) -> Option<char> {
    // No character below it is a mark or the second part of a syllable.
    if second < '\u{300}' {
        return None;
    }
    if let Some(syllable) = join_hangul(first, second) {
        return Some(syllable);
    }
    let pair = u64::from(u32::from(first)) << 21 | u64::from(u32::from(second));
    let place = JOINS.binary_search_by_key(&pair, |entry| entry >> 21).ok()?;
    low(*JOINS.get(place)?)
}

// Hangul: 19 first consonants, 21 vowels, and 27 last consonants or none make up all syllables, so
// no table is needed. The names are those of the Unicode standard, section 3.12.
const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const S_COUNT: u32 = 19 * 21 * 28;

/// The two or three parts of a syllable.
fn split_hangul(letter: char) -> Option<(char, char, Option<char>)> {
    let place = below(letter, S_BASE, S_COUNT)?;
    let (pair, last) = (place.checked_div(T_COUNT)?, place.checked_rem(T_COUNT)?);
    let first = L_BASE.checked_add(pair.checked_div(V_COUNT)?).and_then(char::from_u32)?;
    let vowel = V_BASE.checked_add(pair.checked_rem(V_COUNT)?).and_then(char::from_u32)?;
    let last = if last == 0 { None } else { T_BASE.checked_add(last).and_then(char::from_u32) };
    Some((first, vowel, last))
}

fn join_hangul(first: char, second: char) -> Option<char> {
    let place = if let (Some(first), Some(vowel)) = (below(first, L_BASE, L_COUNT), below(second, V_BASE, V_COUNT)) {
        first.checked_mul(V_COUNT)?.checked_add(vowel)?.checked_mul(T_COUNT)?
    } else {
        let syllable = below(first, S_BASE, S_COUNT)?;
        let last = below(second, T_BASE, T_COUNT)?;
        // Only a syllable without a last consonant takes one; 0 is none.
        if last == 0 || syllable.checked_rem(T_COUNT)? != 0 {
            return None;
        }
        syllable.checked_add(last)?
    };
    S_BASE.checked_add(place).and_then(char::from_u32)
}

/// How far a letter is after `base`, if that is less than `count`.
fn below(letter: char, base: u32, count: u32) -> Option<u32> {
    u32::from(letter).checked_sub(base).filter(|place| *place < count)
}
