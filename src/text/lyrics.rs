//! The marks in lyrics (RP-017, RP-026).

use alloc::{string::String, vec::Vec};
use core::fmt;

use super::{
    encoding::{Encoding, has},
    print::Quoted,
};
use crate::{
    mem::{self, OutOfMemory},
    numbered::Numbering,
};

/// A part of a lyric: words, or what a mark in it means (RP-017, RP-026).
///
/// A mark is a control byte, or a `\` with a letter, or text in brackets. `\\`, `\[`, `\]`, `\{` and `\}` mean the second character
/// itself.
#[derive(PartialEq, Eq)]
pub enum LyricPart {
    /// Words or syllables. A space ends a word: `Hel` and then `lo ` are one word.
    Text(String),
    /// The end of a line: the byte `0D`, or the two characters `\r`.
    LineEnd,
    /// The end of a paragraph: the byte `0A`, or `\n`.
    ParagraphEnd,
    /// A tab: the byte `09`, or `\t`.
    Tab,
    /// `[…]`: ruby, small letters that are shown above the text before them, for example the pronunciation of Japanese characters.
    /// At the start of a lyric they belong to the text of the lyric before.
    Ruby(String),
    /// `{#field=value}`: a fact about the song. `{#}` ends the facts; field and value are then empty.
    Song {
        /// The name of the fact, as written: `Title`, `Composer`, `Lyrics`, `Artist` or another.
        field: String,
        /// The fact itself.
        value: Vec<ValuePart>,
    },
}

/// A part of the value in [`LyricPart::Song`].
#[derive(PartialEq, Eq)]
pub enum ValuePart {
    /// Words. The ends of lines and paragraphs, and tabs, are in it as the characters `\r`, `\n` and `\t`.
    Text(String),
    /// `[…]`: ruby, small letters above the text before them. Here it is always complete in one event.
    Ruby(String),
}

impl ValuePart {
    /// A copy.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(match self {
            Self::Text(text) => Self::Text(mem::text(text)?),
            Self::Ruby(text) => Self::Ruby(mem::text(text)?),
        })
    }
}

impl fmt::Debug for ValuePart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(f, "Text({:?})", Quoted(text)),
            Self::Ruby(text) => write!(f, "Ruby({:?})", Quoted(text)),
        }
    }
}

impl LyricPart {
    /// A copy.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(match self {
            Self::Text(text) => Self::Text(mem::text(text)?),
            Self::LineEnd => Self::LineEnd,
            Self::ParagraphEnd => Self::ParagraphEnd,
            Self::Tab => Self::Tab,
            Self::Ruby(text) => Self::Ruby(mem::text(text)?),
            Self::Song { field, value } => {
                let mut parts = Vec::new();
                mem::reserve_exact(&mut parts, value.len())?;
                for part in value {
                    mem::push(&mut parts, part.try_clone()?)?;
                }
                Self::Song {
                    field: mem::text(field)?,
                    value: parts,
                }
            }
        })
    }
}

impl fmt::Debug for LyricPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(f, "Text({:?})", Quoted(text)),
            Self::LineEnd => f.write_str("LineEnd"),
            Self::ParagraphEnd => f.write_str("ParagraphEnd"),
            Self::Tab => f.write_str("Tab"),
            Self::Ruby(text) => write!(f, "Ruby({:?})", Quoted(text)),
            Self::Song { field, value } => write!(
                f,
                "Song {{ field: {:?}, value: {:?} }}",
                Quoted(field),
                value
            ),
        }
    }
}

/// The parts of a lyric, and the marks in it that are wrong. [`parts`] gives it.
#[derive(Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LyricParts {
    /// The parts in their order. A mark that only states the encoding, such as `{@LATIN}`, is left out.
    pub parts: Vec<LyricPart>,
    /// The wrong marks, in the order in which they were found.
    pub faults: Vec<MarkFault>,
}

/// A mark in a lyric that is wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MarkFault {
    /// What is wrong.
    pub kind: MarkFaultKind,
    /// Where the mark begins, in bytes from the start of the text.
    pub at: usize,
}

