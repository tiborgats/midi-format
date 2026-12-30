//! Which bytes the texts of a file get when it is written, and how lyrics keep their meaning in an edit.
//!
//! A *code set* is the encoding that a lyric states at its start for itself and all lyrics after it: `{@LATIN}`, `{@JP}`, or a
//! byte order mark for UTF-16 (RP-026).

use alloc::vec::Vec;

use super::{
    Event, Smf, TextKind, What,
    edit::EditError,
    write::{
        At, Change, ChangeKind, EventPlace, LONGEST, LeftOut, NoLetter, Plan, Texts, Why, length,
    },
};
use crate::{
    mem::{self, OutOfMemory},
    music::texts::{
        KnownText, PlacedText, RawText, has_brackets, of_file, placed, placed_lyrics, said_anew,
    },
    text::{
        EncodeError, Encoding, Known, Letters, by_mark, code_set, decode, each_letter, encode,
        encode_into, in_utf8, needs_utf8_mark, only_states_code_set, recode_into, statement,
    },
};

/// The texts whose bytes differ from those in the [`Smf`].
#[derive(Default)]
pub(super) struct TextPlan {
    /// A lyric that states the code set. It stands at tick 0 of the first track, before all other lyrics.
    pub statement: Option<&'static [u8]>,
    /// The new bytes of all texts, one after the other.
    bytes: Vec<u8>,
    /// Which of them belong to which event, sorted.
    places: Vec<NewBytes>,
}

#[derive(Clone, Copy)]
struct NewBytes {
    place: EventPlace,
    start: usize,
    end: usize,
}

impl TextPlan {
    /// The bytes that the text at this place gets. `None` if they stay as they are in the [`Smf`].
    pub fn new_bytes(&self, place: EventPlace) -> Option<&[u8]> {
        let found = self
            .places
            .binary_search_by_key(&place, |new| new.place)
            .ok()?;
        let NewBytes { start, end, .. } = *self.places.get(found)?;
        self.bytes.get(start..end)
    }
}

impl Plan {
    /// Finds the texts that get other bytes, and those that are refused.
    pub(super) fn look_at_texts(&mut self, smf: &Smf, wanted: Texts) -> Result<(), OutOfMemory> {
        let demanded = match wanted {
            Texts::In(encoding) => Some(encoding),
            Texts::ByTheStandard | Texts::AsTheyAre => None,
        };
        let is_plain = |what: &What| match what {
            What::Text(_, bytes) => bytes.is_ascii(),
            What::NewLyric(_) => false,
            _ => true,
        };
        if demanded.is_none()
            && smf
                .tracks
                .iter()
                .all(|track| track.events.iter().all(|event| is_plain(&event.what)))
        {
            return Ok(());
        }
        let mut lyrics = Vec::new();
        // Those behind End of Track are refused as a whole.
        for text in of_file(smf)?.into_iter().filter(|text| !text.raw.after_end) {
            if text.raw.kind == TextKind::Lyric {
                mem::push(&mut lyrics, text)?;
            } else {
                self.look_at_text(&text, wanted)?;
            }
        }
        if stay(&lyrics, demanded)? {
            self.keep_code_sets(&lyrics, wanted)?;
        } else {
            self.set_code_set(&lyrics, demanded)?;
            self.marks_stay(&lyrics)?;
        }
        mem::sort_by_key(&mut self.texts.places, |new| new.place)
    }

    fn refuse_text(&mut self, text: &KnownText<'_>, why: Why) -> Result<(), OutOfMemory> {
        self.refuse(At::Event(place(text)), why)
    }

    /// A text that is no lyric.
    fn look_at_text(&mut self, text: &KnownText<'_>, wanted: Texts) -> Result<(), OutOfMemory> {
        match wanted {
            Texts::ByTheStandard
                if text.raw.kind == TextKind::Copyright && !text.raw.bytes.is_ascii() =>
            {
                self.refuse_text(text, Why::CopyrightNotAscii)
            }
            Texts::ByTheStandard | Texts::AsTheyAre => Ok(()),
            Texts::In(_) if matches!(text.known, Known::Guessed(_)) => {
                self.refuse_text(text, Why::TextGuessed)
            }
            Texts::In(encoding)
                if is_in(text.known, encoding)
                    && !has_utf8_mark(text)
                    && encoding.first_fault(text.raw.bytes).is_none() =>
            {
                Ok(())
            }
            Texts::In(encoding) => self.encode(text, encoding, false),
        }
    }

