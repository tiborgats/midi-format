//! What a lyric says: its lines when it comes from a clip, and its rubies when it goes to one.

use alloc::{string::String, vec::Vec};

use crate::{
    mem::{self, OutOfMemory},
    music::PlacedLyric,
    text::{LyricPart, LyricPiece},
};

/// What the text of a lyric says: `0D` ends a line, `0A` a paragraph, whether after `0D` or alone.
pub(super) fn parts(text: &str) -> Result<Vec<LyricPart>, OutOfMemory> {
    let (mut parts, mut words) = (Vec::new(), String::new());
    // Whether a CR came last, which ends a line unless LF follows it.
    let mut has_return = false;
    for letter in text.chars() {
        if core::mem::take(&mut has_return) && letter != '\n' {
            mem::push(&mut parts, LyricPart::LineEnd)?;
        }
        if !matches!(letter, '\r' | '\n') {
            mem::push_char(&mut words, letter)?;
            continue;
        }
        if !words.is_empty() {
            mem::push(&mut parts, LyricPart::Text(core::mem::take(&mut words)))?;
        }
        if letter == '\n' {
            mem::push(&mut parts, LyricPart::ParagraphEnd)?;
        } else {
            has_return = true;
        }
    }
    if has_return {
        mem::push(&mut parts, LyricPart::LineEnd)?;
    }
    if !words.is_empty() {
        mem::push(&mut parts, LyricPart::Text(words))?;
    }
    Ok(parts)
}

/// Puts all letters of a ruby that come at one tick into the first of their lyrics, so that the clip has them in one message.
pub(super) fn join_rubies(lyrics: &mut [PlacedLyric], tracks: usize) -> Result<(), OutOfMemory> {
    let goes_on = |lyric: &PlacedLyric| lyric.pieces.last().is_some_and(|piece| piece.goes_on && matches!(piece.part, LyricPart::Ruby(_)));
    if !lyrics.iter().any(goes_on) {
        return Ok(());
    }
    // For each track the lyric that gets the next letters of its ruby.
    let mut open: Vec<Option<usize>> = Vec::new();
    mem::reserve_exact(&mut open, tracks)?;
    // Ends: at the number of tracks in memory.
    for _ in 0..tracks {
        mem::push(&mut open, None)?;
    }
    for number in 0..lyrics.len() {
        let Some((before, [lyric, ..])) = lyrics.split_at_mut_checked(number) else { continue };
        let Some(open) = open.get_mut(lyric.spot.track) else { continue };
        let first = open.and_then(|open| before.get_mut(open));
        let place = |lyric: &PlacedLyric| (lyric.tick.at, lyric.port, lyric.channel);
        let first = first.filter(|first| place(first) == place(lyric)).and_then(|first| first.pieces.last_mut());
        let is_open = goes_on(lyric);
        let mut is_joined = false;
        if let Some(LyricPiece { part: LyricPart::Ruby(all), .. }) = first
            && let Some(LyricPiece { part: LyricPart::Ruby(text), from_before: true, goes_on }) = lyric.pieces.first_mut()
        {
            mem::push_str(all, text)?;
            text.clear();
            is_joined = *goes_on;
        }
        if !is_joined {
            *open = is_open.then_some(number);
        }
    }
    Ok(())
}