/// What is wrong with a mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MarkFaultKind {
    /// No document defines this mark, or it is not allowed at this place. It stays in the text as it is.
    Undefined,
    /// A bracket opens, but nothing closes it. It stays in the text as it is.
    NotClosed,
    /// A bracket that nothing closes, but that must end at what follows: a ruby at a tab, line end, paragraph end, or brace; a
    /// fact about the song at the next fact. It is read as if it were closed there.
    ClosedByNext,
    /// The end of a line or paragraph is the single byte `0D` or `0A`, although the text is UTF-16, where each character has at
    /// least two bytes. It is read as that end.
    OneByteLineEnd,
}

/// The encoding that a lyric states at its start, and the length of that mark. The encoding is `None` if no document defines the
/// code set.
pub(crate) fn code_set(bytes: &[u8]) -> Option<(Option<Encoding>, usize)> {
    let rest = bytes.strip_prefix(b"{@")?;
    let end = rest.iter().place_of(|byte| *byte == b'}')?;
    let encoding = match rest.get(..end)? {
        b"LATIN" | b"Latin" | b"latin" => Some(Encoding::Windows1252),
        b"JP" | b"Jp" | b"jp" => Some(Encoding::ShiftJis),
        _ => None,
    };
    // The two bytes before the name and the one behind it; the sum is at most the length of `bytes`.
    Some((encoding, end.saturating_add(3)))
}

/// The length of the mark at the start of a lyric that states a defined code set. It is the same in its characters:
/// such a mark is ASCII, and so is it in each code set that it can state.
pub(crate) fn mark_len(bytes: &[u8]) -> usize {
    code_set(bytes)
        .filter(|(encoding, _)| encoding.is_some())
        .map_or(0, |(_, len)| len)
}

/// Whether a lyric only states its encoding.
pub(crate) fn only_states_code_set(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    code_set(bytes).is_some_and(|(_, len)| len == bytes.len())
}

/// The lyric that states an encoding. `None` if RP-026 has no mark for it.
pub(crate) const fn statement(encoding: Encoding) -> Option<&'static [u8]> {
    match encoding {
        Encoding::Windows1252 => Some(b"{@LATIN}"),
        Encoding::ShiftJis => Some(b"{@JP}"),
        _ => None,
    }
}

/// A lyric in a row: its characters, and how many bytes of them, at the start, are the mark of a code set.
pub(crate) type InRow<'a> = (&'a str, usize);

/// Goes through a row of lyrics mark by mark.
#[derive(Clone, Copy)]
struct Marks<'a> {
    row: &'a [InRow<'a>],
    lyric: usize,
    /// In bytes from the start of that lyric.
    at: usize,
}

enum Mark {
    /// A letter that means itself, with or without a `\` before it.
    Letter(char),
    /// `0D`, `0A`, `09`, written so or as `\r`, `\n`, `\t`.
    Control(char),
    /// One of `[ ] { }`.
    Bracket(char),
    /// A `\` that makes no known mark with what follows it.
    Backslash,
}

impl<'a> Marks<'a> {
    fn new(row: &'a [InRow<'a>]) -> Self {
        let mut marks = Self {
            row,
            lyric: 0,
            at: 0,
        };
        marks.pass_code_set();
        marks
    }

    fn text(&self) -> &'a str {
        self.row.get(self.lyric).map_or("", |(text, _)| text)
    }

    fn rest(&self) -> &'a str {
        self.text().get(self.at..).unwrap_or_default()
    }

    /// The mark of a code set at the start of a lyric does not belong to its text.
    fn pass_code_set(&mut self) {
        self.at = self.row.get(self.lyric).map_or(0, |(_, mark)| *mark);
    }

    /// Goes to the start of the next lyric. At the last one it does nothing and gives `false`.
    fn next_lyric(&mut self) -> bool {
        // At most the length of the row.
        let next = self.lyric.saturating_add(1);
        if next >= self.row.len() {
            return false;
        }
        self.lyric = next;
        self.pass_code_set();
        true
    }

    /// The next mark of this lyric.
    fn next(&mut self) -> Option<Mark> {
        let mut letters = self.rest().chars();
        let first = letters.next()?;
        let (mark, len) = match first {
            '\r' | '\n' | '\t' => (Mark::Control(first), 1),
            '[' | ']' | '{' | '}' => (Mark::Bracket(first), 1),
            '\\' => match letters.next() {
                Some('r') => (Mark::Control('\r'), 2),
                Some('n') => (Mark::Control('\n'), 2),
                Some('t') => (Mark::Control('\t'), 2),
                Some(letter @ ('\\' | '[' | ']' | '{' | '}')) => (Mark::Letter(letter), 2),
                _ => (Mark::Backslash, 1),
            },
            _ => (Mark::Letter(first), first.len_utf8()),
        };
        // Never beyond the end of the text.
        self.at = self.at.saturating_add(len);
        Some(mark)
    }
}

