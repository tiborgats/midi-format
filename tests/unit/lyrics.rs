//! What an edit does to lyrics whose code set another lyric states.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]
#![allow(clippy::arithmetic_side_effects)]

use alloc::{string::String, vec, vec::Vec};
use core::num::NonZeroU16;

use super::keep_lyrics;
use crate::{
    report::Level,
    smf::{
        Division, Event, Format, Smf, TextKind, Tick, Track, What,
        edit::EditError,
        write::{At, Change, ChangeKind, EventPlace, LeftOut},
    },
    text::{
        Encoding::{ShiftJis, Utf16Be, Windows1252},
        Known,
    },
};

const JP: &[u8] = b"{@JP}";
const LATIN: &[u8] = b"{@LATIN}";
/// "ソ" in Shift-JIS, "été " in Windows-1252, "Вечер" in Windows-1251.
const SO: &[u8] = b"\x83\x5C";
const ETE: &[u8] = b"\xE9t\xE9 ";
const EVENING: &[u8] = b"\xC2\xE5\xF7\xE5\xF0";

fn event(tick: u64, bytes: &[u8]) -> Event {
    Event::new(Tick { at: tick, certain: true }, 0..0, Level::Exact, What::Text(TextKind::Lyric, bytes.to_vec())).unwrap()
}

fn file(tracks: &[&[(u64, &[u8])]]) -> Smf {
    let mut smf = Smf::new(Format::Together, Division::Quarter(NonZeroU16::new(96).unwrap())).unwrap();
    for lyrics in tracks {
        smf.tracks.push(Track { events: lyrics.iter().map(|(tick, bytes)| event(*tick, bytes)).collect(), ..Track::default() });
    }
    smf
}

/// The events of `next` behind those of `one`, 100 ticks later.
fn joined(one: &Smf, next: &Smf) -> Smf {
    let mut both = one.try_clone().unwrap();
    for (track, content) in both.tracks.iter_mut().zip(next.try_clone().unwrap().tracks) {
        for event in content.events {
            track.events.push(Event::new(Tick { at: event.tick().at + 100, certain: true }, 0..0, Level::Exact, event.what).unwrap());
        }
    }
    both
}

/// The events from tick `from` on.
fn cut(smf: &Smf, from: u64) -> Smf {
    let mut rest = smf.try_clone().unwrap();
    for track in &mut rest.tracks {
        track.events.retain(|event| event.tick().at >= from);
    }
    rest
}

fn told(smf: &Smf) -> Vec<(String, Known)> {
    smf.music().unwrap()[0].texts(None).unwrap().into_iter().map(|one| (one.content.text, one.content.known)).collect()
}

fn says(text: &str, known: Known) -> (String, Known) {
    (text.into(), known)
}

fn at(track: usize, event: usize) -> At {
    At::Event(EventPlace { track, event })
}

fn append(one: &Smf, next: &Smf) -> Result<(Smf, Vec<Change>), EditError> {
    keep_lyrics(&[one, next], next, |_| true, |next| Ok((joined(one, next), vec![])))
}

#[test]
fn files_of_two_code_sets_one_behind_the_other() {
    let japanese = Known::Declared(ShiftJis);
    // Nothing states the code set of the second file: by the standard it is Windows-1252.
    let (made, changes) = append(&file(&[&[(0, JP), (1, SO)]]), &file(&[&[(0, ETE)]])).unwrap();
    assert_eq!(told(&made), [says("{@JP}", japanese), says("ソ", japanese), says("été ", Known::Set)]);
    assert_eq!(changes, [Change { at: at(0, 0), kind: ChangeKind::KeptAsCharacters(Windows1252) }]);
    // 6C 6F 76 65 would be two letters in UTF-16.
    let (made, changes) = append(&file(&[&[(0, b"\xFE\xFF\x01\x51")]]), &file(&[&[(0, b"love")]])).unwrap();
    assert_eq!(told(&made), [says("ő", Known::Declared(Utf16Be)), says("love", Known::Set)]);
    assert_eq!(changes.len(), 1);
    // The second states its own before all its lyrics, or has ASCII only: the bytes stay.
    for (one, next) in [
        (file(&[&[(0, JP), (1, SO)]]), file(&[&[(0, LATIN), (1, ETE)]])),
        (file(&[&[(0, ETE)]]), file(&[&[(0, JP), (1, SO)]])),
        (file(&[&[(0, LATIN), (1, ETE)]]), file(&[&[(0, ETE)]])),
        (file(&[&[(0, JP), (1, SO)]]), file(&[&[(0, b"la")]])),
    ] {
        let (made, changes) = append(&one, &next).unwrap();
        assert_eq!((made, changes), (joined(&one, &next), vec![]));
    }
}

