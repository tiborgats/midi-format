//! Converts bytes to characters and back, in every encoding that the crate knows.

use alloc::{string::String, vec::Vec};
use core::fmt;

use super::{
    print::QuotedLetter,
    tables::{shift_jis, windows},
};
use crate::{
    mem::{self, OutOfMemory},
    numbered::Numbering,
};

/// A character encoding of texts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Encoding {
    /// UTF-8.
    Utf8,
    /// UTF-16 with the high byte first (big endian).
    Utf16Be,
    /// UTF-16 with the low byte first (little endian).
    Utf16Le,
    /// Windows-1250, for Central European languages.
    Windows1250,
    /// Windows-1251, for Cyrillic.
    Windows1251,
    /// Windows-1252, for Western European languages.
    Windows1252,
    /// Windows-1253, for Greek.
    Windows1253,
    /// Shift-JIS, for Japanese, in the version that Windows uses (Windows-31J).
    ShiftJis,
}

impl Encoding {
    /// All of them.
    pub const ALL: &[Self] = &[
        Self::Utf8,
        Self::Utf16Be,
        Self::Utf16Le,
        Self::Windows1250,
        Self::Windows1251,
        Self::Windows1252,
        Self::Windows1253,
        Self::ShiftJis,
    ];

    /// The byte order mark with which a text can begin to show that it has this encoding. Empty if there is none.
    #[must_use]
    pub const fn mark(self) -> &'static [u8] {
        match self {
            Self::Utf8 => &[0xEF, 0xBB, 0xBF],
            Self::Utf16Be => &[0xFE, 0xFF],
            Self::Utf16Le => &[0xFF, 0xFE],
            _ => &[],
        }
    }

    /// Whether it is UTF-16 of either order. Only there ASCII has other bytes.
    pub(crate) const fn is_utf16(self) -> bool {
        matches!(self, Self::Utf16Be | Self::Utf16Le)
    }

    /// Where the first bytes are that are no character in this encoding: the place that their U+FFFD has in what [`decode`] gives, in
    /// bytes. `None` if there are none. A U+FFFD that the text itself holds is a character like any other, so to look for that sign in
    /// the characters would not do.
    pub(crate) fn first_fault(self, bytes: &[u8]) -> Option<usize> {
        let mut at = 0_usize;
        each_code(bytes, self, &mut |code| {
            // The text is in memory, and no letter takes more than three times the bytes that it has there.
            at = at.saturating_add(code.ok_or(at)?.len_utf8());
            Ok(())
        })
        .err()
    }
}

/// The encoding that a byte order mark at the start states.
pub(crate) fn by_mark(bytes: &[u8]) -> Option<Encoding> {
    [Encoding::Utf8, Encoding::Utf16Be, Encoding::Utf16Le].into_iter().find(|encoding| bytes.starts_with(encoding.mark()))
}

/// Why a text could not be encoded.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EncodeError {
    /// The encoding has no code for a letter of the text.
    NoLetter {
        /// The position of the letter in the text, in bytes from its start.
        at: usize,
        /// The letter.
        letter: char,
    },
    /// Memory ran out.
    Memory,
}

impl From<OutOfMemory> for EncodeError {
    fn from(_: OutOfMemory) -> Self {
        Self::Memory
    }
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoLetter { at, letter } => write!(f, "character {:?} at byte {at} cannot be encoded", QuotedLetter(*letter)),
            Self::Memory => OutOfMemory.fmt(f),
        }
    }
}

impl fmt::Debug for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoLetter { at, letter } => write!(f, "NoLetter {{ at: {at}, letter: {:?} }}", QuotedLetter(*letter)),
            Self::Memory => f.write_str("Memory"),
        }
    }
}

impl core::error::Error for EncodeError {}

