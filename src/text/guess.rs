//! Which encoding each text of a file has.

use alloc::vec::Vec;
use core::convert::Infallible;

use super::{
    Known,
    encoding::{Encoding, by_mark, each_japanese, each_letter},
    letters::{Script, is_capital},
    lyrics::code_set,
};
use crate::{
    mem::{self, OutOfMemory},
    smf::TextKind,
};

/// Finds the encoding of each text of a file, and says how it was found. Gives one entry for each text, in the same order.
///
/// Give all texts of the file together, in the order of their time; at the same time by track, then by place in the track. The
/// order matters because an encoding that a lyric states applies to all lyrics after it.
///
/// What the file states counts first, then plain ASCII, then valid UTF-8. All other texts are judged together and get the same
/// encoding, the one that fits their letters best: Windows-1252, 1250, 1251 or 1253, or Shift-JIS. If several of the four fit
/// equally well, `prefer` decides; with `None` it is the first of them in this order.
///
/// `prefer` only decides between these four. UTF-8, UTF-16 and Shift-JIS are recognised by their bytes, so naming one of them here
/// changes nothing. If you know that a text has one of them, decode it with [`Text::as_encoding`](super::Text::as_encoding).
pub fn guess<'a>(
    texts: impl IntoIterator<Item = (TextKind, &'a [u8])>,
    prefer: Option<Encoding>,
) -> Result<Vec<Known>, OutOfMemory> {
    let mut all = Vec::new();
    let mut heard = Heard::new();
    for (kind, bytes) in texts {
        // Right if all that are unclear turn out to be Windows-1252; else it is changed below.
        let known = heard
            .hear(kind, bytes)
            .unwrap_or(judged(kind, Encoding::Windows1252));
        mem::push(&mut all, known)?;
    }
    let best = heard.best(prefer);
    if best != Encoding::Windows1252 {
        for known in &mut all {
            if matches!(known, Known::ByStandard | Known::Guessed(_)) {
                *known = Known::Guessed(best);
            }
        }
    }
    Ok(all)
}

/// How the encoding of an unclear text was found, if `best` fits all of them best.
pub(crate) fn judged(kind: TextKind, best: Encoding) -> Known {
    if kind == TextKind::Lyric && best == Encoding::Windows1252 {
        Known::ByStandard
    } else {
        Known::Guessed(best)
    }
}

/// What the texts of a file have shown so far about their encodings.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Heard {
    /// The encoding that a lyric has stated for the lyrics after it.
    declared: Option<Known>,
    unclear: Unclear,
}

impl Heard {
    pub const fn new() -> Self {
        Self {
            declared: None,
            unclear: Unclear::new(),
        }
    }

    /// Takes note of the next text. `None` if its encoding can only be told from all unclear texts together.
    pub fn hear(&mut self, kind: TextKind, bytes: &[u8]) -> Option<Known> {
        let known = self.follow(kind, bytes);
        if known.is_none() {
            self.unclear.add(bytes);
        }
        known
    }

    /// The same for a text that was heard before.
    pub fn follow(&mut self, kind: TextKind, bytes: &[u8]) -> Option<Known> {
        if kind == TextKind::Lyric {
            self.declared = declaration(bytes).or(self.declared);
            if self.declared.is_some() {
                return self.declared;
            }
        }
        if let Some(encoding) = by_mark(bytes) {
            Some(Known::Declared(encoding))
        } else if bytes.is_ascii() {
            Some(Known::Ascii)
        } else if core::str::from_utf8(bytes).is_ok_and(|text| !is_chance_utf8(text)) {
            Some(Known::Utf8)
        } else {
            None
        }
    }

    /// The encoding that a lyric has stated for the next one. `None` if none has.
    pub const fn declared(&self) -> Option<Known> {
        self.declared
    }

    /// The most likely encoding of all unclear texts together.
    pub fn best(&self, prefer: Option<Encoding>) -> Encoding {
        self.unclear.best(prefer)
    }

    /// At the same place, but with the unclear texts that `all` has heard.
    pub const fn knowing(self, all: &Self) -> Self {
        Self {
            declared: self.declared,
            unclear: all.unclear,
        }
    }
}

/// Whether UTF-8 bytes can be mistaken for a Windows encoding [by chance](is_chance).
fn is_chance_utf8(text: &str) -> bool {
    is_chance(text)
        && Unclear::new()
            .breaks
            .iter()
            .any(|(encoding, _)| breaks(text.as_bytes(), *encoding) == 0)
}

/// Whether a UTF-8 byte payload needs a leading byte order mark to round-trip: either bare bytes would be mistaken for a Windows
/// encoding by chance, or a non-lyric text starts with U+FEFF itself.
pub(crate) fn needs_utf8_mark(text: &str, is_lyric: bool) -> bool {
    (!is_lyric && text.starts_with('\u{FEFF}')) || is_chance_utf8(text)
}