/// What one event holds of a part of a lyric. Ruby and facts about the song can be spread over several events; each event then has
/// a piece of them. All other parts are in one event.
#[derive(Debug, PartialEq, Eq)]
pub struct LyricPiece {
    /// The words, mark and so on in this event. The name of a fact is only in its first piece.
    pub part: LyricPart,
    /// Whether the part began in an earlier event. Only possible for [`LyricPart::Ruby`] and [`LyricPart::Song`].
    pub from_before: bool,
    /// Whether the part goes on in the next event. Only possible for the same two.
    pub goes_on: bool,
}

/// What one lyric contains. [`pieces`] gives one for each lyric.
#[derive(Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LyricPieces {
    /// The pieces in their order. A mark that only states the encoding is left out.
    pub pieces: Vec<LyricPiece>,
    /// The wrong marks, in the order in which they were found. A bracket that is not closed, or is closed only by what follows, is
    /// listed in the lyric in which it opens.
    pub faults: Vec<MarkFault>,
}

/// Reads the marks in the text of one lyric. Wrong marks stay in the text and are listed in [`LyricParts::faults`].
///
/// A ruby or a fact about the song that goes on in the next lyric counts as not closed here. For such lyrics use [`pieces`].
pub fn parts(text: &str) -> Result<LyricParts, OutOfMemory> {
    parts_behind((text, mark_len(text.as_bytes())))
}

/// The same for a text of which the mark is known.
pub(super) fn parts_behind(lyric: InRow<'_>) -> Result<LyricParts, OutOfMemory> {
    let mut found = LyricParts::default();
    for lyric in pieces_behind(&[lyric])? {
        mem::reserve_exact(&mut found.parts, lyric.pieces.len())?;
        for piece in lyric.pieces {
            mem::push(&mut found.parts, piece.part)?;
        }
        found.faults = lyric.faults;
    }
    Ok(found)
}

/// Reads the marks in several lyrics that follow each other in one track, and gives one entry for each.
///
/// You need this because a ruby or a fact about the song can be spread over several lyrics. A fact can change its encoding in
/// between, a ruby cannot. Wrong marks stay in the text and are listed. (AMEI's guide to RP-026, 3-2 and 3-3-1)
pub fn pieces(row: &[&str]) -> Result<Vec<LyricPieces>, OutOfMemory> {
    let mut marked = Vec::new();
    mem::reserve_exact(&mut marked, row.len())?;
    for text in row {
        mem::push(&mut marked, (*text, mark_len(text.as_bytes())))?;
    }
    pieces_behind(&marked)
}