/// Converts bytes to characters. A byte order mark at the start and one zero at the end are left out.
///
/// Bytes that are no character in this encoding become U+FFFD (�), so this fails only if memory runs out. A UTF-16 text that
/// consists only of the byte `0D` or `0A` becomes `\r` or `\n`: some lyrics mark the end of a line or paragraph so.
pub fn decode(bytes: &[u8], encoding: Encoding) -> Result<String, OutOfMemory> {
    // Most texts are ASCII, which is the same in all encodings but UTF-16. A text that is UTF-8 already is copied in one piece.
    if !encoding.is_utf16()
        && let Ok(text) = core::str::from_utf8(body(bytes, encoding))
        && (encoding == Encoding::Utf8 || text.is_ascii())
    {
        return mem::text(text);
    }
    let mut text = String::new();
    each_letter(bytes, encoding, &mut |letter| mem::push_char(&mut text, letter))?;
    Ok(text)
}

/// Converts characters to bytes, without a byte order mark. If the encoding lacks a letter, the error names the letter and its
/// position.
pub fn encode(text: &str, encoding: Encoding) -> Result<Vec<u8>, EncodeError> {
    let mut bytes = Vec::new();
    mem::reserve(&mut bytes, text.len())?;
    encode_into(&mut bytes, text, encoding)?;
    Ok(bytes)
}

/// Adds the bytes of `text`, without a byte order mark.
pub(crate) fn encode_into(bytes: &mut Vec<u8>, text: &str, encoding: Encoding) -> Result<(), EncodeError> {
    for (at, letter) in text.char_indices() {
        if !put(bytes, letter, encoding)? {
            return Err(EncodeError::NoLetter { at, letter });
        }
    }
    Ok(())
}

/// Converts `text` from one encoding to another and adds it to `bytes`, without a byte order mark.
///
/// If bytes of `text` are no character in `from`, the error names U+FFFD as the missing letter. A U+FFFD that `text` itself holds is
/// a letter like any other.
pub(crate) fn recode_into(bytes: &mut Vec<u8>, text: &[u8], from: Encoding, to: Encoding) -> Result<(), EncodeError> {
    let mut at = 0_usize;
    each_code(text, from, &mut |code| {
        let letter = code.unwrap_or(char::REPLACEMENT_CHARACTER);
        if code.is_none() || !put(bytes, letter, to)? {
            return Err(EncodeError::NoLetter { at, letter });
        }
        // The text is in memory, and no letter takes more than three times the bytes that it has there.
        at = at.saturating_add(letter.len_utf8());
        Ok(())
    })
}

/// Hands on the characters one by one, with U+FFFD for bytes that are none.
pub(crate) fn each_letter<E>(bytes: &[u8], encoding: Encoding, each: &mut impl FnMut(char) -> Result<(), E>) -> Result<(), E> {
    each_code(bytes, encoding, &mut |letter| each(letter.unwrap_or(char::REPLACEMENT_CHARACTER)))
}

/// The bytes of the letters alone, in every encoding but UTF-16: without a byte order mark and without one zero at the end.
fn body(bytes: &[u8], encoding: Encoding) -> &[u8] {
    let bytes = bytes.strip_prefix(encoding.mark()).unwrap_or(bytes);
    bytes.strip_suffix(&[0]).unwrap_or(bytes)
}

/// Hands on the characters one by one, and `None` for bytes that are none.
fn each_code<E>(bytes: &[u8], encoding: Encoding, each: &mut impl FnMut(Option<char>) -> Result<(), E>) -> Result<(), E> {
    let unit = match encoding {
        Encoding::Utf16Be => u16::from_be_bytes,
        Encoding::Utf16Le => u16::from_le_bytes,
        Encoding::ShiftJis => return each_japanese(bytes, &mut |_, _, letter| each(letter)),
        _ => {
            let bytes = body(bytes, encoding);
            let Some(table) = upper_half(encoding) else { return each_of_utf8(bytes, each) };
            for &byte in bytes {
                each(single(table, byte))?;
            }
            return Ok(());
        }
    };
    if let [byte @ (0x0D | 0x0A)] = bytes {
        // One byte is no letter there. As a lyric it can only be the end of a line or of a paragraph (RP-017).
        return each(Some(char::from(*byte)));
    }
    each_unit(bytes.strip_prefix(encoding.mark()).unwrap_or(bytes), unit, each)
}

