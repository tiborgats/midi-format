//! Makes the tables of `src/text/tables/`, and compares the crate's texts with their sources.
//!
//! Run in the folder of the project. The letters with accents come from `check/src/accents.txt`, written by hand. The
//! encodings come from the index files of the WHATWG Encoding Standard of 19 December 2014, which are dedicated to the public
//! domain (CC0 1.0), as the crates `encoding-index-singlebyte` and `encoding-index-japanese` 1.20141219.5 hold them; unpack
//! both into `local-data/encoding-index/`.
//!
//! - `tables` writes the tables;
//! - `tables --verify` compares every code of every encoding both ways, every letter with an accent both ways, and lyrics of
//!   every short row of marks with what comes back when they are written;
//! - `tables --recognise FILE` tells what encoding the texts in FILE would get: each line is one
//!   text in hexadecimal, a line that begins with `L` a lyric.
//!
//! It takes the crate's texts in as source, so it needs no other part of the crate to compile.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::disallowed_types)]

extern crate alloc;

#[allow(dead_code)]
#[path = "../../../src/mem.rs"]
mod mem;
#[allow(dead_code)]
#[path = "../../../src/numbered.rs"]
mod numbered;
#[allow(dead_code, unused_imports)]
#[path = "../../../src/text/mod.rs"]
mod text;

/// The one type that the texts take from elsewhere, as far as they look at it.
mod smf {
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum TextKind {
        Text,
        Lyric,
    }
}

use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt::Write as _,
    fs,
};

use smf::TextKind;
use text::{Encoding, LyricPart, LyricPiece, ValuePart, as_events, compose, decode, encode, escaped, guess, parts, pieces};

type Outcome<T> = Result<T, Box<dyn Error>>;

const INDEX: &str = "local-data/encoding-index";
const ACCENTS: &str = "check/src/accents.txt";
const TABLES: &str = "src/text/tables";
/// Code pages, each with its letters by code.
const WINDOWS: [(u16, Encoding); 4] = [
    (1250, Encoding::Windows1250),
    (1251, Encoding::Windows1251),
    (1252, Encoding::Windows1252),
    (1253, Encoding::Windows1253),
];

fn main() -> Outcome<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => make(),
        ["--verify"] => verify(),
        ["--recognise", file] => recognise(file),
        _ => Err("usage: tables [--verify | --recognise FILE]".into()),
    }
}

fn load(path: &str) -> Outcome<String> {
    fs::read_to_string(path).map_err(|error| format!("{path}: {error}").into())
}

fn hex(digits: &str) -> Outcome<u32> {
    let digits = digits.trim();
    u32::from_str_radix(digits.strip_prefix("0x").unwrap_or(digits), 16).map_err(|error| format!("{digits:?}: {error}").into())
}

/// A code page: its name, and its letters by code.
struct Page {
    source: String,
    letters: BTreeMap<u16, u16>,
}

/// The numbers of an index file. `FFFF` stands for no character.
fn index(path: &str, what: &str) -> Outcome<Vec<u16>> {
    let file = load(&format!("{INDEX}/{path}"))?;
    if !file.contains("https://creativecommons.org/publicdomain/zero/1.0/") || !file.contains("// Date: 2014-12-19") {
        return Err(format!("{path} is not the file of 2014-12-19 in the public domain").into());
    }
    let table = file.split_once("static FORWARD_TABLE: &'static [u16] = &[").and_then(|(_, rest)| rest.split_once("];"));
    let (table, _) = table.ok_or_else(|| format!("{path} has no table of {what}"))?;
    Ok(table.split(',').map(str::trim).filter(|number| !number.is_empty()).map(str::parse).collect::<Result<_, _>>()?)
}

