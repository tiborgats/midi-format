//! The texts of a file: names, copyright, markers, lyrics and others.

use alloc::vec::Vec;
use core::{fmt, time::Duration};

use super::{Events, Music, Spot, TimedEvent, print::Seconds};
use crate::{
    mem::{self, Limit, OutOfMemory},
    numbered::Numbering,
    report::Level,
    smf::{Event, Format, Smf, TextKind, Tick, Track, What},
    text::{Encoding, Heard, Known, LyricPart, LyricPiece, LyricPieces, MarkFault, Text, judged, only_states_code_set, pieces_behind},
    value::Channel,
};

/// A text of the file, as bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RawText<'a> {
    /// What it is, for example a name, a lyric or a marker.
    pub kind: TextKind,
    /// Its bytes.
    pub bytes: &'a [u8],
    /// Whether it is a lyric that is held as characters ([`What::NewLyric`]) and gets its bytes only when the file is written.
    /// `bytes` is then UTF-8, whatever encoding the other lyrics have.
    pub is_new: bool,
    /// When it comes.
    pub tick: Tick,
    /// The place of its event in the file.
    pub spot: Spot,
    /// The port of its track. `None` if the track names none.
    pub port: Option<u8>,
    /// The channel that a channel prefix before it names. `None` without one.
    pub channel: Option<Channel>,
    /// How far the event can be trusted.
    pub level: Level,
    /// Whether it comes after End of Track.
    pub after_end: bool,
}

/// A text of the file, as characters.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlacedText {
    /// What it is, for example a name, a lyric or a marker.
    pub kind: TextKind,
    /// Its characters, its bytes, and how its encoding was found.
    pub content: Text,
    /// When it comes.
    pub tick: Tick,
    /// The place of its event in the file.
    pub spot: Spot,
    /// The port of its track. `None` if the track names none.
    pub port: Option<u8>,
    /// The channel that a channel prefix before it names. `None` without one.
    pub channel: Option<Channel>,
    /// How far the event can be trusted. Whether its characters are right is another question: see [`Text::known`].
    pub level: Level,
    /// Whether it comes after End of Track.
    pub after_end: bool,
}

impl PlacedText {
    /// Whether it is a lyric that says nothing but its code set.
    fn is_statement(&self) -> bool {
        self.kind == TextKind::Lyric && self.content.known != Known::Set && only_states_code_set(&self.content.bytes)
    }
}

/// The part of the lyrics that is in one event, with its time.
#[derive(PartialEq, Eq)]
#[non_exhaustive]
pub struct PlacedLyric {
    /// The words, line ends and so on. Empty if the syllable before is held (RP-017), or if the encoding is one that nobody knows:
    /// see [`Self::known`].
    pub pieces: Vec<LyricPiece>,
    /// The marks in it that are wrong, such as a bracket that is not closed.
    pub faults: Vec<MarkFault>,
    /// How its encoding was found.
    pub known: Known,
    /// When it comes.
    pub tick: Tick,
    /// Its time from the start of the piece. `None` as for [`TimedEvent::time`].
    pub time: Option<Duration>,
    /// The place of its event in the file.
    pub spot: Spot,
    /// The port of its track. `None` if the track names none.
    pub port: Option<u8>,
    /// The channel that a channel prefix before it names. `None` without one.
    pub channel: Option<Channel>,
    /// How far the event can be trusted.
    pub level: Level,
    /// Whether it comes after End of Track.
    pub after_end: bool,
}

impl fmt::Debug for PlacedLyric {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { pieces, faults, known, tick, time, spot, port, channel, level, after_end } = self;
        let end = if *after_end { ", after End of Track" } else { "" };
        write!(f, "PlacedLyric({spot:?}, {tick:?}, {}{end}, port: {port:?}, channel: {channel:?}, {level:?}, ", Seconds(*time))?;
        write!(f, "{known:?}, {pieces:?}, faults: {faults:?})")
    }
}

/// A text, and how its encoding was found.
#[derive(Clone, Copy)]
pub(crate) struct KnownText<'a> {
    pub raw: RawText<'a>,
    pub known: Known,
    /// The encoding that lyrics have stated up to this place. `None` if none has.
    pub declared: Option<Known>,
}