/// Hands on the characters of a Shift-JIS text, each with the two bytes of its code; the second is 0 for a code of one byte.
pub(super) fn each_japanese<E>(bytes: &[u8], each: &mut impl FnMut(u8, u8, Option<char>) -> Result<(), E>) -> Result<(), E> {
    let mut rest = body(bytes, Encoding::ShiftJis);
    // Ends: each round takes a byte or two.
    while let [first, after @ ..] = rest {
        rest = after;
        let (second, letter) = match after {
            // Only a byte that can be a second one is taken with the first: a mark or a line end
            // behind a stray first byte stays.
            [second, after @ ..] if is_first(*first) && column(*second).is_some() => {
                rest = after;
                (*second, double(*first, *second))
            }
            _ => (0, narrow(*first)),
        };
        each(*first, second, letter)?;
    }
    Ok(())
}

/// As the library's `utf8_chunks` divides them, which has an index in its code: bytes that begin a character but do not end it are
/// one fault together.
fn each_of_utf8<E>(mut rest: &[u8], each: &mut impl FnMut(Option<char>) -> Result<(), E>) -> Result<(), E> {
    // Ends: each round but the last takes at least the first byte of a fault.
    loop {
        let (text, behind, fault) = match core::str::from_utf8(rest) {
            Ok(text) => (text, &[][..], 0),
            Err(error) => {
                let (right, behind) = rest.split_at_checked(error.valid_up_to()).unwrap_or((rest, &[]));
                // Without a length the text ends within a character.
                (core::str::from_utf8(right).unwrap_or_default(), behind, error.error_len().unwrap_or(usize::MAX))
            }
        };
        for letter in text.chars() {
            each(Some(letter))?;
        }
        if behind.is_empty() {
            return Ok(());
        }
        each(None)?;
        // At least one byte, so this goes forward.
        rest = behind.get(fault.max(1)..).unwrap_or_default();
    }
}

fn each_unit<E>(bytes: &[u8], unit: fn([u8; 2]) -> u16, each: &mut impl FnMut(Option<char>) -> Result<(), E>) -> Result<(), E> {
    let (pairs, odd) = bytes.as_chunks::<2>();
    let pairs = match pairs {
        [text @ .., [0, 0]] if odd.is_empty() => text,
        all => all,
    };
    for letter in char::decode_utf16(pairs.iter().map(|pair| unit(*pair))) {
        each(letter.ok())?;
    }
    if odd.is_empty() { Ok(()) } else { each(None) }
}

/// Adds the bytes of one letter. `false`, and nothing added, if the encoding lacks it.
fn put(bytes: &mut Vec<u8>, letter: char, encoding: Encoding) -> Result<bool, OutOfMemory> {
    if let Some(table) = upper_half(encoding) {
        let Some(byte) = single_code(table, letter) else { return Ok(false) };
        mem::push(bytes, byte)?;
        return Ok(true);
    }
    match encoding {
        Encoding::Utf16Be | Encoding::Utf16Le => {
            for unit in letter.encode_utf16(&mut [0; 2]) {
                let pair = if encoding == Encoding::Utf16Be { unit.to_be_bytes() } else { unit.to_le_bytes() };
                mem::extend(bytes, &pair)?;
            }
        }
        Encoding::ShiftJis => match shift_jis_code(letter) {
            Some([0, byte]) => mem::push(bytes, byte)?,
            Some(pair) => mem::extend(bytes, &pair)?,
            None => return Ok(false),
        },
        _ => mem::extend(bytes, letter.encode_utf8(&mut [0; 4]).as_bytes())?,
    }
    Ok(true)
}

/// Whether the encoding has this letter.
pub(super) fn has(encoding: Encoding, letter: char) -> bool {
    match (upper_half(encoding), encoding) {
        (Some(table), _) => single_code(table, letter).is_some(),
        (None, Encoding::ShiftJis) => shift_jis_code(letter).is_some(),
        (None, _) => true,
    }
}