    /// Every lyric keeps the code set that applies at its place; only the new ones need bytes.
    fn keep_code_sets(
        &mut self,
        lyrics: &[KnownText<'_>],
        wanted: Texts,
    ) -> Result<(), OutOfMemory> {
        for lyric in lyrics {
            if lyric.raw.is_new {
                self.encode(
                    lyric,
                    lyric
                        .declared
                        .and_then(Known::encoding)
                        .unwrap_or(Encoding::Utf8),
                    false,
                )?;
            } else if wanted == Texts::ByTheStandard && matches!(lyric.known, Known::Guessed(_)) {
                self.refuse_text(lyric, Why::LyricUndeclared)?;
            }
        }
        Ok(())
    }

    /// Brings all lyrics into one code set.
    fn set_code_set(
        &mut self,
        lyrics: &[KnownText<'_>],
        demanded: Option<Encoding>,
    ) -> Result<(), OutOfMemory> {
        let mut letters = Letters::new();
        // The encoding of bytes that are no character in it. No other one can hold them.
        let mut bound = None;
        let refused_before = self.refusals.len();
        for lyric in lyrics {
            match (lyric.known, lyric.known.encoding()) {
                (Known::Guessed(_), _) => self.refuse_text(lyric, Why::LyricUndeclared)?,
                (_, None) => self.refuse_text(lyric, Why::LyricCodeSetUndefined)?,
                (_, Some(encoding)) => {
                    // A U+FFFD that the text itself holds is a letter like any other.
                    let has_fault =
                        !lyric.raw.is_new && encoding.first_fault(words(lyric)).is_some();
                    if has_fault {
                        bound = bound.or(Some(encoding));
                        letters.ascii = false;
                    }
                    each_letter(words(lyric), encoding, &mut |letter| {
                        if !has_fault || letter != char::REPLACEMENT_CHARACTER {
                            letters.add(letter);
                        }
                        Ok::<(), OutOfMemory>(())
                    })?;
                }
            }
        }
        if self.refusals.len() > refused_before {
            return Ok(());
        }
        let encoding = demanded
            .or(bound.filter(|bound| letters.fit(*bound)))
            .unwrap_or(letters.best());
        let (refusals, changes, places, bytes, gone) = (
            self.refusals.len(),
            self.changes.len(),
            self.texts.places.len(),
            self.texts.bytes.len(),
            self.gone.len(),
        );
        self.encode_lyrics(lyrics, encoding, letters.ascii, demanded.is_none())?;
        let is_like_mark = self
            .refusals
            .iter()
            .skip(refusals)
            .any(|refusal| refusal.why == Why::LikeCodeSet);
        if is_like_mark && demanded.is_none() {
            // Once more, in the encoding where each lyric has a mark of its own.
            self.refusals.truncate(refusals);
            self.changes.truncate(changes);
            self.texts.places.truncate(places);
            self.texts.bytes.truncate(bytes);
            self.gone.truncate(gone);
            self.encode_lyrics(lyrics, Encoding::Utf16Be, letters.ascii, true)?;
        }
        Ok(())
    }

    /// Refuses the lyrics whose marks would mean something else once the old statements of code sets are gone: such a statement
    /// ends a bracket that is open.
    fn marks_stay(&mut self, lyrics: &[KnownText<'_>]) -> Result<(), OutOfMemory> {
        let is_stated = |lyric: &KnownText<'_>| words(lyric).len() < lyric.raw.bytes.len();
        let has_bracket =
            |lyric: &KnownText<'_>| words(lyric).iter().any(|byte| matches!(byte, b'[' | b'{'));
        if !lyrics.iter().any(is_stated) || !lyrics.iter().any(has_bracket) {
            return Ok(());
        }
        // In steps, so that not all of them stand on the stack at one time.
        let mut before = Vec::new();
        for lyric in lyrics {
            mem::push(&mut before, placed(lyric.raw, lyric.known)?)?;
        }
        let after = unmarked(lyrics)?;
        for spot in said_anew(&before, &after)? {
            let at = At::Event(EventPlace {
                track: spot.track,
                event: spot.event,
            });
            self.refuse(at, Why::LyricMarksChange)?;
        }
        Ok(())
    }

    fn encode_lyrics(
        &mut self,
        lyrics: &[KnownText<'_>],
        encoding: Encoding,
        all_ascii: bool,
        keep_faults: bool,
    ) -> Result<(), OutOfMemory> {
        self.texts.statement = if all_ascii { None } else { statement(encoding) };
        if self.texts.statement.is_none() && !all_ascii && !encoding.is_utf16() {
            self.change(At::Track(0), ChangeKind::CodeSetNotStated(encoding))?;
        }
        let mut is_first = true;
        for lyric in lyrics {
            let stands_first = is_first && lyric.raw.spot.track == 0 && lyric.raw.tick.at == 0;
            is_first = false;
            if !lyric.raw.is_new && only_states_code_set(lyric.raw.bytes) {
                self.old_statement(lyric, encoding, stands_first)?;
                continue;
            }
            let is_marked = !encoding.is_utf16() || by_mark(lyric.raw.bytes) == Some(encoding);
            let is_bare = words(lyric).len() == lyric.raw.bytes.len();
            // Stripping an earlier UTF-8 BOM can leave a later chance-UTF-8 lyric without a declaration, so mark it if needed.
            let needs_utf8_check = encoding == Encoding::Utf8
                && !lyric.raw.bytes.is_ascii()
                && core::str::from_utf8(words(lyric)).is_ok_and(|text| needs_utf8_mark(text, true));
            let has_fault =
                !keep_faults && !lyric.raw.is_new && encoding.first_fault(words(lyric)).is_some();
            if lyric.raw.is_new
                || !is_marked
                || !is_bare
                || has_utf8_mark(lyric)
                || !is_in(lyric.known, encoding)
                || needs_utf8_check
                || has_fault
            {
                self.encode(lyric, encoding, keep_faults)?;
            }
        }
        if self.texts.statement.is_some() {
            self.change(At::Track(0), ChangeKind::CodeSetStated(encoding))?;
        }
        Ok(())
    }

    /// A lyric that only states a code set: the one that stands first is used again, the others are left out.
    fn old_statement(
        &mut self,
        lyric: &KnownText<'_>,
        encoding: Encoding,
        stands_first: bool,
    ) -> Result<(), OutOfMemory> {
        let at = At::Event(place(lyric));
        let Some(statement) = self.texts.statement.filter(|_| stands_first) else {
            mem::push(&mut self.gone, place(lyric))?;
            return self.change(at, ChangeKind::LeftOut(LeftOut::OldCodeSet));
        };
        self.texts.statement = None;
        if lyric.known == Known::Declared(encoding) {
            return Ok(());
        }
        let start = self.texts.bytes.len();
        mem::extend(&mut self.texts.bytes, statement)?;
        self.add_place(lyric, start)?;
        self.change(at, ChangeKind::CodeSetStated(encoding))
    }

    /// The bytes from `start` on belong to this text.
    fn add_place(&mut self, text: &KnownText<'_>, start: usize) -> Result<(), OutOfMemory> {
        mem::push(
            &mut self.texts.places,
            NewBytes {
                place: place(text),
                start,
                end: self.texts.bytes.len(),
            },
        )
    }

    /// Gives a text its bytes in an encoding, its marks as they stand, or refuses it.
    fn encode(
        &mut self,
        text: &KnownText<'_>,
        encoding: Encoding,
        keep_faults: bool,
    ) -> Result<(), OutOfMemory> {
        let start = self.texts.bytes.len();
        // UTF-16 always begins with its byte order mark; UTF-8 reserves room for one in case bare bytes would be misread.
        if encoding.is_utf16() || encoding == Encoding::Utf8 {
            mem::extend(&mut self.texts.bytes, encoding.mark())?;
        }
        let body = self.texts.bytes.len();
        // Bytes that are no character stay as they are in their own code set when no encoding was demanded.
        let stays = keep_faults
            && text.raw.kind == TextKind::Lyric
            && !text.raw.is_new
            && encoding != Encoding::Utf8
            && text.known.encoding() == Some(encoding)
            && encoding.first_fault(words(text)).is_some();
        let encoded = match text.known.encoding() {
            Some(Encoding::Utf8) if text.raw.is_new => {
                // It was a `String`.
                encode_into(
                    &mut self.texts.bytes,
                    core::str::from_utf8(text.raw.bytes).unwrap_or_default(),
                    encoding,
                )
            }
            Some(_) if stays => {
                mem::extend(&mut self.texts.bytes, words(text))?;
                Ok(())
            }
            Some(from) => recode_into(&mut self.texts.bytes, words(text), from, encoding),
            None => Ok(()),
        };
        // One zero at the end is no part of a text, so one that is a part needs another behind it.
        let zero: &[u8] = if encoding.is_utf16() { &[0, 0] } else { &[0] };
        if !stays
            && self
                .texts
                .bytes
                .get(body..)
                .is_some_and(|new| new.ends_with(zero))
        {
            mem::extend(&mut self.texts.bytes, zero)?;
        }
        let is_lyric = text.raw.kind == TextKind::Lyric;
        let payload = self.texts.bytes.get(body..).unwrap_or_default();
        let needs_utf8_bom = encoding == Encoding::Utf8
            && core::str::from_utf8(payload).is_ok_and(|text| needs_utf8_mark(text, is_lyric));
        let from = if encoding.is_utf16() || needs_utf8_bom {
            start
        } else {
            body
        };
        let new = self.texts.bytes.get(from..).unwrap_or_default();
        let why = match encoded {
            Err(EncodeError::Memory) => return Err(OutOfMemory),
            Err(EncodeError::NoLetter { at, letter }) => {
                Some(Why::NoLetter(NoLetter { at, letter }))
            }
            Ok(()) if length(new) > u64::from(LONGEST) => Some(Why::TooLong),
            Ok(())
                if !encoding.is_utf16()
                    && ((!needs_utf8_bom && by_mark(payload).is_some())
                        || (is_lyric && code_set(payload).is_some())) =>
            {
                Some(Why::LikeCodeSet)
            }
            Ok(()) => None,
        };
        if let Some(why) = why {
            self.texts.bytes.truncate(start);
            return self.refuse_text(text, why);
        }
        if new == text.raw.bytes {
            self.texts.bytes.truncate(start);
            return Ok(());
        }
        self.add_place(text, from)?;
        // A new lyric had no bytes that could be changed.
        if text.raw.is_new {
            Ok(())
        } else {
            self.change(At::Event(place(text)), ChangeKind::Encoded(encoding))
        }
    }
}

/// The lyrics as they are if no old statement of a code set comes before them.
fn unmarked(lyrics: &[KnownText<'_>]) -> Result<Vec<PlacedText>, OutOfMemory> {
    let mut all = Vec::new();
    for lyric in lyrics {
        let says = words(lyric);
        let encoding = lyric
            .known
            .encoding()
            .filter(|_| says.len() < lyric.raw.bytes.len());
        let Some(encoding) = encoding else {
            mem::push(&mut all, placed(lyric.raw, lyric.known)?)?;
            continue;
        };
        if !only_states_code_set(lyric.raw.bytes) {
            let says = decode(says, encoding)?;
            let mut lyric = placed(
                RawText {
                    bytes: says.as_bytes(),
                    is_new: true,
                    ..lyric.raw
                },
                Known::Set,
            )?;
            // A second mark is text, and it is written so that it stays that.
            lyric.content.bytes.clear();
            mem::push(&mut all, lyric)?;
        }
    }
    Ok(all)
}

const fn place(text: &KnownText<'_>) -> EventPlace {
    EventPlace {
        track: text.raw.spot.track,
        event: text.raw.spot.event,
    }
}

/// The bytes of a text without the mark of a code set at its start.
fn words<'a>(text: &KnownText<'a>) -> &'a [u8] {
    let bytes = text.raw.bytes;
    if text.raw.kind != TextKind::Lyric || text.raw.is_new {
        return bytes;
    }
    code_set(bytes)
        .and_then(|(_, len)| bytes.get(len..))
        .unwrap_or(bytes)
}

/// Whether a text has a UTF-8 byte order mark, which is stripped if UTF-8 is demanded unless bare bytes would be misread.
fn has_utf8_mark(text: &KnownText<'_>) -> bool {
    !text.raw.is_new && by_mark(text.raw.bytes) == Some(Encoding::Utf8)
}

/// Whether the bytes of a text are right in this encoding.
fn is_in(known: Known, encoding: Encoding) -> bool {
    match known {
        Known::Ascii => !encoding.is_utf16(),
        _ => known.encoding() == Some(encoding),
    }
}

/// Whether each lyric can have the code set that applies at its place, and whether that is the demanded one.
fn stay(lyrics: &[KnownText<'_>], demanded: Option<Encoding>) -> Result<bool, OutOfMemory> {
    for lyric in lyrics {
        let stays = if lyric.raw.is_new {
            match lyric.declared {
                None => {
                    lyric.raw.bytes.is_ascii()
                        && demanded.is_none_or(|demanded| !demanded.is_utf16())
                }
                Some(Known::Declared(encoding))
                    if demanded.is_none_or(|demanded| demanded == encoding) =>
                {
                    fits(lyric, encoding)?
                }
                Some(_) => false,
            }
        } else {
            let is_right = |demanded: Encoding| {
                !matches!(lyric.known, Known::Guessed(_))
                    && is_in(lyric.known, demanded)
                    && !has_utf8_mark(lyric)
                    && (!demanded.is_utf16() || by_mark(lyric.raw.bytes) == Some(demanded))
                    && demanded.first_fault(words(lyric)).is_none()
            };
            demanded.is_none_or(is_right)
        };
        if !stays {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether an encoding has all letters of a new lyric, and it would not look like a byte order mark.
fn fits(lyric: &KnownText<'_>, encoding: Encoding) -> Result<bool, OutOfMemory> {
    match encode(
        core::str::from_utf8(lyric.raw.bytes).unwrap_or_default(),
        encoding,
    ) {
        Ok(bytes) => Ok(encoding.is_utf16() || by_mark(&bytes).is_none()),
        Err(EncodeError::NoLetter { .. }) => Ok(false),
        Err(EncodeError::Memory) => Err(OutOfMemory),
    }
}

/// The lyrics of two files whose bytes look like ASCII but are something else, since UTF-16 or an undefined code set applies at
/// their place and they have no mark of their own. Only filled if one of the files has new lyrics; in all other files the bytes
/// are compared.
pub(super) struct HiddenLyrics([Vec<EventPlace>; 2]);

impl HiddenLyrics {
    pub fn new(one: &Smf, two: &Smf) -> Result<Self, OutOfMemory> {
        let is_new = |event: &Event| matches!(event.what, What::NewLyric(_));
        let has_new = |smf: &Smf| {
            smf.tracks
                .iter()
                .any(|track| track.events.iter().chain(&track.after_end).any(is_new))
        };
        if has_new(one) || has_new(two) {
            Ok(Self([hidden_in(one)?, hidden_in(two)?]))
        } else {
            Ok(Self([Vec::new(), Vec::new()]))
        }
    }

    /// Whether the bytes at this place in one file say something else than the characters in the other. Events after End of Track
    /// count on from the last one before it.
    pub fn differ(&self, place: EventPlace, one: &What, two: &What) -> bool {
        let Self([in_one, in_two]) = self;
        match (one, two) {
            (What::Text(..), What::NewLyric(_)) => in_one.binary_search(&place).is_ok(),
            (What::NewLyric(_), What::Text(..)) => in_two.binary_search(&place).is_ok(),
            _ => false,
        }
    }
}

fn hidden_in(smf: &Smf) -> Result<Vec<EventPlace>, OutOfMemory> {
    let mut places = Vec::new();
    for text in of_file(smf)? {
        let is_hidden = match text.known {
            Known::Declared(encoding) => encoding.is_utf16() && by_mark(text.raw.bytes).is_none(),
            known => known == Known::UndefinedCodeSet,
        };
        if is_hidden {
            mem::push(&mut places, place(&text))?;
        }
    }
    mem::sort_by_key(&mut places, |place| *place)?;
    Ok(places)
}

/// Makes an edit so that no lyric says something else after it.
///
/// A code set that a lyric states applies to all lyrics after it, in other tracks too; if none is stated, the likeliest one is
/// worked out from all texts of the file. So an edit that joins, cuts or moves can give bytes another meaning.
///
/// `make` makes the edit from `source`. If the lyrics of `before` (one file after the other) are read after the edit as they were
/// before, the bytes stay. Otherwise the edit is made again from a copy of `source` in which all lyrics are characters, and the
/// old statements of code sets are removed. `is_meant` says for a tick whether the edit takes it over. All this is needed only if
/// one of the files [has lyrics beyond ASCII](hangs_on_code_set).
pub(super) fn keep_lyrics(
    before: &[&Smf],
    source: &Smf,
    is_meant: impl Fn(u64) -> bool,
    make: impl Fn(&Smf) -> Result<(Smf, Vec<Change>), EditError>,
) -> Result<(Smf, Vec<Change>), EditError> {
    // In steps, so that not all of them stand on the stack at one time.
    match with_same_bytes(before, source, &is_meant, &make)? {
        Some(made) => Ok(made),
        None => with_characters(before, source, is_meant, make),
    }
}

/// The edit with the bytes of the lyrics as they are. `None` if a lyric says something else after it.
fn with_same_bytes(
    before: &[&Smf],
    source: &Smf,
    is_meant: impl Fn(u64) -> bool,
    make: impl Fn(&Smf) -> Result<(Smf, Vec<Change>), EditError>,
) -> Result<Option<(Smf, Vec<Change>)>, EditError> {
    let made = make(source)?;
    Ok(says_the_same(before, &made.0, is_meant)?.then_some(made))
}

/// The edit of a copy in which all lyrics are characters.
fn with_characters(
    before: &[&Smf],
    source: &Smf,
    is_meant: impl Fn(u64) -> bool,
    make: impl Fn(&Smf) -> Result<(Smf, Vec<Change>), EditError>,
) -> Result<(Smf, Vec<Change>), EditError> {
    let (mut freed, mut all) = (Smf::empty(source.format, source.division), Vec::new());
    into_characters(before, source, &mut freed, &mut all, is_meant)?;
    let mut made = make(&freed)?;
    // Before memory is taken for looking at the lyrics.
    drop(freed);
    let (smf, changes) = &mut made;
    without_statements(before, source, smf, changes, all)?;
    Ok(made)
}

/// Whether all lyrics are read in `made` as they were in the files before.
fn says_the_same(
    before: &[&Smf],
    made: &Smf,
    is_meant: impl Fn(u64) -> bool,
) -> Result<bool, OutOfMemory> {
    let (mut old, mut new) = (Vec::new(), Vec::new());
    for smf in before {
        add_lyrics(smf, &is_meant, &mut old)?;
    }
    add_lyrics(made, |_| true, &mut new)?;
    Ok(are_read_alike(&old, &new))
}

/// Takes the old statements of code sets out of the edit that was made from a copy with lyrics as characters. `all` lists what
/// was done to the copy; it is added to the changes.
fn without_statements(
    before: &[&Smf],
    source: &Smf,
    made: &mut Smf,
    changes: &mut Vec<Change>,
    mut all: Vec<Change>,
) -> Result<(), EditError> {
    for track in &mut made.tracks {
        track.events.retain(|event| !is_old_statement(&event.what));
    }
    for other in before
        .iter()
        .filter(|other| !core::ptr::eq(**other, source))
    {
        others_stay(other, made)?;
    }
    let gone = all.len();
    for change in core::mem::take(changes) {
        // What the edit did to a statement is no matter, since that is gone.
        let known = all
            .get(..gone)
            .unwrap_or_default()
            .binary_search_by_key(&change.at, |change| change.at)
            .ok();
        let is_gone = known
            .and_then(|at| all.get(at))
            .is_some_and(|change| change.kind == ChangeKind::LeftOut(LeftOut::OldCodeSet));
        if !is_gone {
            mem::push(&mut all, change)?;
        }
    }
    mem::sort_by_key(&mut all, |change| change.at)?;
    *changes = all;
    Ok(())
}

/// The lyrics that say something else in `freed`, a copy of `source` with lyrics as characters, once the old statements are gone:
/// the `{` of a statement ends a bracket that is open.
fn said_anew_in(
    freed: &Smf,
    source: &Smf,
    is_meant: impl Fn(u64) -> bool,
) -> Result<Vec<EventPlace>, OutOfMemory> {
    let mut places = Vec::new();
    if !source
        .tracks
        .iter()
        .any(|track| has_brackets(&track.events))
    {
        return Ok(places);
    }
    let (mut before, mut after) = (placed_lyrics(source)?, placed_lyrics(freed)?);
    before.retain(|lyric| is_meant(lyric.tick.at));
    after.retain(|lyric| {
        is_meant(lyric.tick.at) && code_set(lyric.content.text.as_bytes()).is_none()
    });
    for spot in said_anew(&before, &after)? {
        mem::push(
            &mut places,
            EventPlace {
                track: spot.track,
                event: spot.event,
            },
        )?;
    }
    Ok(places)
}

/// Refuses the edit if the lyrics of the other file, which was not turned into characters, are no longer read as before. They are
/// the only ones in `made` that have bytes.
fn others_stay(other: &Smf, made: &Smf) -> Result<(), EditError> {
    let (mut old, mut new) = (Vec::new(), Vec::new());
    add_lyrics(other, |_| true, &mut old)?;
    add_lyrics(made, |_| true, &mut new)?;
    for lyrics in [&mut old, &mut new] {
        lyrics.retain(|text| !text.raw.is_new);
    }
    if are_read_alike(&old, &new) {
        return Ok(());
    }
    let mut places = Vec::new();
    for text in old
        .iter()
        .filter(|text| matches!(text.known, Known::Guessed(_) | Known::ByStandard))
    {
        mem::push(&mut places, At::Event(place(text)))?;
    }
    mem::sort_by_key(&mut places, |at| *at)?;
    Err(EditError::LyricsWouldChange(places))
}

/// Whether the file has lyrics that depend on a code set, or that state one: bytes beyond ASCII, or a mark of RP-026.
pub(super) fn hangs_on_code_set(smf: &Smf) -> bool {
    let hangs = |event: &Event| match &event.what {
        What::Text(TextKind::Lyric, bytes) => !bytes.is_ascii() || code_set(bytes).is_some(),
        _ => false,
    };
    smf.tracks
        .iter()
        .any(|track| track.events.iter().chain(&track.after_end).any(hangs))
}

/// Adds the lyrics that say more than a code set, in the order in which code sets apply, without those after End of Track.
fn add_lyrics<'a>(
    smf: &'a Smf,
    is_meant: impl Fn(u64) -> bool,
    lyrics: &mut Vec<KnownText<'a>>,
) -> Result<(), OutOfMemory> {
    for text in of_file(smf)? {
        let is_statement = !text.raw.is_new && only_states_code_set(text.raw.bytes);
        if text.raw.kind == TextKind::Lyric
            && !is_statement
            && !text.raw.after_end
            && is_meant(text.raw.tick.at)
        {
            mem::push(lyrics, text)?;
        }
    }
    Ok(())
}

/// Whether the lyrics have the same meaning: each of them, in the same order; or all of them, because one code set applies to
/// them before and after, stated or not.
fn are_read_alike(old: &[KnownText<'_>], new: &[KnownText<'_>]) -> bool {
    let is_same = |(old, new): (&KnownText<'_>, &KnownText<'_>)| {
        let is_still_known = old.known == new.known
            || old.known == Known::ByStandard
                && new.known == Known::Declared(Encoding::Windows1252)
            || is_plain(old) && is_plain(new);
        old.raw.bytes == new.raw.bytes && old.raw.is_new == new.raw.is_new && is_still_known
    };
    if old.len() == new.len() && old.iter().zip(new).all(is_same) {
        return true;
    }
    let mut common = None;
    let (mut has_plain, mut has_utf8) = (false, false);
    for text in old.iter().chain(new).filter(|text| !text.raw.is_new) {
        match text.known {
            _ if is_plain(text) => has_plain = true,
            Known::Utf8 => has_utf8 = true,
            known if known.encoding().is_some() && common.is_none_or(|common| common == known) => {
                common = Some(known)
            }
            _ => return false,
        }
    }
    match common {
        Some(Known::Declared(encoding)) => !has_utf8 && !(has_plain && encoding.is_utf16()),
        _ => true,
    }
}

/// Whether the bytes are ASCII and mean ASCII, not UTF-16.
fn is_plain(text: &KnownText<'_>) -> bool {
    !text.raw.is_new
        && text.raw.bytes.is_ascii()
        && text
            .known
            .encoding()
            .is_some_and(|encoding| !encoding.is_utf16())
}

/// Makes `freed` a copy of `source` in which the lyrics are characters, and lists these in `all`. A lyric that only states a code
/// set stays, so that all places are the same; it becomes a new lyric of a form that nobody else can set: [`is_old_statement`].
/// Refused if a lyric would then say something else.
fn into_characters(
    before: &[&Smf],
    source: &Smf,
    freed: &mut Smf,
    all: &mut Vec<Change>,
    is_meant: impl Fn(u64) -> bool,
) -> Result<(), EditError> {
    *freed = source.try_clone()?;
    as_characters(source, freed, all, &is_meant)?;
    let parted = said_anew_in(freed, source, is_meant)?;
    if parted.is_empty() {
        return Ok(());
    }
    let is_first = before
        .first()
        .is_some_and(|first| core::ptr::eq(*first, source));
    Err(if is_first {
        EditError::LyricsParted(parted)
    } else {
        EditError::NextLyricsParted(parted)
    })
}

/// [`into_characters`] without checking what the lyrics then say.
fn as_characters(
    smf: &Smf,
    copy: &mut Smf,
    changes: &mut Vec<Change>,
    is_meant: impl Fn(u64) -> bool,
) -> Result<(), EditError> {
    let (mut unknown, mut wrong) = (Vec::new(), Vec::new());
    for text in of_file(smf)? {
        if text.raw.kind != TextKind::Lyric
            || text.raw.is_new
            || text.raw.after_end
            || !is_meant(text.raw.tick.at)
        {
            continue;
        }
        let place = place(&text);
        let at = At::Event(place);
        let encoding = text
            .known
            .encoding()
            .filter(|_| !matches!(text.known, Known::Guessed(_)));
        let (says, kind) = if only_states_code_set(text.raw.bytes) {
            (
                decode(text.raw.bytes, Encoding::Windows1252)?,
                ChangeKind::LeftOut(LeftOut::OldCodeSet),
            )
        } else if let Some(encoding) = encoding {
            let says = decode(words(&text), encoding)?;
            if encoding.first_fault(words(&text)).is_some() || code_set(says.as_bytes()).is_some() {
                mem::push(&mut wrong, at)?;
                continue;
            }
            (says, ChangeKind::KeptAsCharacters(encoding))
        } else {
            mem::push(&mut unknown, at)?;
            continue;
        };
        mem::push(changes, Change { at, kind })?;
        if let Some(event) = copy
            .tracks
            .get_mut(place.track)
            .and_then(|track| track.events.get_mut(place.event))
        {
            event.what = What::NewLyric(says);
        }
    }
    if !unknown.is_empty() {
        mem::sort_by_key(&mut unknown, |at| *at)?;
        return Err(EditError::CodeSetUnknown(unknown));
    }
    if !wrong.is_empty() {
        mem::sort_by_key(&mut wrong, |at| *at)?;
        return Err(EditError::NotInEncoding(wrong));
    }
    Ok(mem::sort_by_key(changes, |change| change.at)?)
}

/// Whether this is a statement kept by [`into_characters`]. No other new lyric can begin with the mark of a code set: building and
/// writing refuse it.
fn is_old_statement(what: &What) -> bool {
    matches!(what, What::NewLyric(text) if code_set(text.as_bytes()).is_some())
}

impl Smf {
    /// States the encoding of all texts for which the file does not show it: they are neither ASCII nor UTF-8, and no mark states
    /// their encoding. [`Music::texts`](crate::music::Music::texts) gives them as [`Known::Guessed`] or [`Known::ByStandard`].
    ///
    /// Use this if you know the encoding, or if the texts look right in the one that was guessed. [`Smf::write`] and some edits
    /// refuse guessed lyrics until you do.
    ///
    /// The texts are then stored in a form that is certain: lyrics as characters ([`What::NewLyric`]), for which [`Smf::write`]
    /// chooses an encoding, and other texts as UTF-8 (with a UTF-8 byte order mark if bare bytes could be mistaken for a Windows
    /// encoding). Each is in the list as [`ChangeKind::EncodingConfirmed`].
    ///
    /// If a text contains bytes that are no character in this encoding (or a decoded lyric would begin like a code-set statement),
    /// nothing is changed: [`EditError::NotInEncoding`] names all such texts.
    #[must_use = "the list says what was changed"]
    pub fn confirm_encoding(&mut self, encoding: Encoding) -> Result<Vec<Change>, EditError> {
        let mut new = Vec::new();
        let mut wrong = Vec::new();
        for text in of_file(self)? {
            if !matches!(text.known, Known::Guessed(_) | Known::ByStandard) {
                continue;
            }
            let place = place(&text);
            let before = self
                .tracks
                .get(place.track)
                .map_or(0, |track| track.events.len());
            let at = match place.event.checked_sub(before) {
                Some(event) => At::AfterEnd(EventPlace { event, ..place }),
                None => At::Event(place),
            };
            let says = decode(text.raw.bytes, encoding)?;
            let is_lyric = text.raw.kind == TextKind::Lyric;
            if encoding.first_fault(text.raw.bytes).is_some()
                || (is_lyric && code_set(says.as_bytes()).is_some())
            {
                mem::push(&mut wrong, at)?;
                continue;
            }
            let what = if is_lyric {
                What::NewLyric(says)
            } else {
                What::Text(text.raw.kind, in_utf8(&says)?)
            };
            mem::push(&mut new, (at, what))?;
        }
        if !wrong.is_empty() {
            mem::sort_by_key(&mut wrong, |at| *at)?;
            return Err(EditError::NotInEncoding(wrong));
        }
        let mut changes = Vec::new();
        mem::reserve_exact(&mut changes, new.len())?;
        for (at, _) in &new {
            mem::push(
                &mut changes,
                Change {
                    at: *at,
                    kind: ChangeKind::EncodingConfirmed(encoding),
                },
            )?;
        }
        mem::sort_by_key(&mut changes, |change| change.at)?;
        // Nothing can fail from here on.
        for (at, what) in new {
            let event = match at {
                At::Event(place) => self
                    .tracks
                    .get_mut(place.track)
                    .and_then(|track| track.events.get_mut(place.event)),
                At::AfterEnd(place) => self
                    .tracks
                    .get_mut(place.track)
                    .and_then(|track| track.after_end.get_mut(place.event)),
                _ => None,
            };
            if let Some(event) = event {
                event.what = what;
            }
        }
        Ok(changes)
    }
}

// The rules for tests are not those for `src/`, so it stands with the others.
#[cfg(test)]
#[path = "../../tests/unit/lyrics.rs"]
mod tests;