fn raw_text(timed: TimedEvent<'_>) -> Option<RawText<'_>> {
    let (kind, bytes, is_new) = match &timed.event.what {
        What::Text(kind, bytes) => (*kind, bytes.as_slice(), false),
        What::NewLyric(text) => (TextKind::Lyric, text.as_bytes(), true),
        _ => return None,
    };
    Some(RawText {
        kind,
        bytes,
        is_new,
        tick: timed.tick,
        spot: timed.spot,
        port: timed.port,
        channel: timed.prefix,
        level: timed.event.level(),
        after_end: timed.after_end,
    })
}

/// A text as its characters.
pub(crate) fn placed(raw: RawText<'_>, known: Known) -> Result<PlacedText, OutOfMemory> {
    Ok(PlacedText {
        kind: raw.kind,
        content: Text::read(mem::copy(raw.bytes)?, known)?,
        tick: raw.tick,
        spot: raw.spot,
        port: raw.port,
        channel: raw.channel,
        level: raw.level,
        after_end: raw.after_end,
    })
}

/// Takes note of what an event says about the encodings, if it is a text.
pub(super) fn hear(timed: TimedEvent<'_>, heard: &mut Heard) {
    if let Some(text) = raw_text(timed).filter(|text| !text.is_new) {
        heard.hear(text.kind, text.bytes);
    }
}

/// The texts among the events. `heard` is at their start and knows the unclear texts of the whole file.
fn known_texts<'a>(events: Events<'a>, heard: &mut Heard, prefer: Option<Encoding>) -> impl Iterator<Item = KnownText<'a>> {
    let best = heard.best(prefer);
    events.filter_map(raw_text).map(move |raw| {
        let known = if raw.is_new {
            Known::Set
        } else {
            heard.follow(raw.kind, raw.bytes).unwrap_or(judged(raw.kind, best))
        };
        KnownText { raw, known, declared: heard.declared() }
    })
}

/// The tracks that are played together: all of them, or in format 2 the one with this number.
fn together(smf: &Smf, number: usize) -> Option<&[Track]> {
    match smf.format {
        Format::Patterns => smf.tracks.get(number).map(core::slice::from_ref),
        _ if number == 0 => Some(&smf.tracks),
        _ => None,
    }
}

/// All texts of a file in the order in which a stated encoding applies: that of the events, in format 2 track by track.
pub(crate) fn of_file(smf: &Smf) -> Result<Vec<KnownText<'_>>, OutOfMemory> {
    let mut heard = Heard::new();
    let mut texts = Vec::new();
    let mut number = 0_usize;
    // Ends: `number` goes up, and there are as many as tracks, or one.
    while let Some(tracks) = together(smf, number) {
        for raw in Events::new(tracks, number, &Limit::new(None))?.filter_map(raw_text) {
            // `None` until all unclear texts were heard.
            let known = if raw.is_new { Some(Known::Set) } else { heard.hear(raw.kind, raw.bytes) };
            mem::push(&mut texts, (raw, known, heard.declared()))?;
        }
        // At most the number of tracks.
        number = number.saturating_add(1);
    }
    let best = heard.best(None);
    let mut all = Vec::new();
    mem::reserve_exact(&mut all, texts.len())?;
    for (raw, known, declared) in texts {
        mem::push(&mut all, KnownText { raw, known: known.unwrap_or(judged(raw.kind, best)), declared })?;
    }
    Ok(all)
}

/// How the first text of a karaoke file begins.
const KARAOKE: &str = "@KMIDI KARAOKE FILE";

impl<'a> Music<'a> {
    /// All texts as bytes, in the order of [`Self::events`].
    pub fn raw_texts(&self) -> Result<impl Iterator<Item = RawText<'a>> + use<'a>, OutOfMemory> {
        Ok(self.plain_events()?.filter_map(raw_text))
    }

    /// All texts as characters, in the order of [`Self::events`].
    ///
    /// A lyric can state its encoding. This then applies to all lyrics after it, in format 2 also to those of later tracks. All
    /// texts of the file whose encoding cannot be told are judged together, and get the one that fits them best. If several fit
    /// equally well, `prefer` decides: give the encoding that you expect, or `None`. See [`text`](crate::text) for how the encoding is
    /// found, and how you can correct it.
    pub fn texts(&self, prefer: Option<Encoding>) -> Result<Vec<PlacedText>, OutOfMemory> {
        let mut texts = Vec::new();
        let mut heard = self.heard;
        for KnownText { raw, known, .. } in known_texts(self.plain_events()?, &mut heard, prefer) {
            mem::push(&mut texts, placed(raw, known)?)?;
        }
        Ok(texts)
    }