/// The same for texts of which the marks are known: `{@LATIN}` in UTF-16 is none.
pub(crate) fn pieces_behind(row: &[InRow<'_>]) -> Result<Vec<LyricPieces>, OutOfMemory> {
    let mut all = Vec::new();
    mem::reserve_exact(&mut all, row.len())?;
    if row.is_empty() {
        return Ok(all);
    }
    let mut found = LyricPieces::default();
    let mut run = String::new();
    let mut marks = Marks::new(row);
    // Ends: each round takes a letter or goes on to the next lyric; a ruby or a fact ends behind its first bracket.
    loop {
        let at = marks.at;
        let (kind, letter) = match marks.next() {
            None => {
                end_run(&mut found.pieces, &mut run)?;
                mem::push(&mut all, core::mem::take(&mut found))?;
                if !marks.next_lyric() {
                    return Ok(all);
                }
                continue;
            }
            Some(Mark::Letter(letter)) => {
                mem::push_char(&mut run, letter)?;
                continue;
            }
            Some(Mark::Control(control)) => {
                end_run(&mut found.pieces, &mut run)?;
                let part = match control {
                    '\r' => LyricPart::LineEnd,
                    '\n' => LyricPart::ParagraphEnd,
                    _ => LyricPart::Tab,
                };
                mem::push(&mut found.pieces, whole(part))?;
                continue;
            }
            Some(Mark::Backslash) => (MarkFaultKind::Undefined, '\\'),
            Some(Mark::Bracket(bracket)) => {
                let span = match bracket {
                    '[' => ruby(marks, at)?,
                    '{' => song(marks, at)?,
                    _ => Err(MarkFaultKind::Undefined),
                };
                match span {
                    Ok(span) => {
                        end_run(&mut found.pieces, &mut run)?;
                        marks = span.marks;
                        span.end(&mut all, &mut found)?;
                        continue;
                    }
                    Err(kind) => (kind, bracket),
                }
            }
        };
        mem::push_char(&mut run, letter)?;
        mem::push(&mut found.faults, MarkFault { kind, at })?;
    }
}

/// A part that is complete in one event.
const fn whole(part: LyricPart) -> LyricPiece {
    LyricPiece {
        part,
        from_before: false,
        goes_on: false,
    }
}

fn end_run(pieces: &mut Vec<LyricPiece>, run: &mut String) -> Result<(), OutOfMemory> {
    if run.is_empty() {
        Ok(())
    } else {
        mem::push(pieces, whole(LyricPart::Text(core::mem::take(run))))
    }
}

/// What one event holds of a ruby or of the value of a fact.
#[derive(Default)]
struct Held {
    /// The parts of a value that are complete; none in a ruby.
    parts: Vec<ValuePart>,
    /// The letters after them.
    text: String,
    /// Where a ruby in a value began, and the letters before it, while it is open.
    ruby: Option<(usize, String)>,
    faults: Vec<MarkFault>,
}

impl Held {
    fn fault(&mut self, kind: MarkFaultKind, at: usize) -> Result<(), OutOfMemory> {
        mem::push(&mut self.faults, MarkFault { kind, at })
    }

    fn end_text(&mut self, text: String) -> Result<(), OutOfMemory> {
        if text.is_empty() {
            Ok(())
        } else {
            mem::push(&mut self.parts, ValuePart::Text(text))
        }
    }

    /// `[` in a value.
    fn open_ruby(&mut self, at: usize) -> Result<(), OutOfMemory> {
        self.give_up_ruby()?;
        self.ruby = Some((at, core::mem::take(&mut self.text)));
        Ok(())
    }

    /// Ends an open ruby. `false` if there is none.
    fn close_ruby(&mut self) -> Result<bool, OutOfMemory> {
        let Some((_, before)) = self.ruby.take() else {
            return Ok(false);
        };
        let ruby = core::mem::take(&mut self.text);
        self.end_text(before)?;
        mem::push(&mut self.parts, ValuePart::Ruby(ruby))?;
        Ok(true)
    }

    /// The same before something that cannot be inside a ruby.
    fn cut_ruby(&mut self) -> Result<(), OutOfMemory> {
        if let Some((at, _)) = self.ruby {
            self.fault(MarkFaultKind::ClosedByNext, at)?;
        }
        self.close_ruby().map(|_| ())
    }

    /// A ruby that nothing closes is none: its bracket becomes a letter.
    fn give_up_ruby(&mut self) -> Result<(), OutOfMemory> {
        let Some((at, mut text)) = self.ruby.take() else {
            return Ok(());
        };
        self.fault(MarkFaultKind::NotClosed, at)?;
        mem::push_char(&mut text, '[')?;
        mem::push_str(&mut text, &self.text)?;
        self.text = text;
        Ok(())
    }

    fn into_value(mut self) -> Result<Vec<ValuePart>, OutOfMemory> {
        let text = core::mem::take(&mut self.text);
        self.end_text(text)?;
        Ok(self.parts)
    }
}

/// A ruby or a fact while it is read.
struct Span<'a> {
    /// The name of a fact; `None` in a ruby.
    field: Option<String>,
    /// The events that it has passed.
    passed: Vec<Held>,
    here: Held,
    /// The reading place.
    marks: Marks<'a>,
}

/// What was read, or why it is no ruby or fact. In that case nothing found inside is listed: reading goes on right after the
/// bracket and meets it again.
type Bracketed<'a> = Result<Result<Span<'a>, MarkFaultKind>, OutOfMemory>;

impl<'a> Span<'a> {
    fn new(field: Option<String>, marks: Marks<'a>) -> Self {
        Self {
            field,
            passed: Vec::new(),
            here: Held::default(),
            marks,
        }
    }

    /// Goes on in the next lyric. `false` after the last one.
    fn pass(&mut self) -> Result<bool, OutOfMemory> {
        if !self.marks.next_lyric() {
            return Ok(false);
        }
        mem::push(&mut self.passed, core::mem::take(&mut self.here))?;
        Ok(true)
    }