fn page(number: u16) -> Outcome<Page> {
    let mut letters: BTreeMap<u16, u16> = (0..0x80).map(|code| (code, code)).collect();
    if number == 932 {
        // Half-width katakana.
        letters.extend((0xA1..=0xDF).map(|code| (code, code + 0xFEC0)));
        // 94 rows of 94 letters, two rows for each first byte, and the rows behind them that Windows added.
        let index = index("encoding-index-japanese-1.20141219.5/jis0208.rs", "letters")?;
        let codes = (0x81..=0x9F).chain(0xE0..=0xFC_u8).flat_map(|first| {
            (0x40..=0x7E).chain(0x80..=0xFC).map(move |second| u16::from_be_bytes([first, second]))
        });
        if index.len() > codes.clone().count() {
            return Err("the index has more letters than Shift-JIS has codes".into());
        }
        letters.extend(codes.zip(index).filter(|(_, letter)| *letter != u16::MAX));
        return Ok(Page { source: "Shift-JIS, `index-jis0208.txt`".to_owned(), letters });
    }
    let index = index(&format!("encoding-index-singlebyte-1.20141219.5/windows_{number}.rs"), "letters")?;
    if index.len() != 0x80 {
        return Err(format!("windows-{number} has {} letters", index.len()).into());
    }
    // The standard gives a code without a character the control character of the same number.
    letters.extend((0x80..=0xFF).zip(index).filter(|(_, letter)| *letter >= 0xA0 && *letter != u16::MAX));
    Ok(Page { source: format!("Windows-{number}, `index-windows-{number}.txt`"), letters })
}

/// The code by which Windows writes each letter of code page 932. Where a letter has several, it is
/// the lowest, but never one of the rows ED and EE, NEC's selection of the letters of IBM.
fn windows_choice(page: &Page) -> BTreeMap<u16, u16> {
    let mut codes = BTreeMap::new();
    for (&code, &letter) in &page.letters {
        if !matches!(code >> 8, 0xED | 0xEE) {
            codes.entry(letter).or_insert(code);
        }
    }
    codes
}

/// The letters with accents.
#[derive(Default)]
struct Accents {
    classes: BTreeMap<u32, u8>,
    splits: BTreeMap<u32, (u32, u32)>,
    joins: BTreeMap<(u32, u32), u32>,
}

fn accents() -> Outcome<Accents> {
    let mut accents = Accents::default();
    for line in load(ACCENTS)?.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let wrong = |what: &str| format!("{ACCENTS}: {what:?} in {line:?}");
        let mut words = line.split(' ');
        let mark = words.next().unwrap_or("");
        if mark == "single" {
            for word in words {
                let (code, letter) = word.strip_prefix("\\u{").and_then(|word| word.split_once('}')).ok_or_else(|| wrong(word))?;
                let mut letters = letter.chars();
                let (Some(letter), None) = (letters.next(), letters.next()) else { return Err(wrong(word).into()) };
                accents.splits.insert(hex(code)?, (u32::from(letter), 0));
            }
            continue;
        }
        if mark == "apart" {
            let parts = words.map(hex).collect::<Outcome<Vec<_>>>()?;
            let (with, first, second) = match *parts.as_slice() {
                [with, only] => (with, only, 0),
                [with, first, second] => (with, first, second),
                _ => return Err(wrong("not one or two marks").into()),
            };
            if accents.splits.insert(with, (first, second)).is_some() {
                return Err(wrong("twice").into());
            }
            continue;
        }
        if mark == "class" {
            let class = words.next().unwrap_or("").parse()?;
            for word in words {
                let (first, last) = word.split_once('-').unwrap_or((word, word));
                for mark in hex(first)?..=hex(last)? {
                    if accents.classes.insert(mark, class).is_some() {
                        return Err(wrong("two classes").into());
                    }
                }
            }
            continue;
        }
        let (mark, class) = (hex(mark)?, words.next().unwrap_or("").parse()?);
        if accents.classes.insert(mark, class).is_some_and(|before| before != class) {
            return Err(wrong("two classes").into());
        }
        for word in words {
            let mut letters = word.chars().map(u32::from);
            let (Some(without), Some(with), None) = (letters.next(), letters.next(), letters.next()) else {
                return Err(wrong(word).into());
            };
            if accents.splits.insert(with, (without, mark)).is_some() || accents.joins.insert((without, mark), with).is_some() {
                return Err(wrong(word).into());
            }
        }
    }
    // What `src/text/normal.rs` relies on.
    if accents.classes.keys().any(|code| *code < 0x300 || accents.splits.contains_key(code)) || accents.splits.keys().any(|code| *code < 0xC0) {
        return Err("a mark below U+0300 or one that splits, or a letter below U+00C0 with a mark".into());
    }
    Ok(accents)
}