/// The bytes of a text that is no lyric in UTF-8, so that they are recognised as that: with a byte order mark where one is needed,
/// and a second trailing zero if the text itself ends with one (since reading strips one).
pub(crate) fn in_utf8(text: &str) -> Result<Vec<u8>, OutOfMemory> {
    // A trailing zero is doubled below, so the remaining zero prevents a Windows false positive.
    let mark = if text.starts_with('\u{FEFF}') || (!text.ends_with('\0') && is_chance_utf8(text)) {
        Encoding::Utf8.mark()
    } else {
        &[]
    };
    let extra_zero = usize::from(text.ends_with('\0'));
    let mut bytes = Vec::new();
    // All parts are in memory.
    mem::reserve_exact(
        &mut bytes,
        mark.len()
            .saturating_add(text.len())
            .saturating_add(extra_zero),
    )?;
    mem::extend(&mut bytes, mark)?;
    mem::extend(&mut bytes, text.as_bytes())?;
    if extra_zero > 0 {
        mem::push(&mut bytes, 0)?;
    }
    Ok(bytes)
}

/// Whether a text is valid UTF-8 as two letters of another encoding can be by chance: its only letter beyond ASCII has two bytes,
/// belongs to no Latin text, and is beside a Latin letter. `RÓŻA` in Windows-1250 is `RӯA`, and `MÍŠA` has a mark in place of the
/// two. The marks up to U+033F do belong to Latin texts whose letters are taken apart.
fn is_chance(text: &str) -> bool {
    let mut only = None;
    let mut before = None;
    let mut needs_latin = false;
    for letter in text.chars() {
        let now = Script::of(letter);
        if needs_latin && now != Some(Script::Latin) {
            return false;
        }
        needs_latin = false;
        if !letter.is_ascii() {
            let is_other = only.is_some_and(|only| only != letter);
            if is_other || !matches!(letter, '\u{250}'..='\u{2FF}' | '\u{340}'..='\u{7FF}') {
                return false;
            }
            only = Some(letter);
            needs_latin = before != Some(Script::Latin);
        }
        before = now;
    }
    only.is_some() && !needs_latin
}

/// The encoding that a lyric states for itself and for those after it.
fn declaration(bytes: &[u8]) -> Option<Known> {
    if let Some(encoding) = by_mark(bytes) {
        return Some(Known::Declared(encoding));
    }
    let (encoding, _) = code_set(bytes)?;
    Some(encoding.map_or(Known::UndefinedCodeSet, Known::Declared))
}

/// How well each possible encoding fits the texts whose encoding is not clear.
#[derive(Clone, Copy, Debug)]
struct Unclear {
    /// In the order that counts at a tie.
    breaks: [(Encoding, u64); 4],
    japanese: Japanese,
}

#[derive(Clone, Copy, Debug)]
struct Japanese {
    possible: bool,
    proven: bool,
}

/// A letter that no other encoding gives by chance.
#[derive(Clone, Copy)]
enum Proof {
    Kana,
    /// One of the first rows. The bytes of the others are common in words such as `és` or `ça`.
    Kanji,
    /// A kanji whose bytes are a quotation mark, a bullet or a dash of Windows and an ASCII letter, as in `80’s` or `5—I`. It counts
    /// only directly beside another Japanese character.
    LikeMark,
}

impl Proof {
    /// `first` and `second` are the bytes of its code. The kana and the common kanji begin with 81 to 9F.
    const fn of(letter: char, first: u8, second: u8) -> Option<Self> {
        match letter {
            '\u{3041}'..='\u{3096}'
            | '\u{309D}'..='\u{309F}'
            | '\u{30A1}'..='\u{30FA}'
            | '\u{30FC}'..='\u{30FF}' => Some(Self::Kana),
            // Half-width katakana have one byte.
            _ => match (Script::of(letter), first) {
                // Not 94, the closing quotation mark: a letter hardly ever follows it, but `年` is 94 4E.
                (Some(Script::Japanese), 0x91..=0x93 | 0x95..=0x97)
                    if second.is_ascii_alphabetic() =>
                {
                    Some(Self::LikeMark)
                }
                (Some(Script::Japanese), 0x81..=0x9F) => Some(Self::Kanji),
                _ => None,
            },
        }
    }

    /// What it still proves behind a letter of this script.
    const fn behind(self, script: Option<Script>) -> Option<Self> {
        match (self, script) {
            (Self::LikeMark, Some(Script::Japanese)) => Some(Self::Kanji),
            _ if self.stands_beside(script) => Some(self),
            _ => None,
        }
    }

    /// Whether it proves Japanese before a letter of this script, once [`Self::behind`] has allowed what is before it.
    const fn holds_before(self, script: Option<Script>) -> bool {
        self.stands_beside(script) && !matches!((self, script), (Self::LikeMark, None))
    }

    /// Whether it can be a proof beside a letter of this script.
    const fn stands_beside(self, script: Option<Script>) -> bool {
        match script {
            None | Some(Script::Japanese) => true,
            Some(Script::Latin) => matches!(self, Self::Kana),
            Some(Script::Greek | Script::Cyrillic) => false,
        }
    }
}