    /// The lyrics in the order of [`Self::events`], divided into words, line ends and so on: see [`LyricPart`]. `prefer` is as in
    /// [`Self::texts`].
    ///
    /// Lyrics are the events `FF 05`. If none of them says more than its encoding, and the first text event (`FF 01`) begins with
    /// `@KMIDI KARAOKE FILE`, the text events are taken instead. In these, `/` begins a line and `\` a paragraph; those that begin
    /// with `@` describe the file and are left out.
    ///
    /// Also left out are lyrics that only state an encoding. The small letters above a word ([`LyricPart::Ruby`]) and facts about
    /// the song ([`LyricPart::Song`]) can be spread over several lyrics of a track: [`LyricPiece`] says so.
    ///
    /// ```
    /// use midi_format::{
    ///     read::{ReadOptions, read},
    ///     text::LyricPart,
    /// };
    ///
    /// fn main() -> Result<(), Box<dyn std::error::Error>> {
    ///     let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x17\0\xFF\x05\x03Hel\x60\xFF\x05\x03lo \0\xFF\x05\x01\r\0\xFF\x2F\0";
    ///
    ///     let smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("this is a clip")?;
    ///     for music in smf.music()? {
    ///         // `None`: the character encoding is guessed. An encoding given here decides where several fit equally well.
    ///         for lyric in music.lyrics(None)? {
    ///             for piece in &lyric.pieces {
    ///                 match &piece.part {
    ///                     LyricPart::Text(words) => println!("{:?}: {words}", lyric.time),
    ///                     LyricPart::LineEnd => println!("{:?}: the line ends", lyric.time),
    ///                     other => println!("{:?}: {other}", lyric.time),
    ///                 }
    ///             }
    ///         }
    ///     }
    ///     Ok(())
    /// }
    /// ```
    pub fn lyrics(&self, prefer: Option<Encoding>) -> Result<Vec<PlacedLyric>, OutOfMemory> {
        // In steps, so that not all of them stand on the stack at one time.
        let mut said = Vec::new();
        let (mut texts, is_karaoke) = self.sung(prefer)?;
        if is_karaoke {
            texts = self.karaoke_lines(prefer)?;
            for text in &texts {
                mem::push(&mut said, Some(karaoke(&text.content.text)?))?;
            }
        } else {
            resolve(&texts, &mut said)?;
        }
        self.in_pieces(texts, said)
    }

    /// The lyric events, and whether the text events are to be taken in their place.
    fn sung(&self, prefer: Option<Encoding>) -> Result<(Vec<PlacedText>, bool), OutOfMemory> {
        let mut heard = self.heard;
        let mut texts = Vec::new();
        let mut first = None;
        for KnownText { raw, known, .. } in known_texts(self.plain_events()?, &mut heard, prefer) {
            match raw.kind {
                TextKind::Lyric => mem::push(&mut texts, placed(raw, known)?)?,
                TextKind::Text if first.is_none() => first = Some(placed(raw, known)?),
                _ => {}
            }
        }
        let says_nothing = texts.iter().all(PlacedText::is_statement);
        Ok((texts, says_nothing && first.is_some_and(|first| first.content.text.starts_with(KARAOKE))))
    }

    /// The text events of a karaoke file, without those that describe it.
    fn karaoke_lines(&self, prefer: Option<Encoding>) -> Result<Vec<PlacedText>, OutOfMemory> {
        let mut heard = self.heard;
        let mut texts = Vec::new();
        for KnownText { raw, known, .. } in known_texts(self.plain_events()?, &mut heard, prefer) {
            if raw.kind == TextKind::Text {
                let text = placed(raw, known)?;
                if !text.content.text.starts_with('@') {
                    mem::push(&mut texts, text)?;
                }
            }
        }
        Ok(texts)
    }

    /// Puts together the events and what each of them says.
    fn in_pieces(&self, texts: Vec<PlacedText>, said: Vec<Option<LyricPieces>>) -> Result<Vec<PlacedLyric>, OutOfMemory> {
        let mut lyrics = Vec::new();
        for (text, said) in texts.into_iter().zip(said) {
            if text.is_statement() {
                continue;
            }
            let LyricPieces { pieces, faults } = said.unwrap_or_default();
            let lyric = PlacedLyric {
                pieces,
                faults,
                known: text.content.known,
                tick: text.tick,
                time: self.tempo.time_at(text.tick.at),
                spot: text.spot,
                port: text.port,
                channel: text.channel,
                level: text.level,
                after_end: text.after_end,
            };
            mem::push(&mut lyrics, lyric)?;
        }
        Ok(lyrics)
    }
}

/// Whether a lyric among these events has a bracket. Only marks with brackets can be spread over several lyrics.
pub(crate) fn has_brackets(events: &[Event]) -> bool {
    let is_bracket = |byte: &u8| matches!(byte, b'[' | b'{');
    events.iter().any(|event| match &event.what {
        What::Text(TextKind::Lyric, bytes) => bytes.iter().any(is_bracket),
        What::NewLyric(text) => text.as_bytes().iter().any(is_bracket),
        _ => false,
    })
}

/// The lyrics of a file as characters, in the order of the events, without those after End of Track.
pub(crate) fn placed_lyrics(smf: &Smf) -> Result<Vec<PlacedText>, OutOfMemory> {
    let mut lyrics = all_lyrics(smf)?;
    lyrics.retain(|lyric| !lyric.after_end);
    Ok(lyrics)
}