fn make() -> Outcome<()> {
    let pages = WINDOWS.iter().map(|(number, _)| Ok((*number, page(*number)?))).collect::<Outcome<Vec<_>>>()?;
    let mut out = head(&pages.iter().map(|(_, page)| page.source.as_str()).collect::<Vec<_>>());
    for (number, page) in pages {
        writeln!(out, "\n/// The codes 80 to FF of Windows-{number}; 0 is a code without a character.")?;
        let upper = (0x80..=0xFF).map(|code| unit(page.letters.get(&code)));
        table(&mut out, &format!("WINDOWS_{number}: [u16; 128]"), upper)?;
    }
    save("windows", &out)?;

    let page = page(932)?;
    let mut out = head(&[&page.source]);
    let firsts: BTreeSet<u8> = page.letters.keys().map(|code| code.to_be_bytes()[0]).filter(|first| *first != 0).collect();
    let mut held = 0;
    out.push_str("\n/// The letters by the first byte of their code, then by the second: 40 to 7E, 80 to FC.\n");
    out.push_str("/// 0 is a code without a character.\n");
    writeln!(out, "#[rustfmt::skip]\npub(crate) static ROWS: [[u16; 188]; {}] = [", firsts.len())?;
    for first in firsts {
        let codes = (0x40..=0x7E).chain(0x80..=0xFC).map(|second| u16::from_be_bytes([first, second]));
        let row: Vec<_> = codes.map(|code| page.letters.get(&code)).collect();
        held += row.iter().flatten().count();
        out.push_str("    [\n");
        numbers(&mut out, "        ", row.into_iter().map(unit))?;
        out.push_str("    ],\n");
    }
    out.push_str("];\n");
    if held != page.letters.keys().filter(|code| **code > 0xFF).count() {
        return Err("code page 932 has a second byte outside of 40 to 7E and 80 to FC".into());
    }
    out.push_str("\n/// The codes that Windows writes, in the order of their letters.\n");
    let codes: Vec<String> = windows_choice(&page).into_values().filter(|code| *code > 0xFF).map(|code| format!("0x{code:X}")).collect();
    table(&mut out, &format!("BY_LETTER: [u16; {}]", codes.len()), codes.into_iter())?;
    save("shift_jis", &out)?;

    let accents = accents()?;
    let mut out = String::from("//! Made by `check/src/bin/tables.rs` from `check/src/accents.txt`; not to be changed by hand.\n");
    let mut ranges: Vec<(u32, u8, u8)> = Vec::new();
    for (&code, &class) in &accents.classes {
        match ranges.last_mut() {
            Some((first, more, same)) if *same == class && *more < u8::MAX && *first + u32::from(*more) + 1 == code => *more += 1,
            _ => ranges.push((code, 0, class)),
        }
    }
    out.push_str("\n/// The marks: the first of a range, how many follow it, their class.\n");
    let ranges = ranges.iter().map(|(first, more, class)| format!("(0x{first:X}, {more}, {class})"));
    table(&mut out, &format!("CLASSES: [(u32, u8, u8); {}]", ranges.len()), ranges)?;
    out.push_str("\n/// A letter and its two parts, 21 bits each; the second is 0 where there is only one.\n");
    let pack = |a: u32, b: u32, c: u32| format!("0x{:X}", u64::from(a) << 42 | u64::from(b) << 21 | u64::from(c));
    let splits = accents.splits.iter().map(|(&letter, &(first, second))| pack(letter, first, second));
    table(&mut out, &format!("SPLITS: [u64; {}]", splits.len()), splits)?;
    out.push_str("\n/// Two parts and the letter that they make, 21 bits each.\n");
    let joins = accents.joins.iter().map(|(&(first, second), &letter)| pack(first, second, letter));
    table(&mut out, &format!("JOINS: [u64; {}]", joins.len()), joins)?;
    save("normal", &out)
}