/// The codes 80 to FF of an encoding with one byte for each letter; those below are ASCII.
const fn upper_half(encoding: Encoding) -> Option<&'static [u16; 128]> {
    match encoding {
        Encoding::Windows1250 => Some(&windows::WINDOWS_1250),
        Encoding::Windows1251 => Some(&windows::WINDOWS_1251),
        Encoding::Windows1252 => Some(&windows::WINDOWS_1252),
        Encoding::Windows1253 => Some(&windows::WINDOWS_1253),
        _ => None,
    }
}

/// In all tables 0 means a code without a character.
fn letter_of(unit: u16) -> Option<char> {
    if unit == 0 { None } else { char::from_u32(u32::from(unit)) }
}

fn single(table: &[u16; 128], byte: u8) -> Option<char> {
    match byte.checked_sub(0x80) {
        None => Some(char::from(byte)),
        Some(place) => table.get(usize::from(place)).copied().and_then(letter_of),
    }
}

fn single_code(table: &[u16; 128], letter: char) -> Option<u8> {
    if letter.is_ascii() {
        return u8::try_from(letter).ok();
    }
    let unit = u16::try_from(u32::from(letter)).ok()?;
    let place = table.iter().place_of(|known| *known == unit)?;
    u8::try_from(place).ok()?.checked_add(0x80)
}

const fn is_first(byte: u8) -> bool {
    matches!(byte, 0x81..=0x9F | 0xE0..=0xFC)
}

/// The place of a second byte in its row.
fn column(second: u8) -> Option<usize> {
    let gap = match second {
        0x40..=0x7E => 0x40,
        0x80..=0xFC => 0x41,
        _ => return None,
    };
    second.checked_sub(gap).map(usize::from)
}

/// The difference between the codes A1 to DF and the half-width letters U+FF61 to U+FF9F.
const HALF_WIDTH: u32 = 0xFF61 - 0xA1;

/// A Shift-JIS code of one byte.
fn narrow(byte: u8) -> Option<char> {
    match byte {
        0..=0x7F => Some(char::from(byte)),
        0xA1..=0xDF => u32::from(byte).checked_add(HALF_WIDTH).and_then(char::from_u32),
        _ => None,
    }
}

/// The place of a first byte in the table.
fn row(first: u8) -> Option<usize> {
    let gap = match first {
        0x81..=0x84 => 0x81,
        0x87..=0x9F => 0x83,
        0xE0..=0xEA => 0xC3,
        0xED..=0xEE => 0xC5,
        0xFA..=0xFC => 0xD0,
        _ => return None,
    };
    first.checked_sub(gap).map(usize::from)
}

fn double_unit(first: u8, second: u8) -> u16 {
    let row = row(first).and_then(|row| shift_jis::ROWS.get(row));
    row.and_then(|letters| letters.get(column(second)?)).copied().unwrap_or(0)
}

/// A Shift-JIS code of two bytes.
fn double(first: u8, second: u8) -> Option<char> {
    letter_of(double_unit(first, second))
}

/// The code that Windows writes. The first byte is 0 for a code of one byte.
fn shift_jis_code(letter: char) -> Option<[u8; 2]> {
    if letter.is_ascii() {
        return Some([0, u8::try_from(letter).ok()?]);
    }
    let code = u32::from(letter);
    if (0xFF61..=0xFF9F).contains(&code) {
        return Some([0, u8::try_from(code.checked_sub(HALF_WIDTH)?).ok()?]);
    }
    let unit = u16::try_from(code).ok()?;
    let by_letter = |code: &u16| {
        let [first, second] = code.to_be_bytes();
        double_unit(first, second)
    };
    let place = shift_jis::BY_LETTER.binary_search_by_key(&unit, by_letter).ok()?;
    shift_jis::BY_LETTER.get(place).map(|code| code.to_be_bytes())
}