#[test]
fn a_passage_without_the_statement_before_it() {
    let smf = file(&[&[(0, JP), (1, SO), (100, SO), (101, b"{@LATIN}\xE9"), (102, LATIN), (103, b"la")]]);
    let passage = |from| keep_lyrics(&[&smf], &smf, |tick| tick >= from, |smf| Ok((cut(smf, from), vec![])));
    let (made, changes) = passage(50).unwrap();
    assert_eq!(told(&made), [says("ソ", Known::Set), says("é", Known::Set), says("la", Known::Set)]);
    // What is not in the passage is not listed.
    let kinds = [
        ChangeKind::KeptAsCharacters(ShiftJis),
        ChangeKind::KeptAsCharacters(Windows1252),
        ChangeKind::LeftOut(LeftOut::OldCodeSet),
        ChangeKind::KeptAsCharacters(Windows1252),
    ];
    assert_eq!(changes, [2, 3, 4, 5].map(|event| Change { at: at(0, event), kind: kinds[event - 2] }));
    // With its statement, or from one on, it keeps its bytes.
    assert_eq!(passage(0).unwrap(), (smf.try_clone().unwrap(), vec![]));
    assert_eq!(passage(101).unwrap(), (cut(&smf, 101), vec![]));
}

#[test]
fn a_statement_that_comes_behind_its_lyrics() {
    let held = |track, event| Change { at: at(track, event), kind: ChangeKind::HeldAtStart };
    let shift = |smf: &Smf, track: usize, by: u64| {
        let mut moved = smf.try_clone().unwrap();
        for event in &mut moved.tracks[track].events {
            let what = core::mem::replace(&mut event.what, What::NewLyric(String::new()));
            *event = Event::new(Tick { at: event.tick().at + by, certain: true }, 0..0, Level::Exact, what).unwrap();
        }
        // As an edit that tells of each of these events.
        let changes: Vec<Change> = (0..moved.tracks[track].events.len()).map(|event| held(track, event)).collect();
        Ok::<_, EditError>((moved, changes))
    };
    let smf = file(&[&[(0, JP), (10, SO)], &[(5, SO)]]);
    let (made, changes) = keep_lyrics(&[&smf], &smf, |_| true, |smf| shift(smf, 0, 20)).unwrap();
    assert_eq!(told(&made), [says("ソ", Known::Set), says("ソ", Known::Set)]);
    let kept = |track, event| Change { at: at(track, event), kind: ChangeKind::KeptAsCharacters(ShiftJis) };
    let gone = Change { at: at(0, 0), kind: ChangeKind::LeftOut(LeftOut::OldCodeSet) };
    assert_eq!(changes, [gone, kept(0, 1), held(0, 1), kept(1, 0)]);
    // One code set, still stated before all lyrics: the bytes stay, though the lyrics change their order.
    let (made, changes) = keep_lyrics(&[&smf], &smf, |_| true, |smf| shift(smf, 1, 20)).unwrap();
    assert_eq!((made, changes), shift(&smf, 1, 20).unwrap());
}

#[test]
fn lyrics_that_nobody_knows() {
    let japanese = file(&[&[(0, JP), (1, SO)]]);
    assert_eq!(append(&japanese, &file(&[&[(0, b"la"), (1, EVENING)]])), Err(EditError::CodeSetUnknown(vec![at(0, 1)])));
    // Behind a code set that no document defines.
    let korean = file(&[&[(0, b"{@KR}"), (1, b"\xB0\xA1"), (60, b"la")]]);
    let passage = keep_lyrics(&[&korean], &korean, |tick| tick >= 50, |smf| Ok((cut(smf, 50), vec![])));
    assert_eq!(passage, Err(EditError::CodeSetUnknown(vec![at(0, 2)])));
    // 80 is no letter of CP932.TXT.
    let broken = file(&[&[(0, JP), (60, b"\x80")]]);
    let passage = keep_lyrics(&[&broken], &broken, |tick| tick >= 50, |smf| Ok((cut(smf, 50), vec![])));
    assert_eq!(passage, Err(EditError::NotInEncoding(vec![at(0, 1)])));
}