fn unit(letter: Option<&u16>) -> String {
    letter.map_or_else(|| "0".to_owned(), |letter| format!("0x{letter:X}"))
}

fn head(sources: &[&str]) -> String {
    let mut out = String::from("//! Made by `check/src/bin/tables.rs`; not to be changed by hand. From the WHATWG Encoding Standard, 2014-12-19, whose\n");
    out.push_str("//! index files are dedicated to the public domain (<https://creativecommons.org/publicdomain/zero/1.0/>):\n//!\n");
    for source in sources {
        out.push_str(&format!("//! - {source}\n"));
    }
    out
}

fn table(out: &mut String, name: &str, items: impl Iterator<Item = String>) -> Outcome<()> {
    writeln!(out, "#[rustfmt::skip]\npub(crate) static {name} = [")?;
    numbers(out, "    ", items)?;
    out.push_str("];\n");
    Ok(())
}

/// Fills lines of at most 140 characters.
fn numbers(out: &mut String, indent: &str, items: impl Iterator<Item = String>) -> Outcome<()> {
    let mut line = String::new();
    for item in items {
        if indent.len() + line.len() + item.len() + 1 > 140 {
            writeln!(out, "{indent}{}", line.trim_end())?;
            line.clear();
        }
        write!(line, "{item}, ")?;
    }
    if !line.is_empty() {
        writeln!(out, "{indent}{}", line.trim_end())?;
    }
    Ok(())
}

fn save(name: &str, text: &str) -> Outcome<()> {
    let path = format!("{TABLES}/{name}.rs");
    fs::write(&path, text)?;
    println!("{path}: {} bytes", text.len());
    Ok(())
}

/// Counts what differs and shows the first ones.
#[derive(Default)]
struct Compared {
    all: u64,
    wrong: u64,
}

impl Compared {
    fn check(&mut self, right: bool, what: impl FnOnce() -> String) {
        self.all += 1;
        if !right {
            self.wrong += 1;
            if self.wrong <= 20 {
                println!("  differs: {}", what());
            }
        }
    }

    fn close(self, name: &str, wrong: &mut u64) {
        println!("{name}: {} compared, {} differ", self.all, self.wrong);
        *wrong += self.wrong;
    }
}

fn verify() -> Outcome<()> {
    let mut wrong = 0;
    for (number, encoding) in WINDOWS {
        let page = page(number)?;
        let codes = page.letters.iter().map(|(code, letter)| (*letter, *code)).collect();
        verify_page(&page, &codes, encoding).close(&page.source, &mut wrong);
    }
    let page = page(932)?;
    verify_page(&page, &windows_choice(&page), Encoding::ShiftJis).close(&page.source, &mut wrong);
    verify_unicode().close("UTF-8 and UTF-16, every character", &mut wrong);
    verify_accents()?.close("letters with accents", &mut wrong);
    verify_marks()?.close("marks in lyrics", &mut wrong);
    if wrong == 0 { Ok(()) } else { Err(format!("{wrong} differ").into()) }
}