impl Unclear {
    const fn new() -> Self {
        Self {
            breaks: [
                (Encoding::Windows1252, 0),
                (Encoding::Windows1250, 0),
                (Encoding::Windows1251, 0),
                (Encoding::Windows1253, 0),
            ],
            japanese: Japanese {
                possible: true,
                proven: false,
            },
        }
    }

    fn add(&mut self, bytes: &[u8]) {
        for (encoding, count) in &mut self.breaks {
            // Here and below: at most a few for each byte in memory.
            *count = count.saturating_add(breaks(bytes, *encoding));
        }
        if self.japanese.possible {
            self.japanese.add(bytes);
        }
    }

    fn best(&self, prefer: Option<Encoding>) -> Encoding {
        if self.japanese.possible && self.japanese.proven {
            return Encoding::ShiftJis;
        }
        let fewest = self.breaks.iter().map(|(_, count)| *count).min();
        let mut best = self
            .breaks
            .iter()
            .filter(|(_, count)| Some(*count) == fewest)
            .map(|(encoding, _)| *encoding);
        let first = best.next().unwrap_or(Encoding::Windows1252);
        prefer
            .filter(|wanted| best.any(|encoding| encoding == *wanted))
            .unwrap_or(first)
    }
}

impl Japanese {
    fn add(&mut self, bytes: &[u8]) {
        let mut before = None;
        // A proof as far as the letter before it tells; the next one has to allow it too.
        let mut proof: Option<Proof> = None;
        let Ok(()) = each_japanese::<Infallible>(bytes, &mut |first, second, letter| {
            let now = letter.and_then(Script::of);
            self.possible &= letter.is_some();
            self.proven |= proof.is_some_and(|proof| proof.holds_before(now));
            let next = letter
                .filter(|_| !self.proven)
                .and_then(|letter| Proof::of(letter, first, second));
            proof = next.and_then(|proof| proof.behind(before));
            before = now;
            Ok(())
        });
        self.proven |= proof.is_some_and(|proof| proof.holds_before(None));
    }
}

/// How often letters are combined as in no language, for example a capital after a small letter. The more, the less likely the
/// encoding.
fn breaks(bytes: &[u8], encoding: Encoding) -> u64 {
    let latin = matches!(encoding, Encoding::Windows1250 | Encoding::Windows1252);
    let mut count = 0_u64;
    let mut before: Option<(Script, bool)> = None;
    // Whether a sign stands directly before that no word holds.
    let mut behind_sign = false;
    let mut word = Word::default();
    letters(bytes, encoding, |letter| {
        let mut broken = |is: bool| count = count.saturating_add(u64::from(is));
        if let Some(script) = Script::of(letter) {
            if let Some((script_before, small)) = before {
                broken(script_before != script);
                broken(small && is_capital(letter));
            }
            broken(behind_sign);
            behind_sign = false;
            before = Some((script, !is_capital(letter)));
            word.add(letter);
        } else {
            broken(letter == char::REPLACEMENT_CHARACTER || letter.is_control());
            broken(latin && word.lacks_ascii());
            // A sign between two letters is one break. Greek `΄` is valid after a Greek letter (ordinal mark such as `Α΄`, `Γ΄`),
            // not after another script or before any letter.
            let is_behind = before.is_some_and(|(script, _)| {
                is_sign(letter) || letter == '¿' || (letter == '΄' && script != Script::Greek)
            });
            broken(is_behind);
            behind_sign = (is_sign(letter) || letter == '΄') && !is_behind;
            before = None;
            word = Word::default();
        }
    });
    count.saturating_add(u64::from(latin && word.lacks_ascii()))
}

/// Signs that are never beside a letter: a raised number, a fraction, money, an accent alone. If Central European words are read as
/// Western European ones, they appear in place of letters: `¯ó³ty` is `Żółty`. The raised 2 is in `m²`, and is a sign in both.
const fn is_sign(letter: char) -> bool {
    matches!(
        letter,
        '¹' | '³'
            | '¼'
            | '½'
            | '¾'
            | '£'
            | '¥'
            | '¯'
            | '¨'
            | '¸'
            | '´'
            | '΅'
            | 'ˇ'
            | '˘'
            | '˛'
            | '˝'
            | '˙'
    )
}

/// The letters since the last character that is none.
#[derive(Default)]
struct Word {
    any: bool,
    several: bool,
    ascii: bool,
}

impl Word {
    const fn add(&mut self, letter: char) {
        self.several = self.any;
        self.any = true;
        self.ascii |= letter.is_ascii();
    }

    const fn lacks_ascii(&self) -> bool {
        self.several && !self.ascii
    }
}

fn letters(bytes: &[u8], encoding: Encoding, mut each: impl FnMut(char)) {
    let Ok(()) = each_letter::<Infallible>(bytes, encoding, &mut |letter| {
        each(letter);
        Ok(())
    });
}