    fn letter(&mut self, letter: char) -> Result<(), OutOfMemory> {
        mem::push_char(&mut self.here.text, letter)
    }

    /// A mark that means nothing here stays as a letter.
    fn undefined(&mut self, letter: char, at: usize) -> Result<(), OutOfMemory> {
        self.letter(letter)?;
        self.here.fault(MarkFaultKind::Undefined, at)
    }

    /// Closes it before `next`, which cannot be inside. If it has no letter in that event, it ended in the one before.
    fn close_before(mut self, next: Marks<'a>, start: usize) -> Result<Self, OutOfMemory> {
        self.marks = next;
        // Ends: each round takes a lyric out of `passed`.
        while self.here.text.is_empty() && self.here.parts.is_empty() {
            let Some(before) = self.passed.pop() else {
                break;
            };
            self.here = before;
            // At least one lyric was passed.
            self.marks.lyric = self.marks.lyric.saturating_sub(1);
            self.marks.at = self.marks.text().len();
        }
        let first = self.passed.first_mut().unwrap_or(&mut self.here);
        first.fault(MarkFaultKind::ClosedByNext, start)?;
        Ok(self)
    }

    /// Puts its pieces into the events to which they belong.
    fn end(self, all: &mut Vec<LyricPieces>, found: &mut LyricPieces) -> Result<(), OutOfMemory> {
        let Self {
            mut field,
            passed,
            here,
            ..
        } = self;
        let is_song = field.is_some();
        let mut put = |held: Held, from_before, goes_on, found: &mut LyricPieces| {
            mem::extend(&mut found.faults, &held.faults)?;
            let part = if is_song {
                LyricPart::Song {
                    field: field.take().unwrap_or_default(),
                    value: held.into_value()?,
                }
            } else {
                LyricPart::Ruby(held.text)
            };
            mem::push(
                &mut found.pieces,
                LyricPiece {
                    part,
                    from_before,
                    goes_on,
                },
            )
        };
        let mut from_before = false;
        for held in passed {
            put(held, from_before, true, found)?;
            mem::push(all, core::mem::take(found))?;
            from_before = true;
        }
        put(here, from_before, false, found)
    }
}

/// Reads what follows `[`. It looks no further than the next bracket that opens, so all of them together take no longer than the
/// row is.
fn ruby(marks: Marks<'_>, start: usize) -> Bracketed<'_> {
    let mut span = Span::new(None, marks);
    // Ends: each round takes a letter or goes on to the next lyric.
    loop {
        let before = span.marks;
        match span.marks.next() {
            Some(Mark::Letter(letter)) => span.letter(letter)?,
            Some(Mark::Bracket(']')) => return Ok(Ok(span)),
            Some(Mark::Bracket('{') | Mark::Control(_)) => {
                return span.close_before(before, start).map(Ok);
            }
            Some(Mark::Bracket('[')) => return Ok(Err(MarkFaultKind::NotClosed)),
            Some(Mark::Bracket(letter)) => span.undefined(letter, before.at)?,
            Some(Mark::Backslash) => span.undefined('\\', before.at)?,
            None => {
                if !span.pass()? {
                    return Ok(Err(MarkFaultKind::NotClosed));
                }
                if span.marks.at > 0 {
                    // The next lyric begins with the brace of a code set.
                    let next = span.marks;
                    return span.close_before(next, start).map(Ok);
                }
            }
        }
    }
}

/// Reads what follows `{`, no further than the next `{`. The name of a fact must be in one event.
fn song(mut marks: Marks<'_>, start: usize) -> Bracketed<'_> {
    let mut field = String::new();
    if !matches!(marks.next(), Some(Mark::Letter('#'))) {
        return Ok(Err(MarkFaultKind::Undefined));
    }
    // Ends: each round takes a letter.
    loop {
        match marks.next() {
            Some(Mark::Letter('=')) => break,
            Some(Mark::Letter(letter)) => mem::push_char(&mut field, letter)?,
            Some(Mark::Bracket('}')) if field.is_empty() => {
                return Ok(Ok(Span::new(Some(field), marks)));
            }
            None => return Ok(Err(MarkFaultKind::NotClosed)),
            Some(_) => return Ok(Err(MarkFaultKind::Undefined)),
        }
    }
    let mut span = Span::new(Some(field), marks);
    // Ends: each round takes a letter or goes on to the next lyric.
    loop {
        let before = span.marks;
        match span.marks.next() {
            Some(Mark::Letter(letter)) => span.letter(letter)?,
            Some(Mark::Control(letter)) => {
                span.here.cut_ruby()?;
                span.letter(letter)?;
            }
            Some(Mark::Bracket('}')) => {
                span.here.cut_ruby()?;
                return Ok(Ok(span));
            }
            Some(Mark::Bracket('{')) if before.rest().starts_with("{#") => {
                span.here.cut_ruby()?;
                return span.close_before(before, start).map(Ok);
            }
            Some(Mark::Bracket('{')) => return Ok(Err(MarkFaultKind::NotClosed)),
            Some(Mark::Bracket('[')) => span.here.open_ruby(before.at)?,
            Some(Mark::Bracket(letter)) => {
                if !span.here.close_ruby()? {
                    span.undefined(letter, before.at)?;
                }
            }
            Some(Mark::Backslash) => span.undefined('\\', before.at)?,
            None => {
                span.here.give_up_ruby()?;
                if !span.pass()? {
                    return Ok(Err(MarkFaultKind::NotClosed));
                }
            }
        }
    }
}

/// Why parts of a lyric cannot be written as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LyricError {
    /// A part contains something that no mark can express: the end of a line or a tab in a ruby or in the name of a fact, a `=` in
    /// the name of a fact, a name in a later piece of a fact, or a piece wrongly marked as continuing (`from_before` / `goes_on`).
    NoMark {
        /// The number of the part in the list, from 0.
        part: usize,
    },
    /// Memory ran out.
    Memory,
}

impl From<OutOfMemory> for LyricError {
    fn from(_: OutOfMemory) -> Self {
        Self::Memory
    }
}

impl fmt::Display for LyricError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoMark { part } => write!(
                f,
                "part {part}: cannot be represented in RP-026 lyric markup"
            ),
            Self::Memory => OutOfMemory.fmt(f),
        }
    }
}