/// Every code of one byte and of two, then every character.
fn verify_page(page: &Page, codes: &BTreeMap<u16, u16>, encoding: Encoding) -> Compared {
    let mut compared = Compared::default();
    let character = |code: u16| page.letters.get(&code).and_then(|letter| char::from_u32(u32::from(*letter)));
    let one = |byte: u8| character(u16::from(byte)).unwrap_or(char::REPLACEMENT_CHARACTER);
    // Behind each code stands an `A`, so that a zero is not at the end.
    for byte in 0..=0xFF_u8 {
        let found = decode(&[byte, b'A'], encoding);
        let two = character(u16::from_be_bytes([byte, b'A'])).filter(|_| byte != 0);
        let want = two.map_or_else(|| format!("{}A", one(byte)), String::from);
        // A first byte of Shift-JIS takes the `A` with it even where the two are no character.
        let first = encoding == Encoding::ShiftJis && matches!(byte, 0x81..=0x9F | 0xE0..=0xFC);
        let want = if first && two.is_none() { "\u{FFFD}".to_owned() } else { want };
        compared.check(found.as_deref() == Ok(&want), || format!("{byte:02X} is {found:?}, not {want:?}"));
    }
    if encoding == Encoding::ShiftJis {
        for first in (0x81..=0x9F).chain(0xE0..=0xFC_u8) {
            for second in 0..=0xFF_u8 {
                let found = decode(&[first, second, b'A'], encoding);
                let want = if matches!(second, 0x40..=0x7E | 0x80..=0xFC) {
                    format!("{}A", character(u16::from_be_bytes([first, second])).unwrap_or(char::REPLACEMENT_CHARACTER))
                } else if second > 0x7F {
                    "\u{FFFD}\u{FFFD}A".to_owned()
                } else {
                    format!("\u{FFFD}{}A", char::from(second))
                };
                compared.check(found.as_deref() == Ok(&want), || format!("{first:02X} {second:02X} is {found:?}, not {want:?}"));
            }
        }
    }
    for letter in '\0'..=char::MAX {
        let want = u16::try_from(u32::from(letter)).ok().and_then(|unit| codes.get(&unit)).map(|code| match code.to_be_bytes() {
            [0, byte] => vec![byte],
            pair => pair.to_vec(),
        });
        let found = encode(letter.encode_utf8(&mut [0; 4]), encoding).ok();
        compared.check(found == want, || format!("{letter:?} is written {found:02X?}, not {want:02X?}"));
    }
    compared
}

fn verify_unicode() -> Compared {
    let mut compared = Compared::default();
    for letter in '\0'..=char::MAX {
        let text = format!("A{letter}A");
        let big: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let little: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        for (encoding, bytes) in [(Encoding::Utf8, text.as_bytes()), (Encoding::Utf16Be, &big), (Encoding::Utf16Le, &little)] {
            let right = encode(&text, encoding).as_deref() == Ok(bytes) && decode(bytes, encoding).as_deref() == Ok(&text);
            compared.check(right, || format!("{letter:?} in {encoding:?}"));
        }
    }
    compared
}

/// Every letter of the list both ways, and every other character alone.
fn verify_accents() -> Outcome<Compared> {
    let mut compared = Compared::default();
    let accents = accents()?;
    let letter = |code: u32| char::from_u32(code).ok_or_else(|| format!("{code:04X} is no character"));
    let mut check = |from: &str, want: &str| {
        let found = compose(from);
        compared.check(found.as_deref() == Ok(want), || format!("{from:?} gives {found:?}, not {want:?}"));
    };
    for (&with, &(without, mark)) in &accents.splits {
        let (with, without) = (letter(with)?, letter(without)?);
        if mark == 0 {
            check(&String::from(with), &String::from(without));
        } else if !accents.joins.contains_key(&(u32::from(without), mark)) {
            check(&String::from(with), &format!("{without}{}", letter(mark)?));
        } else {
            check(&format!("{without}{}", letter(mark)?), &String::from(with));
        }
    }
    for letter in ('\0'..=char::MAX).filter(|letter| accents.splits.get(&u32::from(*letter)).is_none_or(|parts| accents.joins.contains_key(parts))) {
        let text = String::from(letter);
        check(&text, &text);
    }
    Ok(compared)
}