/// The same with those after End of Track.
pub(crate) fn all_lyrics(smf: &Smf) -> Result<Vec<PlacedText>, OutOfMemory> {
    let mut lyrics = Vec::new();
    for KnownText { raw, known, .. } in of_file(smf)? {
        if raw.kind == TextKind::Lyric {
            mem::push(&mut lyrics, placed(raw, known)?)?;
        }
    }
    Ok(lyrics)
}

/// The lyrics whose meaning would change if each were moved to the place that `to` gives for its number; `None` leaves it out.
pub(crate) fn parted(lyrics: Vec<PlacedText>, to: impl Fn(usize, &PlacedText) -> Option<Spot>) -> Result<Vec<Spot>, OutOfMemory> {
    let mut before = Vec::new();
    resolve(&lyrics, &mut before)?;
    let (mut spots, mut moved, mut after) = (Vec::new(), Vec::new(), Vec::new());
    for ((number, mut lyric), said) in lyrics.into_iter().numbered().zip(before) {
        if let Some(spot) = to(number, &lyric) {
            mem::push(&mut spots, (lyric.spot, said))?;
            lyric.spot = spot;
            mem::push(&mut moved, lyric)?;
        }
    }
    resolve(&moved, &mut after)?;
    unlike(spots, after)
}

/// The places of those that mean something else after than before. A function of its own, so that it takes nothing of the stack
/// while the marks are resolved.
fn unlike(before: Vec<(Spot, Option<LyricPieces>)>, after: Vec<Option<LyricPieces>>) -> Result<Vec<Spot>, OutOfMemory> {
    let pieces = |said: Option<LyricPieces>| said.unwrap_or_default().pieces;
    let mut unlike = Vec::new();
    for ((spot, before), after) in before.into_iter().zip(after) {
        if pieces(before) != pieces(after) {
            mem::push(&mut unlike, spot)?;
        }
    }
    mem::sort_by_key(&mut unlike, |spot| *spot)?;
    Ok(unlike)
}

/// The lyrics in `after` that mean something else than in `before`, which holds each of them too, with its place and in the same
/// order.
pub(crate) fn said_anew(before: &[PlacedText], after: &[PlacedText]) -> Result<Vec<Spot>, OutOfMemory> {
    let (mut old, mut new, mut anew) = (Vec::new(), Vec::new(), Vec::new());
    resolve(before, &mut old)?;
    resolve(after, &mut new)?;
    let mut old = before.iter().zip(old);
    for (lyric, new) in after.iter().zip(new) {
        let old = old.find(|(old, _)| old.spot == lyric.spot).and_then(|(_, old)| old);
        if old.unwrap_or_default().pieces != new.unwrap_or_default().pieces {
            mem::push(&mut anew, lyric.spot)?;
        }
    }
    mem::sort_by_key(&mut anew, |spot| *spot)?;
    Ok(anew)
}

/// Resolves the marks of all lyrics, track by track. Gives one entry for each.
fn resolve(texts: &[PlacedText], said: &mut Vec<Option<LyricPieces>>) -> Result<(), OutOfMemory> {
    let mut order = Vec::new();
    for text in texts {
        mem::push(&mut order, (text.spot, said.len()))?;
        mem::push(said, None)?;
    }
    mem::sort_by_key(&mut order, |(spot, _)| *spot)?;
    let mut rest = order.as_slice();
    // Ends: `first` itself is on its own track, so each round takes at least that one.
    while let Some((first, _)) = rest.first() {
        // At least the first one, so this goes forward.
        let count = rest.partition_point(|(spot, _)| spot.track == first.track);
        let (here, behind) = rest.split_at_checked(count).unwrap_or((rest, &[]));
        rest = behind;
        let mut row = Vec::new();
        mem::reserve_exact(&mut row, here.len())?;
        for (_, place) in here {
            mem::push(&mut row, texts.get(*place).map_or(("", 0), |text| text.content.in_row()))?;
        }
        for ((_, place), mut found) in here.iter().zip(pieces_behind(&row)?) {
            if let Some(fault) = texts.get(*place).and_then(|text| text.content.fault()) {
                mem::push(&mut found.faults, fault)?;
            }
            if let Some(slot) = said.get_mut(*place) {
                *slot = Some(found);
            }
        }
    }
    Ok(())
}

/// A syllable of a karaoke file.
fn karaoke(text: &str) -> Result<LyricPieces, OutOfMemory> {
    let mut found = LyricPieces::default();
    let mut push = |part| mem::push(&mut found.pieces, LyricPiece { part, from_before: false, goes_on: false });
    let words = if let Some(words) = text.strip_prefix('/') {
        push(LyricPart::LineEnd)?;
        words
    } else if let Some(words) = text.strip_prefix('\\') {
        push(LyricPart::ParagraphEnd)?;
        words
    } else {
        text
    };
    if !words.is_empty() {
        push(LyricPart::Text(mem::text(words)?))?;
    }
    Ok(found)
}