impl core::error::Error for LyricError {}

/// Writes the parts of a lyric as text with marks, the reverse of [`parts`].
///
/// A `\r`, `\n` or tab inside a [`LyricPart::Text`] gets its mark too, so [`parts`] gives it back as [`LyricPart::LineEnd`],
/// [`LyricPart::ParagraphEnd`] or [`LyricPart::Tab`].
pub fn escaped(parts: &[LyricPart]) -> Result<String, LyricError> {
    let mut text = String::new();
    for (part, what) in parts.iter().numbered() {
        if !has_mark(what) {
            return Err(LyricError::NoMark { part });
        }
        spell(what, true, true, &mut |letter| {
            write_letter(&mut text, letter)
        })?;
    }
    Ok(text)
}

/// Writes the pieces of one event as text with marks, the reverse of [`pieces`]. A bracket is written only in the event in which
/// the ruby or the fact begins or ends.
pub fn escaped_pieces(pieces: &[LyricPiece]) -> Result<String, LyricError> {
    let mut text = String::new();
    for (
        part,
        LyricPiece {
            part: what,
            from_before,
            goes_on,
        },
    ) in pieces.iter().numbered()
    {
        // Only the first can go on from the event before, and only the last into the next.
        let is_inside =
            (*from_before && part > 0) || (*goes_on && part.saturating_add(1) < pieces.len());
        let can = match what {
            _ if is_inside => false,
            LyricPart::Ruby(_) => true,
            LyricPart::Song { field, .. } => !*from_before || field.is_empty(),
            _ => !*from_before && !*goes_on,
        };
        if !can || !has_mark(what) {
            return Err(LyricError::NoMark { part });
        }
        spell(what, !*from_before, !*goes_on, &mut |letter| {
            write_letter(&mut text, letter)
        })?;
    }
    Ok(text)
}

/// The texts of the events of one new lyric, at least one, with their marks. The end of a line, the end of a paragraph and a tab
/// each get an event of their own, wherever they are in the parts (RP-017, points 4 and 5; AMEI's guide to RP-026, 3-4-1, and for
/// facts 3-2).
pub(crate) fn as_events(parts: &[LyricPart]) -> Result<Vec<String>, LyricError> {
    let mut events = Vec::new();
    let mut words = String::new();
    for (part, what) in parts.iter().numbered() {
        if !has_mark(what) {
            return Err(LyricError::NoMark { part });
        }
        spell(what, true, true, &mut |letter| {
            if !is_control(letter) {
                return mem::push_char(&mut words, letter);
            }
            if !words.is_empty() {
                mem::push(&mut events, core::mem::take(&mut words))?;
            }
            mem::push(&mut events, mem::text(letter.encode_utf8(&mut [0; 4]))?)
        })?;
    }
    if !words.is_empty() || events.is_empty() {
        mem::push(&mut events, words)?;
    }
    Ok(events)
}