/// The parts of every row of up to six signs, written and read again, are the same and right.
fn verify_marks() -> Outcome<Compared> {
    const SIGNS: [char; 10] = ['\\', '[', ']', '{', '}', '#', '=', 'r', '\r', 'é'];
    let mut compared = Compared::default();
    let mut rows = vec![String::new()];
    for _ in 0..6 {
        rows = rows.iter().flat_map(|row| SIGNS.map(|sign| format!("{row}{sign}"))).collect();
        for row in &rows {
            let first = parts(row).map_err(|error| error.to_string())?.parts;
            let again = parts(&escaped(&first)?).map_err(|error| error.to_string())?;
            compared.check(again.parts == first && again.faults.is_empty(), || format!("{row:?}: {first:?}, then {again:?}"));
            let events = as_events(&first)?;
            let row: Vec<&str> = events.iter().map(String::as_str).collect();
            let found = pieces(&row).map_err(|error| error.to_string())?;
            let from_events = joined(found.into_iter().flat_map(|event| event.pieces));
            compared.check(from_events == first, || format!("{row:?}: {first:?}, in events {from_events:?}"));
        }
    }
    Ok(compared)
}

/// The parts, each of them whole again. Only a fact is written in several events.
fn joined(pieces: impl Iterator<Item = LyricPiece>) -> Vec<LyricPart> {
    let mut parts: Vec<LyricPart> = Vec::new();
    for piece in pieces {
        match (parts.last_mut(), piece.part) {
            (Some(LyricPart::Song { value, .. }), LyricPart::Song { value: more, .. }) if piece.from_before => {
                for part in more {
                    match (value.last_mut(), part) {
                        (Some(ValuePart::Text(text)), ValuePart::Text(more)) => text.push_str(&more),
                        (_, part) => value.push(part),
                    }
                }
            }
            (_, part) => parts.push(part),
        }
    }
    parts
}

/// The text that a line states in hexadecimal.
fn text_of(line: &str) -> Outcome<(TextKind, Vec<u8>)> {
    let (kind, digits) = line.strip_prefix('L').map_or((TextKind::Text, line), |rest| (TextKind::Lyric, rest));
    let digits: Vec<char> = digits.chars().filter(|digit| !digit.is_whitespace()).collect();
    if digits.len() % 2 != 0 {
        return Err(format!("half a byte at the end of {line:?}").into());
    }
    let bytes = digits.chunks(2).map(|pair| Ok(u8::try_from(hex(&String::from_iter(pair))?)?)).collect::<Outcome<_>>()?;
    Ok((kind, bytes))
}

fn recognise(file: &str) -> Outcome<()> {
    let file = fs::read_to_string(file)?;
    let mut texts = Vec::new();
    for line in file.lines() {
        texts.push(text_of(line)?);
    }
    let known = guess(texts.iter().map(|(kind, bytes)| (*kind, bytes.as_slice())), None).map_err(|error| error.to_string())?;
    for ((_, bytes), known) in texts.into_iter().zip(known) {
        let text = text::Text::read(bytes, known).map_err(|error| error.to_string())?;
        println!("{known:?}: {:?}", text.text);
    }
    Ok(())
}

// Run by `cargo test -p check`.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_digits_holds_whole_bytes() {
        let bytes = |line: &str| text_of(line).map(|(kind, bytes)| (kind == TextKind::Lyric, bytes)).map_err(|error| error.to_string());
        assert_eq!(bytes("48 65"), Ok((false, vec![0x48, 0x65])));
        assert_eq!(bytes("L4865"), Ok((true, vec![0x48, 0x65])));
        assert_eq!(bytes(""), Ok((false, vec![])));
        assert_eq!(bytes("48 6"), Err("half a byte at the end of \"48 6\"".to_owned()));
        assert_eq!(bytes("L486"), Err("half a byte at the end of \"L486\"".to_owned()));
        assert!(bytes("4G").is_err());
    }
}