fn has_mark(part: &LyricPart) -> bool {
    match part {
        LyricPart::Ruby(text) => !text.contains(is_control),
        LyricPart::Song { field, value } => {
            let is_right = |part: &ValuePart| match part {
                ValuePart::Text(_) => true,
                ValuePart::Ruby(text) => !text.contains(is_control),
            };
            !field.contains(['\r', '\n', '\t', '=']) && value.iter().all(is_right)
        }
        _ => true,
    }
}

/// Whether it has a mark of its own: `\r`, `\n` or `\t`.
const fn is_control(letter: char) -> bool {
    matches!(letter, '\r' | '\n' | '\t')
}

/// Adds a letter that [`spell`] gave.
fn write_letter(text: &mut String, letter: char) -> Result<(), OutOfMemory> {
    match letter {
        '\r' => mem::push_str(text, "\\r"),
        '\n' => mem::push_str(text, "\\n"),
        '\t' => mem::push_str(text, "\\t"),
        _ => mem::push_char(text, letter),
    }
}

/// Hands on the letters of a part with its marks; of a piece with its first bracket only, its last, or none.
/// The ends of lines and tabs come as they are.
fn spell<E>(
    part: &LyricPart,
    opens: bool,
    closes: bool,
    put: &mut impl FnMut(char) -> Result<(), E>,
) -> Result<(), E> {
    match part {
        LyricPart::Text(text) => spell_text(text, put),
        LyricPart::LineEnd => put('\r'),
        LyricPart::ParagraphEnd => put('\n'),
        LyricPart::Tab => put('\t'),
        LyricPart::Ruby(text) => spell_ruby(text, opens, closes, put),
        LyricPart::Song { field, value } => {
            if opens {
                put('{')?;
                put('#')?;
                spell_text(field, put)?;
                if !field.is_empty() || !value.is_empty() || !closes {
                    put('=')?;
                }
            }
            for part in value {
                match part {
                    ValuePart::Text(text) => spell_text(text, put)?,
                    ValuePart::Ruby(text) => spell_ruby(text, true, true, put)?,
                }
            }
            if closes { put('}') } else { Ok(()) }
        }
    }
}

fn spell_ruby<E>(
    text: &str,
    opens: bool,
    closes: bool,
    put: &mut impl FnMut(char) -> Result<(), E>,
) -> Result<(), E> {
    if opens {
        put('[')?;
    }
    spell_text(text, put)?;
    if closes { put(']') } else { Ok(()) }
}

fn spell_text<E>(text: &str, put: &mut impl FnMut(char) -> Result<(), E>) -> Result<(), E> {
    for letter in text.chars() {
        if matches!(letter, '\\' | '[' | ']' | '{' | '}') {
            put('\\')?;
        }
        put(letter)?;
    }
    Ok(())
}

/// Which code sets have all letters of the lyrics.
pub(crate) struct Letters {
    pub ascii: bool,
    latin: bool,
    japanese: bool,
}

impl Letters {
    pub const fn new() -> Self {
        Self {
            ascii: true,
            latin: true,
            japanese: true,
        }
    }

    pub fn add(&mut self, letter: char) {
        if !letter.is_ascii() {
            self.ascii = false;
            self.latin = self.latin && has(Encoding::Windows1252, letter);
            self.japanese = self.japanese && has(Encoding::ShiftJis, letter);
        }
    }

    /// Whether a code set that a lyric can state has all of them.
    pub const fn fit(&self, encoding: Encoding) -> bool {
        match encoding {
            Encoding::Windows1252 => self.latin,
            Encoding::ShiftJis => self.japanese,
            _ => encoding.is_utf16(),
        }
    }

    pub const fn best(&self) -> Encoding {
        if self.latin {
            Encoding::Windows1252
        } else if self.japanese {
            Encoding::ShiftJis
        } else {
            Encoding::Utf16Be
        }
    }
}
