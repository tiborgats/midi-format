//! The catalogue of faults, docs/research/faults.md section 4: one test for each entry of A to D and G, and of F
//! where the reader is concerned. The specification counts where it differs.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]
#![allow(clippy::single_range_in_vec_init)]

mod common;
mod survey;

use common::{
    Told, certain, channel, content, end, events, expect_all_certain, expect_among, expect_faults, expect_habit, expect_none_certain, hex,
    meta, note, note_and_end, noticed, open, places, refusal, smf, sysex, system,
};
use midi_format::{
    habit::{Habit, Habits},
    read::{Content, OtherFormat, Reading, RefusedKind},
    report::{FindingKind as Kind, Level, StretchKind},
    smf::{
        DamageReason, Division, Format, FrameRate, Meta, What,
        write::{ChangeKind, WriteOptions},
    },
};
use survey::files::{self, EOT, NOTE, cat, chunk, file, head, one, raw};

const NONE: Habits = Habits::NONE;

/// `NOTE` and End of Track, as the body of a track.
fn body() -> Vec<u8> {
    cat(&[NOTE, EOT])
}

/// Format 1 with two tracks, each `body()`.
fn two_tracks() -> Vec<u8> {
    file(1, 480, &[&body(), &body()])
}

/// The two tracks of `two_tracks`.
fn both() -> Vec<Vec<Told>> {
    vec![note_and_end(); 2]
}

fn set(bytes: &[u8], at: usize, with: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[at..at + with.len()].copy_from_slice(with);
    out
}

/// Reads with nothing accepted: exactly these findings above `Exact`, this content, all events certain.
#[track_caller]
fn sound_but_for(name: &str, bytes: &[u8], faults: &[(Kind, Level)], tracks: &[Vec<Told>]) -> Reading {
    let reading = open(bytes, NONE);
    expect_faults(name, &reading, faults);
    assert_eq!(content(&reading), tracks, "{name}");
    expect_all_certain(name, &reading);
    reading
}

/// Reads with nothing accepted: only this finding, at `Lost`; the one track holds this, and nothing of it is certain.
#[track_caller]
fn stops(name: &str, bytes: &[u8], kind: Kind, track: &[Told]) {
    let reading = open(bytes, NONE);
    expect_faults(name, &reading, &[(kind, Level::Lost)]);
    assert_eq!(content(&reading), [track.to_vec()], "{name}");
    expect_none_certain(name, &reading);
    assert_eq!(reading.report.account().last().unwrap().kind, StretchKind::Lost, "{name}: the rest of the track is lost");
}

// A. The file around the MIDI data.

#[test]
fn a1_bytes_before_the_header() {
    // The four letters alone are not enough: they can stand in a text.
    for before in [&b"\r\n"[..], b"Song: MThd for beginners. ", &[0xFF; 300]] {
        let bytes = cat(&[before, &two_tracks()]);
        let reading = sound_but_for("A1", &bytes, &[(Kind::BytesBeforeHeader, Level::Repaired)], &both());
        let first = &reading.report.account()[0];
        assert_eq!((first.bytes.clone(), first.kind), (0..before.len() as u32, StretchKind::Skipped));
    }
}

#[test]
fn a2_riff() {
    let reading = sound_but_for("A2", &files::rmid(), &[], &[note_and_end()]);
    expect_among("A2", &reading, Kind::Wrapped, Level::Exact);
    // Without a MIDI file, or of another form, it is refused by name.
    for bytes in [&b"RIFF\x04\0\0\0WAVE"[..], b"RIFF\x04\0\0\0RMID", b"RIFF\x0C\0\0\0RMIDLIST\0\0\0\0", b"RIFF"] {
        assert_eq!(refusal(bytes).kind, RefusedKind::OtherFormat(OtherFormat::Riff), "{}", hex(bytes));
    }
}

#[test]
fn a3_macbinary_and_packed_files() {
    // MacBinary: 128 bytes, the first 0, then the length and the letters of the name.
    let mut before = [0_u8; 128];
    before[1] = 8;
    before[2..10].copy_from_slice(b"Song.mid");
    before[65..73].copy_from_slice(b"MidiTTXT");
    let bytes = cat(&[&before, &two_tracks()]);
    sound_but_for("A3", &bytes, &[(Kind::BytesBeforeHeader, Level::Repaired)], &both());
    // Packed files are refused by name.
    for mark in [&b"PK\x03\x04"[..], b"\x1F\x8B\x08\x00"] {
        let refused = refusal(&cat(&[mark, &[7; 60]]));
        assert!(matches!(refused.kind, RefusedKind::OtherFormat(_)), "{}", hex(mark));
    }
}

#[test]
fn a4_other_formats() {
    let eseq = cat(&[&[0xFE, 0, 0, 0, 0, 0, 0], b"COM-ESEQ", &[0; 100]]);
    let xmid = b"FORM\0\0\0\x0CXMIDTIMB\0\0\0\0".to_vec();
    for (name, bytes) in [("E-SEQ", eseq), ("XMI", xmid)] {
        assert!(matches!(refusal(&bytes).kind, RefusedKind::OtherFormat(_)), "{name}");
    }
    for bytes in [vec![0; 1025], b"<!DOCTYPE html><html><body>404</body></html>".to_vec()] {
        assert!(matches!(refusal(&bytes).kind, RefusedKind::NoHeader | RefusedKind::OtherFormat(_)));
    }
}

#[test]
fn a5_line_ends_changed() {
    // 0A as a key, a velocity, a delta time and a text; one of them already behind a 0D.
    let track = cat(&[
        &[0, 0xFF, 1, 4, b'a', 0x0D, 0x0A, b'b'],
        &[0, 0x90, 0x0A, 100, 0x0A, 0x80, 0x0A, 64],
        &[0x0A, 0x90, 60, 0x0A, 0x20, 0x80, 60, 0],
        EOT,
    ]);
    let original = file(1, 480, &[&track, &track]);
    let changed: Vec<u8> = original.iter().flat_map(|byte| if *byte == 0x0A { vec![0x0D, 0x0A] } else { vec![*byte] }).collect();
    assert_eq!(common::change_line_ends_back(&changed), original);

    let plain = open(&original, NONE);
    assert_eq!(plain.report.worst(), Level::Exact, "0D 0A is also normal music");
    let reading = open(&changed, NONE);
    expect_faults("A5", &reading, &[(Kind::LineEndsChanged, Level::Repaired)]);
    assert_eq!(content(&reading), content(&plain));
    expect_all_certain("A5", &reading);
    let last = reading.report.account().last().unwrap();
    assert_eq!((last.bytes.clone(), last.kind), (original.len() as u32..changed.len() as u32, StretchKind::RemovedLineEnds));

    // 2.4: it reads plainly to its End of Track as it stands too, only with another length, so two readings fit.
    let both_fit = cat(&[&head(0, 1, 480), b"MTrk\0\0\0\x09", &[0, 0xC0, 0x0D, 0x0A, 1, 0x0D, 0x0A], EOT]);
    let reading = open(&both_fit, NONE);
    expect_faults("A5, both", &reading, &[(Kind::LineEndsChanged, Level::Uncertain)]);
    assert!(noticed(&reading) && !smf(&reading).timing_certain);
    assert_eq!(content(&reading), [[channel(0, &[0xC0, 0x0A]), channel(1, &[0xC0, 0x0A]), end(1)]]);
    expect_none_certain("A5, both", &reading);

    // Without the proof (the second length does not fit) it is read as it stands, and the suspicion is told.
    let mut other = changed;
    other.pop();
    let reading = open(&other, NONE);
    let suspected = reading.report.findings().iter().any(|finding| finding.kind == Kind::LineEndsSuspected);
    assert!(suspected && noticed(&reading), "{:?}", reading.report.findings());
}

#[test]
fn a6_blocks_of_zeros_and_ones() {
    let zeros = one(&cat(&[&[0, 0x90, 60, 100], &[0; 12], &[0x60, 0x80, 60, 64]]));
    let reading = open(&zeros, NONE);
    // 2.4, damage, readable: read on, the track being Uncertain.
    expect_faults("zeros", &reading, &[(Kind::Zeros, Level::Uncertain)]);
    let silent = vec![channel(0, &[0x90, 0, 0]); 4];
    assert_eq!(content(&reading), [[vec![note(0)[0].clone()], silent, vec![note(0)[1].clone(), end(96)]].concat()]);
    expect_none_certain("zeros", &reading);

    // Two are enough, one is not.
    let with = |count: usize| one(&cat(&[&[0, 0x90, 60, 100], &vec![0_u8; 3 * count], &[0x60, 0x80, 60, 64]]));
    assert!(noticed(&open(&with(2), NONE)));
    assert_eq!(open(&with(1), NONE).report.worst(), Level::Exact);

    // FF without end is a number that is too large.
    let ones = one(&cat(&[&[0, 0x90, 60, 100], &[0xFF; 12], &[0x60, 0x80, 60, 64]]));
    let ended = vec![channel(0, &[0x90, 60, 100]), channel(0, &[0x80, 60, 64]), end(0)];
    expect_habit("ones", &ones, Habit::DeltaTimeTooLarge, &[ended]);
}

#[test]
fn a7_the_file_ends_too_early() {
    let whole = one(NOTE);
    // 2.4 and F3: at most the End of Track is missing. Which of the two kinds tells it is not stated.
    for missing in 1..=4 {
        let reading = open(&whole[..whole.len() - missing], NONE);
        let faults = common::faults(&reading);
        let fits = |fault: &(Kind, Level)| matches!(fault, (Kind::FileCut | Kind::EndOfTrackIncomplete, Level::Repaired));
        assert!(!faults.is_empty() && faults.iter().all(fits), "{missing} missing: {:?}", reading.report.findings());
        assert_eq!(content(&reading)[0][..2], note(0), "{missing} missing");
        expect_all_certain("A7", &reading);
    }
    // More is missing: every whole event stays certain, the rest is Lost.
    for (missing, whole_events) in [(5, 1), (7, 1), (8, 1), (9, 0), (12, 0)] {
        let reading = open(&whole[..whole.len() - missing], NONE);
        expect_faults("A7", &reading, &[(Kind::FileCut, Level::Lost)]);
        assert_eq!(content(&reading), [note(0)[..whole_events].to_vec()], "{missing} missing");
        expect_all_certain("A7", &reading);
    }
    // Later tracks are missing too; B2: Lost if the file also ends inside a chunk.
    let reading = open(&cat(&[&head(1, 3, 480), &chunk(b"MTrk", &body())[..14]]), NONE);
    expect_among("A7", &reading, Kind::FileCut, Level::Lost);
    expect_among("A7", &reading, Kind::FewerTracks, Level::Lost);
    assert_eq!(content(&reading), [note(0)[..1].to_vec()]);
    expect_all_certain("A7", &reading);
}

#[test]
fn a7_a_cut_that_takes_only_the_end_of_a_track_is_a_cut() {
    // B2: the header counts a third track, and the file ends inside the second, so the third is lost and not miscounted.
    let whole = cat(&[&head(1, 3, 480), &chunk(b"MTrk", &body()), &chunk(b"MTrk", &body())]);
    for missing in 1..=4 {
        let reading = open(&whole[..whole.len() - missing], NONE);
        expect_faults("A7", &reading, &[(Kind::FileCut, Level::Repaired), (Kind::FewerTracks, Level::Lost)]);
        assert_eq!(content(&reading)[1][..2], note(0), "{missing} missing");
    }
    // With all tracks there, only the number can be wrong.
    expect_faults("whole", &open(&whole, NONE), &[(Kind::FewerTracks, Level::Uncertain)]);
}

#[test]
fn a7_a_hole_is_no_cut() {
    // 2.4: a file that ends with FF 2F 00 has its end. Four bytes are missing in the middle.
    let track = [0, 0x90, 60, 100, 0x40, 0x64, 0x60, 60, 0, 0, 62, 0, 0, 64, 0, 0, 0xFF, 0x2F, 0];
    let bytes = cat(&[&head(0, 1, 480), b"MTrk\0\0\0\x17", &track]);
    let reading = open(&bytes, NONE);
    assert!(noticed(&reading));
    expect_none_certain("a hole", &reading);

    // A hole can have joined the last byte of End of Track to what stood before it.
    let track = |rest: &[u8]| cat(&[&head(0, 1, 480), b"MTrk\0\0\0\x20", &[0, 0x90, 60, 100, 0x0A, 0x90, 60], rest]);
    let reading = open(&track(&[0]), NONE);
    expect_faults("a hole or a cut", &reading, &[(Kind::FileCut, Level::Lost)]);
    assert!(noticed(&reading));
    expect_none_certain("a hole or a cut", &reading);
    // Cut behind another velocity it stays certain.
    expect_all_certain("a cut", &open(&track(&[100]), NONE));
}

#[test]
fn a7_cut_behind_an_event_that_ends_like_a_chunk() {
    // 2.4: a cut, if no whole chunk stands *behind* the track. The text holds what looks like one. Four letters and a length
    // of 0 end with 00, as a file does, so a hole cannot be excluded; with a length of 1 and its byte it can.
    let track = |text: &[u8]| cat(&[&head(0, 1, 480), b"MTrk\0\0\0\x1E", &[0, 0xFF, 1, text.len() as u8], text]);
    let bytes = track(b"abcd\0\0\0\0");
    let reading = open(&bytes, NONE);
    expect_faults("a text of 8", &reading, &[(Kind::FileCut, Level::Lost)]);
    assert_eq!(content(&reading), [[meta(0, 1, b"abcd\0\0\0\0")]]);
    assert!(noticed(&reading));
    let reading = open(&track(b"abcd\0\0\0\x01e"), NONE);
    expect_faults("a text of 9", &reading, &[(Kind::FileCut, Level::Lost)]);
    expect_all_certain("a text of 9", &reading);
    // Behind the event that the end cuts a whole chunk stands: then something is missing in the middle.
    let bytes = cat(&[&head(0, 1, 480), b"MTrk\0\0\0\x1E", &[0, 0x90, 60, 100, 0, 0xF0, 100], &chunk(b"XFIH", b"a")]);
    let reading = open(&bytes, NONE);
    expect_among("a chunk behind", &reading, Kind::EventOverEnd, Level::Lost);
    expect_none_certain("a chunk behind", &reading);
}

#[test]
fn a8_an_earlier_file_with_a_broken_header() {
    // 2.4: whole tracks before the header are Lost, and damage.
    let earlier = set(&two_tracks(), 3, b"x");
    let reading = open(&cat(&[&earlier, &file(0, 96, &[&body()])]), NONE);
    expect_faults("A8", &reading, &[(Kind::BytesBeforeHeader, Level::Lost)]);
    assert!(noticed(&reading));
    let first = &reading.report.account()[0];
    assert_eq!((first.bytes.clone(), first.kind), (0..earlier.len() as u32, StretchKind::Lost));
    assert_eq!(content(&reading), [note_and_end()]);
    expect_all_certain("A8", &reading);
}

#[test]
fn a8_a_second_file_behind_a_broken_track() {
    // 2.4: known by MThd with a length of at least 6 that fits the file.
    let mut first = one(NOTE);
    first.remove(24);
    let second = cat(&[b"MThd\0\0\0\x08\0\0\0\x01\0\x60\x01\x02", &chunk(b"MTrk", &body())]);
    let reading = open(&cat(&[&first, &second]), NONE);
    let finding = reading.report.findings().iter().find(|finding| finding.kind == Kind::SecondHeader).unwrap();
    assert_eq!((finding.level, finding.places()[0].bytes.start as usize), (Level::Repaired, first.len()));
    assert_eq!(smf(&reading).tracks.len(), 1);
    assert!(noticed(&reading));
    expect_none_certain("A8", &reading);
}

#[test]
fn a8_two_files_in_one() {
    let bytes = cat(&[&two_tracks(), &file(0, 96, &[&body()])]);
    let reading = sound_but_for("A8", &bytes, &[(Kind::SecondHeader, Level::Repaired)], &both());
    let finding = reading.report.findings().iter().find(|finding| finding.kind == Kind::SecondHeader).unwrap();
    assert_eq!(finding.places()[0].bytes.start as usize, two_tracks().len(), "so that the caller can read it by itself");
    assert_eq!(common::division_bytes(smf(&reading).division), [0x01, 0xE0]);
}

#[test]
fn a9_bytes_behind_the_last_chunk() {
    expect_habit("A9", &cat(&[&two_tracks(), &[0x1A, 2, 0x33]]), Habit::LooseBytes, &both());
    sound_but_for("A9, zeros", &cat(&[&two_tracks(), &[0; 90]]), &[(Kind::Padding, Level::Repaired)], &both());
    // Whole chunks are no fault.
    let reading = sound_but_for("A9, a chunk", &cat(&[&two_tracks(), &chunk(b"OTSc", b"abc")]), &[], &both());
    assert_eq!(smf(&reading).chunks[0].bytes, b"abc");
}

// B. Header and chunks.

#[test]
fn b1_length_of_the_header() {
    // Longer, and a chunk stands where it says: Exact, the surplus kept.
    let longer = cat(&[b"MThd\0\0\0\x09\0\x01\0\x02\x01\xE0\x07\x08\x09", &two_tracks()[14..]]);
    let reading = sound_but_for("longer", &longer, &[], &both());
    assert_eq!(smf(&reading).header_surplus, [7, 8, 9]);
    // 2.4: a length made of other bytes that leads over a track to the next. Six bytes and the MTrk before it are gone.
    let three = file(1, 480, &[&body(), &body(), &body()]);
    let hole = cat(&[&three[..7], &[34], &three[8..14], &[1, 2, 3, 4, 5, 6, 7, 8], &three[34..]]);
    let reading = open(&hole, NONE);
    expect_among("over a track", &reading, Kind::HeaderLengthWrong, Level::Uncertain);
    assert!(noticed(&reading) && smf(&reading).header_surplus.is_empty() && !smf(&reading).timing_certain);
    assert_eq!(content(&reading), both());
    // Whatever the length says, if MTrk stands directly behind the six known bytes.
    for length in [0_u32, 5, 7, 14, u32::MAX] {
        let bytes = set(&two_tracks(), 4, &length.to_be_bytes());
        let reading = sound_but_for("wrong", &bytes, &[(Kind::HeaderLengthWrong, Level::Repaired)], &both());
        assert!(smf(&reading).header_surplus.is_empty());
    }
}

#[test]
fn b1_a_hole_in_the_header() {
    // 2.4: MThd, 6, two bytes and then the track.
    let track = chunk(b"MTrk", &body());
    let bytes = cat(&[b"MThd\0\0\0\x06\0\x60", &track]);
    let reading = open(&bytes, NONE);
    expect_faults("four are missing", &reading, &[(Kind::HeaderLengthWrong, Level::Uncertain), (Kind::FormatUnknown, Level::Uncertain)]);
    assert!(noticed(&reading) && !smf(&reading).timing_certain);
    assert_eq!(content(&reading), [note_and_end()]);
    expect_all_certain("four are missing", &reading);
    // What stands directly before the track is the likeliest division; the format is not there.
    assert_eq!((smf(&reading).format, common::division_bytes(smf(&reading).division)), (Format::Other(0), [0, 0x60]));

    // Every hole behind the four letters.
    let whole = two_tracks();
    for from in 4..14 {
        for to in from + 1..=14 {
            let reading = open(&cat(&[&whole[..from], &whole[to..]]), NONE);
            let name = format!("{from}..{to}");
            let fair = |fault: &(Kind, Level)| {
                matches!(fault, (Kind::HeaderLengthWrong | Kind::FormatUnknown | Kind::DivisionImpossible, Level::Uncertain))
            };
            assert!(common::faults(&reading).iter().all(fair), "{name}: {:?}", reading.report.findings());
            expect_among(&name, &reading, Kind::HeaderLengthWrong, Level::Uncertain);
            assert!(noticed(&reading) && !smf(&reading).timing_certain, "{name}");
            assert_eq!(content(&reading), both(), "{name}");
            expect_all_certain(&name, &reading);
            // None of its values is made of the letters of the track or of the length.
            let division = common::division_bytes(smf(&reading).division);
            assert!(!division.iter().any(|byte| b"MThdrk\x06".contains(byte)), "{name}: {division:02X?}");
        }
    }
    // The length may lead over the first track to the next chunk: a header holds no track.
    let long = cat(&[b"MThd", &(track.len() as u32).to_be_bytes(), &track, &track]);
    let reading = open(&long, NONE);
    expect_among("over the first track", &reading, Kind::HeaderLengthWrong, Level::Uncertain);
    assert_eq!(content(&reading), [note_and_end(), note_and_end()]);
    // What is missing is told where it was: a division that cannot be stands directly before the track, the format before that.
    let reading = open(&cat(&[b"MThd\0\0\0\x06\xE0\0", &track]), NONE);
    let place = |kind| reading.report.findings().iter().find(|finding| finding.kind == kind).unwrap().places()[0].bytes.clone();
    assert_eq!((place(Kind::HeaderLengthWrong), place(Kind::FormatUnknown), place(Kind::DivisionImpossible)), (4..10, 8..8, 8..10));
    let reading = open(&cat(&[b"MThd\0\0\0\x06\x60", &track]), NONE);
    let place = |kind| reading.report.findings().iter().find(|finding| finding.kind == kind).unwrap().places()[0].bytes.clone();
    assert_eq!((place(Kind::HeaderLengthWrong), place(Kind::FormatUnknown), place(Kind::DivisionImpossible)), (4..9, 9..9, 9..9));
    // Shortly behind the header, as before; and without any track it is refused.
    let reading = open(&cat(&[&head(0, 1, 96), &[1, 2, 3], &track]), NONE);
    assert!(noticed(&reading) && !smf(&reading).timing_certain);
    assert_eq!(content(&reading), [note_and_end()]);
    assert_eq!(refusal(b"MThd\0\0\0\x06\0\x60MTrk\0\0\0\x04\0\xF4\x2F\0").kind, RefusedKind::NoTrack);
}

#[test]
fn b1_the_letters_of_the_header_twice() {
    // The four before the header are bytes before it; what follows is read as it would be without them, whole or with a hole.
    let track = chunk(b"MTrk", &body());
    for rest in [&b"\0\0\0\x06\0\x01\0\x01\x01\xE0"[..], b"\0\0\0\x06\x01\xE0", b"\0\0\0\x06"] {
        let once = cat(&[b"MThd", rest, &track]);
        let plain = open(&once, NONE);
        let reading = open(&cat(&[b"MThd", &once]), NONE);
        let mut faults = common::faults(&plain);
        faults.insert(0, (Kind::BytesBeforeHeader, Level::Repaired));
        expect_faults(&hex(rest), &reading, &faults);
        assert_eq!((content(&reading), content(&plain)), (vec![note_and_end()], vec![note_and_end()]), "{}", hex(rest));
        assert_eq!(common::division_bytes(smf(&reading).division), common::division_bytes(smf(&plain).division), "{}", hex(rest));
        assert_eq!(reading.report.account()[0].bytes, 0..4);
    }
    // The header of a second file inside the first one is no track that would end the first.
    let reading = open(&cat(&[b"MThd\0\0\0\x06", &one(NOTE)]), NONE);
    assert!(noticed(&reading) && !smf(&reading).timing_certain);
    assert_eq!(content(&reading), [note_and_end()]);
}

#[test]
fn b1_letters_of_a_track_in_a_sound_header() {
    // 0x4D tracks and 0x5472 ticks in a quarter note, and a chunk `kabc` of 0x8000 bytes: from the last byte of the number of
    // tracks on this reads as `MTrk` with a length and the event 00 80 00 00. The header is confirmed by its length.
    let body = body();
    let tracks: Vec<&[u8]> = vec![&body; 0x4D];
    let file = file(1, 0x5472, &tracks);
    let bytes = cat(&[&file[..14], &chunk(b"kabc", &[0; 0x8000]), &file[14..]]);
    let reading = sound_but_for("letters of a track", &bytes, &[], &vec![note_and_end(); 0x4D]);
    assert_eq!(common::division_bytes(smf(&reading).division), [0x54, 0x72]);
}

#[test]
fn b1_no_other_chunk_is_a_track_behind_a_hole() {
    // 2.4: the number of tracks is not known, so nothing else is tried as one: all behind the track belongs to no chunk.
    let track = chunk(b"MTrk", &body());
    let bytes = cat(&[b"MThd\0\0\0\x06\0\x60", &track, &chunk(b"\xCDTrk", &body()), &[1, 2, 3]]);
    let reading = open(&bytes, NONE);
    assert_eq!(content(&reading), [note_and_end()]);
    let finding = reading.report.findings().iter().find(|finding| finding.kind == Kind::Habit(Habit::LooseBytes)).unwrap();
    assert_eq!(finding.places().iter().map(|place| place.bytes.clone()).collect::<Vec<_>>(), [30..53]);
}

#[test]
fn b2_number_of_tracks() {
    let counted = |count: u16| set(&two_tracks(), 10, &count.to_be_bytes());
    sound_but_for("more than declared", &counted(1), &[(Kind::MoreTracks, Level::Repaired)], &both());
    sound_but_for("none declared", &counted(0), &[(Kind::MoreTracks, Level::Repaired)], &both());
    // 2.4: damage to the file, not to the tracks that are there.
    for count in [3, 0xFFFF] {
        let reading = sound_but_for("fewer than declared", &counted(count), &[(Kind::FewerTracks, Level::Uncertain)], &both());
        assert!(noticed(&reading));
    }
}

#[test]
fn b3_format_and_tracks() {
    let with = |format: u16| set(&two_tracks(), 8, &format.to_be_bytes());
    sound_but_for("format 0", &with(0), &[(Kind::FormatZeroManyTracks, Level::Repaired)], &both());
    assert_eq!(smf(&sound_but_for("format 2", &with(2), &[], &both())).format, Format::Patterns);
    let reading = sound_but_for("format 7", &with(7), &[(Kind::FormatUnknown, Level::Uncertain)], &both());
    assert_eq!(smf(&reading).format, Format::Other(7));
    sound_but_for("format 1 with one track", &file(1, 480, &[&body()]), &[], &[note_and_end()]);
    // No track at all.
    for bytes in [head(1, 0, 480), head(1, 2, 480), cat(&[&head(0, 1, 480), &chunk(b"XFIH", b"abc")])] {
        assert!(matches!(refusal(&bytes).kind, RefusedKind::NoTrack), "{}", hex(&bytes));
    }
}

#[test]
fn b4_length_of_a_track() {
    let bytes = two_tracks();
    let (first, second) = (18, 18 + 4 + body().len() + 4);
    let known = [(Kind::TrackLengthMiscounted, Level::Repaired)];
    // 2.4, end of a track, the table of errors.
    for stated in [0_u32, u32::MAX] {
        sound_but_for("0 or FFFFFFFF", &set(&bytes, first, &stated.to_be_bytes()), &known, &both());
        sound_but_for("0 or FFFFFFFF", &set(&bytes, second, &stated.to_be_bytes()), &known, &both());
    }
    for stated in [8_u32, 13, 15, 20] {
        let equal = set(&set(&bytes, first, &stated.to_be_bytes()), second, &stated.to_be_bytes());
        let reading = expect_habit("the same difference twice", &equal, Habit::TrackLengthWrong, &both());
        expect_among("the same difference twice", &reading, Kind::TrackLengthMiscounted, Level::Exact);
        assert_eq!(places(&reading, Kind::TrackLengthMiscounted), 2);
    }
    // Each of two different mistakes stands for itself.
    let unequal = set(&set(&bytes, first, &[0, 0, 0, 8]), second, &[0, 0, 0, 13]);
    let reading = expect_habit("two differences", &unequal, Habit::TrackLengthWrong, &both());
    assert_eq!(places(&reading, Kind::TrackLengthMiscounted), 0);
    for stated in [1_u32, 8, 11, 13, 40, 0x0C00_0000] {
        for place in [first, second] {
            expect_habit("anything else", &set(&bytes, place, &stated.to_be_bytes()), Habit::TrackLengthWrong, &both());
        }
    }
    // 0 was stated only because a byte came in before the length: damage, and nothing of the track is certain.
    let mut added = one(NOTE);
    added.insert(18, 0);
    let reading = open(&added, NONE);
    assert!(noticed(&reading), "{:?}", reading.report.findings());
    expect_none_certain("a byte before the length", &reading);
}

#[test]
fn b5_unknown_chunks_and_loose_bytes() {
    let track = chunk(b"MTrk", &body());
    let between = |bytes: &[u8]| cat(&[&head(1, 2, 480), &track, bytes, &track]);
    let reading = sound_but_for("a chunk", &between(&chunk(b"abcd", &body())), &[], &both());
    assert_eq!((smf(&reading).chunks[0].bytes.clone(), smf(&reading).chunks[0].after_tracks), (body(), 1));
    expect_habit("loose bytes", &between(&[0xFE, 1, 2]), Habit::LooseBytes, &both());
    sound_but_for("zeros", &between(&[0; 3]), &[(Kind::Padding, Level::Repaired)], &both());

    // 2.4: with a track too few, a chunk of another name is tried as a track, its letters printable or not.
    for name in [b"MTrj", b"\xCDTrk", b"\0\0\0\0"] {
        let bytes = cat(&[&head(1, 2, 480), &track, &chunk(name, &body())]);
        let reading = open(&bytes, NONE);
        expect_faults("another name", &reading, &[(Kind::TrackNameWrong, Level::Uncertain)]);
        assert_eq!(content(&reading), both());
        assert!(events(&reading, 0).all(certain) && !events(&reading, 1).any(certain));
    }
    // It must read plainly to an End of Track at its end.
    let bytes = cat(&[&head(1, 2, 480), &track, &chunk(b"MTrj", NOTE)]);
    let reading = sound_but_for("no track", &bytes, &[(Kind::FewerTracks, Level::Uncertain)], &[note_and_end()]);
    assert_eq!(smf(&reading).chunks[0].name, *b"MTrj");
}

#[test]
fn b6_end_of_track_missing() {
    expect_habit("the last", &file(1, 480, &[&body(), NOTE]), Habit::EndOfTrackMissing, &[note_and_end(), note(0)]);
    expect_habit("the first", &file(1, 480, &[NOTE, &body()]), Habit::EndOfTrackMissing, &[note(0), note_and_end()]);
    expect_habit("all", &file(1, 480, &[NOTE, NOTE]), Habit::EndOfTrackMissing, &[note(0), note(0)]);
    // FF 2F without its length byte: 2.4 excepts it from what cannot be read.
    let short = cat(&[NOTE, &EOT[..3]]);
    let whole = body();
    for tracks in [[&short[..], &whole[..]], [&whole[..], &short[..]]] {
        let reading = open(&file(1, 480, &tracks), NONE);
        expect_faults("FF 2F", &reading, &[(Kind::EndOfTrackIncomplete, Level::Repaired)]);
        assert_eq!(content(&reading), both());
        expect_all_certain("FF 2F", &reading);
    }
}

#[test]
fn b7_something_after_end_of_track() {
    let harmless = [(Kind::PaddingAfterEndOfTrack, Level::Repaired)];
    for (name, more) in [("one zero", &[0][..]), ("seven zeros", &[0; 7]), ("a second End of Track", EOT)] {
        sound_but_for(name, &file(1, 480, &[&cat(&[&body(), more]), &body()]), &harmless, &both());
    }
    // (c): note-offs behind the first End of Track, then a second one.
    let late = raw(&cat(&[&[0, 0x90, 60, 100], EOT, &[0x60, 0x80, 60, 64], EOT]));
    let reading = expect_habit("events", &late, Habit::EventsAfterEndOfTrack, &[vec![note(0)[0].clone(), end(0)]]);
    assert_eq!(common::told(&smf(&reading).tracks[0].after_end), [note(0)[1].clone(), end(96)]);
    // 2.4 asks for a second End of Track at the stated end, which 0 is not: nothing that a caller could accept.
    for accept in [NONE, Habits::NONE.with(Habit::EventsAfterEndOfTrack)] {
        let reading = open(&set(&late, 18, &[0; 4]), accept);
        let wanted = [(Kind::TrackLengthMiscounted, Level::Repaired), (Kind::Habit(Habit::EventsAfterEndOfTrack), Level::Uncertain)];
        expect_faults("no stated end", &reading, &wanted);
        assert!(noticed(&reading));
        expect_none_certain("no stated end", &reading);
    }
    // (c) that cannot be read: damage, the rest is Lost.
    stops("rubbish", &raw(&cat(&[&body(), &[0x33, 0xF4, 0x81, 0x99]])), Kind::BytesAfterEndOfTrack, &note_and_end());
}

#[test]
fn b7_end_of_track_with_contents() {
    // 2.4, damage, readable: it may have swallowed events, and it ends the track all the same.
    let swallowed = [0, 0x90, 64, 64, 0x60, 0x80, 64, 64];
    let reading = open(&raw(&cat(&[NOTE, &[0, 0xFF, 0x2F, 8], &swallowed])), NONE);
    expect_faults("contents", &reading, &[(Kind::EndOfTrackLonger, Level::Uncertain)]);
    assert!(noticed(&reading));
    assert_eq!(content(&reading), [[note(0), vec![meta(96, 0x2F, &swallowed)]].concat()]);
    expect_none_certain("contents", &reading);
}

// C. Events.

#[test]
fn c1_status_left_out() {
    let track = |between: &[u8]| one(&cat(&[&[0, 0x90, 60, 100], between, &[9, 60, 0], between, &[9, 64, 100]]));
    for (habit, bytes, event) in [
        (Habit::StatusLeftOutAfterMeta, files::meta(1, b"la"), meta(0, 1, b"la")),
        (Habit::StatusLeftOutAfterSysEx, vec![0, 0xF0, 3, 0x41, 1, 0xF7], sysex(0, 0xF0, &[0x41, 1, 0xF7])),
        (Habit::StatusLeftOutAfterSysEx, vec![0, 0xF7, 1, 0xFE], sysex(0, 0xF7, &[0xFE])),
    ] {
        let at = |tick| (tick, event.1.clone());
        let wanted = vec![
            channel(0, &[0x90, 60, 100]),
            at(0),
            channel(9, &[0x90, 60, 0]),
            at(9),
            channel(18, &[0x90, 64, 100]),
            end(18),
        ];
        let reading = expect_habit("C1", &track(&bytes), habit, &[wanted]);
        // Told once for the track, with both places.
        assert_eq!(reading.report.findings().iter().filter(|finding| finding.kind == Kind::Habit(habit)).count(), 1);
        assert_eq!(places(&reading, Kind::Habit(habit)), 2);
    }
}

#[test]
fn c2_no_status_at_all() {
    stops("at the start", &one(&[0, 60, 100, 9, 60, 0]), Kind::NoStatus, &[]);
    // Not even a meta event before it gives one.
    stops("behind a name", &one(&cat(&[&files::meta(3, b"a"), &[0, 60, 100]])), Kind::NoStatus, &[meta(0, 3, b"a")]);
}

#[test]
fn c3_data_bytes_above_127() {
    for message in [[0xB0, 11, 255], [0x90, 60, 128], [0x90, 200, 100], [0xE0, 0x80, 0x80]] {
        let bytes = one(&cat(&[&[0], &message, &[5], &message[..1], &[1, 2]]));
        let wanted = vec![channel(0, &message), channel(5, &[message[0], 1, 2]), end(5)];
        let reading = expect_habit("C3", &bytes, Habit::DataByteAbove127, &[wanted]);
        // Building.md: a value above 127 stays Damaged, accepted or not.
        let first = events(&reading, 0).next().unwrap();
        assert_eq!(first.what, What::Damaged(DamageReason::DataByteAbove127, message.to_vec()));
        assert!(events(&reading, 0).skip(1).all(certain));
    }
    let bytes = one(&[0, 0xC3, 255, 0, 0xC3, 5]);
    expect_habit("program 255", &bytes, Habit::DataByteAbove127, &[vec![channel(0, &[0xC3, 255]), channel(0, &[0xC3, 5]), end(0)]]);
    // Under running status the status byte is put back in front.
    let bytes = one(&[0, 0x90, 60, 100, 9, 60, 0x90]);
    expect_habit("running", &bytes, Habit::DataByteAbove127, &[vec![
        channel(0, &[0x90, 60, 100]),
        channel(9, &[0x90, 60, 0x90]),
        end(9),
    ]]);
}

#[test]
fn c4_system_messages() {
    let lengths = [&[0xF1, 5][..], &[0xF2, 1, 2], &[0xF3, 7], &[0xF6], &[0xF8], &[0xF9], &[0xFA], &[0xFB], &[0xFC], &[0xFD], &[0xFE]];
    for message in lengths {
        let bytes = one(&cat(&[&[0, 0x90, 60, 100, 3], message, &[4, 0x90, 60, 0]]));
        let wanted = vec![channel(0, &[0x90, 60, 100]), system(3, message), channel(7, &[0x90, 60, 0]), end(7)];
        let reading = expect_habit(&hex(message), &bytes, Habit::SystemMessageAsEvent, &[wanted]);
        assert_eq!(events(&reading, 0).nth(1).unwrap().what, What::Damaged(DamageReason::SystemMessage, message.to_vec()));
        assert!(events(&reading, 0).all(|event| event.tick().certain));

        // 2.5 F6: F1 to F6 end running status, F8 to FE do not.
        let running = one(&cat(&[&[0, 0x90, 60, 100, 3], message, &[4, 60, 0]]));
        if message[0] < 0xF8 {
            let reading = open(&running, NONE);
            expect_among(&hex(message), &reading, Kind::NoStatus, Level::Lost);
            assert_eq!(content(&reading), [vec![channel(0, &[0x90, 60, 100]), system(3, message)]]);
            expect_none_certain(&hex(message), &reading);
        } else {
            let wanted = vec![channel(0, &[0x90, 60, 100]), system(3, message), channel(7, &[0x90, 60, 0]), end(7)];
            expect_habit(&hex(message), &running, Habit::SystemMessageAsEvent, &[wanted]);
        }
    }
    for status in [0xF4, 0xF5] {
        let bytes = one(&[0, 0x90, 60, 100, 0, status, 0, 0x90, 60, 0]);
        stops("F4, F5", &bytes, Kind::Unreadable, &[channel(0, &[0x90, 60, 100])]);
    }
}

#[test]
fn c5_a_clock_inside_a_message() {
    let bytes = one(&[0, 0x90, 60, 0xF8, 64, 0x60, 0x80, 60, 64]);
    let reading = open(&bytes, NONE);
    // 2.4: read in the same way as C3, with the normal length. So the first event is 90 3C F8, and what follows is out of step.
    expect_among("C5", &reading, Kind::Habit(Habit::DataByteAbove127), Level::Uncertain);
    assert_eq!(content(&reading)[0][0], channel(0, &[0x90, 60, 0xF8]));
    expect_none_certain("C5", &reading);
    // Accepted: the event itself still has no value.
    let reading = open(&bytes, NONE.with(Habit::DataByteAbove127));
    assert!(matches!(events(&reading, 0).next().unwrap().what, What::Damaged(DamageReason::DataByteAbove127, _)));
}

#[test]
fn c6_meta_events_of_wrong_length() {
    let read = |kind: u8, data: &[u8]| {
        let reading = open(&one(&cat(&[&files::meta(kind, data), NOTE])), NONE);
        assert_eq!(content(&reading), [[vec![meta(0, kind, data)], note_and_end()].concat()]);
        assert!(!noticed(&reading), "harmless by 2.4");
        assert!(events(&reading, 0).skip(1).all(|event| event.level() == Level::Exact));
        assert!(events(&reading, 0).all(|event| event.tick().certain));
        reading
    };
    // Shorter: Damaged, Repaired; Uncertain for tempo and time signature (F11). An empty FF 7F too (2.4).
    for (kind, data, level) in [
        (0x59, &[][..], Level::Repaired),
        (0x59, &[1], Level::Repaired),
        (0x00, &[], Level::Repaired),
        (0x20, &[], Level::Repaired),
        (0x21, &[], Level::Repaired),
        (0x54, &[1, 2, 3, 4], Level::Repaired),
        (0x7F, &[], Level::Repaired),
        (0x51, &[7, 0xA1], Level::Uncertain),
        (0x58, &[4, 2, 24], Level::Uncertain),
    ] {
        let reading = read(kind, data);
        expect_faults(&format!("FF {kind:02X}"), &reading, &[(Kind::MetaTooShort, level)]);
        let first = events(&reading, 0).next().unwrap();
        assert_eq!(first.what, What::Damaged(DamageReason::MetaTooShort, cat(&[&[0xFF, kind, data.len() as u8], data])));
        assert_eq!(first.level(), level);
    }
    // Longer: the known part is used, Exact.
    for (kind, data) in [
        (0x59, &[1, 0, 9][..]),
        (0x00, &[0, 1, 2]),
        (0x20, &[3, 3]),
        (0x58, &[4, 2, 24, 8, 1]),
        (0x51, &[7, 0xA1, 0x20, 0]),
    ] {
        let reading = read(kind, data);
        expect_faults(&format!("FF {kind:02X}"), &reading, &[]);
        expect_among(&format!("FF {kind:02X}"), &reading, Kind::MetaLonger, Level::Exact);
        assert!(matches!(events(&reading, 0).next().unwrap().what, What::MetaLonger(..)));
    }
    // Over the end of the track.
    stops("over the end", &one(&[0, 0xFF, 1, 60, b'a']), Kind::EventOverEnd, &[]);
}

/// A file whose one meta event says something impossible, and a note.
#[track_caller]
fn impossible(kind: u8, data: &[u8], fault: (Kind, Level), reason: DamageReason) {
    let name = format!("FF {kind:02X} {}", hex(data));
    let reading = open(&one(&cat(&[&files::meta(kind, data), NOTE])), NONE);
    expect_faults(&name, &reading, &[fault]);
    assert!(!noticed(&reading), "{name}: harmless by 2.4");
    assert_eq!(content(&reading), [[vec![meta(0, kind, data)], note_and_end()].concat()], "{name}");
    let first = events(&reading, 0).next().unwrap();
    assert_eq!(first.what, What::Damaged(reason, cat(&[&[0xFF, kind, data.len() as u8], data])), "{name}");
    assert_eq!((first.level(), first.tick().certain), (fault.1, true), "{name}");
    assert!(events(&reading, 0).skip(1).all(|event| event.level() == Level::Exact && event.tick().certain), "{name}");
}

#[test]
fn c7_impossible_signatures() {
    // 128 flats, 18 flats, 77 sharps, a mode that is neither major nor minor.
    for data in [[0x80, 0], [0xEE, 1], [77, 0], [8, 0], [0xF8, 0], [0, 2]] {
        impossible(0x59, &data, (Kind::KeySignatureImpossible, Level::Repaired), DamageReason::KeySignature);
    }
    // A power above 16 is impossible.
    for data in [[0, 2, 24, 8], [4, 255, 24, 8], [4, 17, 24, 8]] {
        impossible(0x58, &data, (Kind::TimeSignatureImpossible, Level::Uncertain), DamageReason::TimeSignature);
    }
    // The borders are allowed.
    assert_eq!(open(&one(&files::meta(0x58, &[4, 16, 24, 8])), NONE).report.worst(), Level::Exact);
    for data in [[7, 1], [0xF9, 0]] {
        assert_eq!(open(&one(&files::meta(0x59, &data)), NONE).report.worst(), Level::Exact);
    }
}

#[test]
fn c8_impossible_smpte_offset() {
    // Bit 7 is not defined; 24 hours, 60 minutes, 60 seconds, 30 frames, 100 hundredths do not exist.
    for data in [[0x81, 0, 0, 0, 0], [0x78, 0, 0, 0, 0], [1, 60, 0, 0, 0], [1, 0, 60, 0, 0], [0x61, 0, 0, 30, 0], [1, 0, 0, 0, 100]] {
        impossible(0x54, &data, (Kind::SmpteOffsetImpossible, Level::Repaired), DamageReason::SmpteOffset);
    }
}

#[test]
fn c9_system_exclusive() {
    let start = [0, 0xF0, 3, 0x43, 0x12, 0];
    // (a) without an end: Repaired, given as open.
    let opened = [vec![sysex(0, 0xF0, &[0x43, 0x12, 0])], note_and_end()].concat();
    sound_but_for("(a)", &one(&cat(&[&start, NOTE])), &[(Kind::SysExOpen, Level::Repaired)], &[opened]);
    // (b) in parts, a meta event between them (F23): Exact.
    let parts = one(&cat(&[&start, &files::meta(1, b"x"), &[5, 0xF7, 2, 1, 0xF7]]));
    let wanted = vec![sysex(0, 0xF0, &[0x43, 0x12, 0]), meta(0, 1, b"x"), sysex(5, 0xF7, &[1, 0xF7]), end(5)];
    sound_but_for("(b)", &parts, &[], &[wanted]);
    // (c) without the length, and (d): the first byte of the message is taken for it, and runs over the end.
    // (c) a byte above 127 inside a message, in its first part and in a further one.
    let inside = one(&[0, 0xF0, 4, 0x43, 0x90, 0x12, 0xF7]);
    expect_habit("(c)", &inside, Habit::StatusInSysEx, &[vec![sysex(0, 0xF0, &[0x43, 0x90, 0x12, 0xF7]), end(0)]]);
    let further = one(&cat(&[&start, &[0, 0xF7, 4, 0x43, 0x90, 0x3C, 0xF7]]));
    let wanted = vec![sysex(0, 0xF0, &[0x43, 0x12, 0]), sysex(0, 0xF7, &[0x43, 0x90, 0x3C, 0xF7]), end(0)];
    expect_habit("(c)", &further, Habit::StatusInSysEx, &[wanted]);
    // By itself an F7 event may hold any bytes.
    let escape = one(&[0, 0xF7, 3, 0x90, 60, 100]);
    sound_but_for("an escape", &escape, &[], &[vec![sysex(0, 0xF7, &[0x90, 60, 100]), end(0)]]);
    stops("(c)", &one(&[0, 0xF0, 0x7E, 0x7F, 9, 1, 0xF7, 0, 0x90, 60, 100]), Kind::EventOverEnd, &[]);
    stops("(d)", &one(&[0, 0xF0, 99, 1, 0xF7]), Kind::EventOverEnd, &[]);
}

#[test]
fn c10_two_ports() {
    let track = |port: u8| cat(&[&files::meta(0x21, &[port]), NOTE, EOT]);
    let wanted = |port: u8| [vec![meta(0, 0x21, &[port])], note_and_end()].concat();
    let reading = sound_but_for("C10", &file(1, 480, &[&track(0), &track(255)]), &[], &[wanted(0), wanted(255)]);
    assert_eq!(events(&reading, 1).next().unwrap().what, What::Meta(Meta::Port(255)));
}

// D. Time.

#[test]
fn d1_long_delta_times() {
    let after = |delta: &[u8]| one(&cat(&[&[0, 0x90, 60, 100], delta, &[0x80, 60, 0, 7, 0x90, 60, 1]]));
    let wanted = |tick| vec![channel(0, &[0x90, 60, 100]), channel(tick, &[0x80, 60, 0]), channel(tick + 7, &[0x90, 60, 1]), end(tick + 7)];
    // F12: Exact up to four bytes, else Repaired, however many.
    sound_but_for("padded", &after(&[0x80, 0x80, 0x80, 5]), &[], &[wanted(5)]);
    sound_but_for("padded", &after(&[0x80, 0x80, 0x80, 0x80, 5]), &[(Kind::NumberPadded, Level::Repaired)], &[wanted(5)]);
    let long = cat(&[&[0x80; 40], &[0x81, 5]]);
    sound_but_for("padded", &after(&long), &[(Kind::NumberPadded, Level::Repaired)], &[wanted(133)]);
    // Too large, among them the number of the recording made in Ardour, 2^57 + 142,703.
    for delta in [&[0x81, 0x80, 0x80, 0x80, 0][..], &[0x82, 0x80, 0x80, 0x80, 0x80, 0x80, 0x88, 0xDA, 0x6F]] {
        let reading = expect_habit("too large", &after(delta), Habit::DeltaTimeTooLarge, &[wanted(0)]);
        // Building.md: accepted, the ticks behind it stay uncertain.
        let known = events(&reading, 0).map(|event| (event.level() <= Level::Repaired, event.tick().certain)).collect::<Vec<_>>();
        assert_eq!(known, [(true, true), (true, false), (true, false), (true, false)]);
    }
}

#[test]
fn d2_giant_delta_times() {
    const MOST: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x7F];
    let track = cat(&[&cat(&[&MOST, &[0xC0, 1]]).repeat(40), EOT]);
    let reading = open(&raw(&track), NONE);
    assert_eq!(reading.report.worst(), Level::Exact, "{:?}", reading.report.findings());
    let ticks = events(&reading, 0).map(|event| event.tick().at).collect::<Vec<_>>();
    assert_eq!(ticks[..40], (1..=40).map(|count| count * 0x0FFF_FFFF).collect::<Vec<u64>>());
    expect_all_certain("D2", &reading);
}

#[test]
fn d3_division_zero() {
    let reading = sound_but_for("D3", &file(0, 0, &[&body()]), &[(Kind::DivisionImpossible, Level::Uncertain)], &[note_and_end()]);
    assert_eq!(smf(&reading).division, Division::Unknown([0, 0]));
}

#[test]
fn d4_frame_divisions() {
    for (first, rate) in [(0xE8, FrameRate::F24), (0xE7, FrameRate::F25), (0xE3, FrameRate::F30Drop), (0xE2, FrameRate::F30)] {
        for ticks in [1, 80, 255_u8] {
            let bytes = set(&one(NOTE), 12, &[first, ticks]);
            let reading = sound_but_for("D4", &bytes, &[], &[note_and_end()]);
            assert_eq!(smf(&reading).division, Division::Frames(rate, ticks.try_into().unwrap()));
        }
    }
    // No other rate, 80 among them, on which midly fell; no frame without ticks.
    for division in [[0x80, 40], [0xFF, 40], [0xE4, 40], [0xE9, 40], [0xE8, 0]] {
        let bytes = set(&one(NOTE), 12, &division);
        let reading = sound_but_for("D4", &bytes, &[(Kind::DivisionImpossible, Level::Uncertain)], &[note_and_end()]);
        assert_eq!(smf(&reading).division, Division::Unknown(division));
    }
}

#[test]
fn d5_tempo_zero() {
    impossible(0x51, &[0, 0, 0], (Kind::TempoZero, Level::Uncertain), DamageReason::TempoZero);
    impossible(0x51, &[], (Kind::MetaTooShort, Level::Uncertain), DamageReason::MetaTooShort);
    // The smallest and the slowest that exist.
    for data in [[0, 0, 1], [0xFF, 0xFF, 0xFF]] {
        assert_eq!(open(&one(&files::meta(0x51, &data)), NONE).report.worst(), Level::Exact);
    }
}

#[test]
fn d6_no_tempo() {
    // No fault, and nothing is put into the content. Whether the reader or the view gives the note is not stated.
    let reading = sound_but_for("D6", &one(NOTE), &[], &[note_and_end()]);
    assert_eq!(reading.report.worst(), Level::Exact);
}

#[test]
fn d7_tempo_in_other_tracks() {
    let with = |tempo: &[u8]| cat(&[&files::meta(0x51, tempo), &body()]);
    let track = |tempo: &[u8]| [vec![meta(0, 0x51, tempo)], note_and_end()].concat();
    let (slow, fast) = ([0x0F, 0x42, 0x40], [7, 0xA1, 0x20]);
    let outside = (Kind::TempoOutsideFirstTrack, Level::Repaired);
    sound_but_for("alone", &file(1, 480, &[&body(), &with(&slow)]), &[outside], &[note_and_end(), track(&slow)]);
    sound_but_for("twice the same", &file(1, 480, &[&with(&slow), &with(&slow)]), &[outside], &[track(&slow), track(&slow)]);
    // Two different ones at one tick: Uncertain, but no damage.
    let reading = open(&file(1, 480, &[&with(&fast), &with(&slow)]), NONE);
    expect_among("two different", &reading, Kind::TempoTwice, Level::Uncertain);
    assert_eq!(content(&reading), [track(&fast), track(&slow)]);
    assert!(!noticed(&reading) && common::all_events(&reading).all(|event| event.tick().certain));
    // In format 2 each track has its own.
    sound_but_for("format 2", &file(2, 480, &[&with(&fast), &with(&slow)]), &[], &[track(&fast), track(&slow)]);
}

#[test]
fn d8_notes_in_the_first_track() {
    let reading = sound_but_for("D8", &two_tracks(), &[], &both());
    expect_among("D8", &reading, Kind::NotesInFirstTrack, Level::Exact);
}

// F. Texts and makers' extensions, as far as the reader is concerned.

#[test]
fn f1_texts_are_bytes() {
    // Building.md: the report is about bytes; encodings are told by the texts. Latin-1, Shift-JIS, a zero at the end, a byte
    // order mark, lyrics in UTF-8, and bytes that are nothing at all.
    let texts = [&b"caf\xE9"[..], b"\x83\x73\x83\x41", b"name\0", b"\xFF\xFEa\0", "nő".as_bytes(), &[0x80, 0xFF, 0, 0xF7]];
    for kind in 1..=15 {
        for text in texts {
            let bytes = one(&files::meta(kind, text));
            let reading = sound_but_for("F1", &bytes, &[], &[vec![meta(0, kind, text), end(0)]]);
            assert_eq!(reading.report.worst(), Level::Exact);
        }
    }
}

#[test]
fn f2_karaoke() {
    let texts = [&b"@KMIDI KARAOKE FILE"[..], b"@TTitle", b"\\Hel", b"lo", b"/world"];
    let track = texts.iter().flat_map(|text| files::meta(1, text)).collect::<Vec<u8>>();
    let wanted = texts.iter().map(|text| meta(0, 1, text)).chain([end(0)]).collect::<Vec<_>>();
    sound_but_for("F2", &one(&track), &[], &[wanted]);
}

#[test]
fn f3_chunks_of_makers() {
    let bytes = cat(&[&one(NOTE), &chunk(b"XFIH", b"info"), &chunk(b"XFKM", b"words"), &chunk(b"CASM", &[0; 30])]);
    let reading = sound_but_for("F3", &bytes, &[], &[note_and_end()]);
    let chunks = smf(&reading).chunks.iter().map(|chunk| (chunk.name, chunk.bytes.len())).collect::<Vec<_>>();
    assert_eq!(chunks, [(*b"XFIH", 4), (*b"XFKM", 5), (*b"CASM", 30)]);
}

#[test]
fn f4_system_exclusive_of_makers() {
    let gs = [0x41, 0x10, 0x42, 0x12, 0x40, 0, 0x7F, 0, 0x41, 0xF7];
    let xg = [0x43, 0x10, 0x4C, 0, 0, 0x7E, 0, 0xF7];
    let bytes = one(&cat(&[&[0, 0xF0, 10], &gs, &[0, 0xF0, 8], &xg, NOTE]));
    let wanted = [vec![sysex(0, 0xF0, &gs), sysex(0, 0xF0, &xg)], note_and_end()].concat();
    sound_but_for("F4", &bytes, &[], &[wanted]);
}

#[test]
fn f5_masses_of_texts() {
    // About 21,890 copyright events, here behind the first note and so out of place: one entry, and building.md: all places.
    const COUNT: usize = 21_890;
    let bytes = one(&cat(&[NOTE, &files::meta(2, b"(C)").repeat(COUNT)]));
    let reading = open(&bytes, NONE);
    expect_faults("F5", &reading, &[(Kind::MetaMisplaced, Level::Repaired)]);
    let entries = reading.report.findings().iter().filter(|finding| finding.kind == Kind::MetaMisplaced).count();
    assert_eq!((entries, places(&reading, Kind::MetaMisplaced)), (1, COUNT));
    assert_eq!(smf(&reading).tracks[0].events.len(), COUNT + 3);
    expect_all_certain("F5", &reading);
}

// G. Size and attacks.

#[test]
fn g1_lengths_that_lie() {
    const MOST: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x7F];
    let first = channel(0, &[0x90, 60, 100]);
    for start in [&[0, 0xFF, 1][..], &[0, 0xFF, 0x7F], &[0, 0xF0], &[0, 0xF7]] {
        let bytes = one(&cat(&[&[0, 0x90, 60, 100], start, &MOST, b"abc"]));
        stops("an event", &bytes, Kind::EventOverEnd, std::slice::from_ref(&first));
    }
    // A length without end.
    stops("a number", &one(&cat(&[&[0, 0x90, 60, 100, 0, 0xF0], &[0xFF; 30]])), Kind::EventOverEnd, &[first]);
    // Every chunk and the header at once: nothing may be reserved from what is stated.
    let bytes = set(&set(&two_tracks(), 4, &[0xFF; 4]), 10, &[0xFF; 2]);
    let bytes = set(&set(&bytes, 18, &[0xFF; 4]), 38, &[0xFF; 4]);
    let reading = open(&bytes, NONE);
    assert_eq!(content(&reading), both());
    // An unknown chunk that says it is larger than the file.
    let bytes = cat(&[&two_tracks(), b"XFIH", &[0xFF; 4], b"abc"]);
    let reading = open(&bytes, NONE);
    assert!(noticed(&reading));
    assert_eq!(content(&reading), both());
    expect_all_certain("a chunk", &reading);
}

#[test]
fn g2_the_largest_values() {
    let mut track = Vec::new();
    let mut wanted = Vec::new();
    for status in 0x80..=0xEF_u8 {
        let message = if (0xC0..0xE0).contains(&status) { vec![status, 127] } else { vec![status, 127, 127] };
        track.push(0);
        track.extend(&message);
        wanted.push(channel(0, &message));
    }
    wanted.push(end(0));
    sound_but_for("G2", &one(&track), &[], &[wanted]);
}

#[test]
fn g3_very_many_notes() {
    const COUNT: usize = 100_000;
    let track = cat(&[&[0, 0x90, 60, 100], &[1_u8, 61, 1].repeat(COUNT)]);
    let reading = open(&one(&track), NONE);
    assert_eq!(reading.report.worst(), Level::Exact);
    assert_eq!(smf(&reading).tracks[0].events.len(), COUNT + 2);
    assert_eq!(events(&reading, 0).last().unwrap().tick().at, COUNT as u64);
}

#[test]
fn g4_nesting() {
    // Chunks do not nest: a file inside an unknown chunk is its content, and no track.
    let inner = two_tracks();
    let bytes = cat(&[&head(1, 1, 480), &chunk(b"RIFF", &inner), &chunk(b"MTrk", &body())]);
    let reading = sound_but_for("G4", &bytes, &[], &[note_and_end()]);
    assert_eq!(smf(&reading).chunks[0].bytes, inner);
    // A RIFF inside the block for the MIDI file is not opened: it is what stands before the header.
    let size = |len: usize| (len as u32).to_le_bytes();
    let wrapped = cat(&[b"RIFF", &size(files::rmid().len() + 12), b"RMIDdata", &size(files::rmid().len()), &files::rmid()]);
    let reading = sound_but_for("G4", &wrapped, &[(Kind::BytesBeforeHeader, Level::Repaired)], &[note_and_end()]);
    assert_eq!(reading.report.findings().iter().find(|finding| finding.kind == Kind::BytesBeforeHeader).unwrap().places()[0].bytes, 20..40);
}

#[test]
fn one_entry_for_each_kind_in_a_track() {
    // 2.2. Two tempos in each of 131 tracks, each different from that of the track before.
    let tempo = |value: u32| cat(&[&[0xFF, 0x51, 3], &value.to_be_bytes()[1..]]);
    let track = |index: u32| cat(&[&[0], &tempo(500_000 + index), &[10], &tempo(400_000 + index), EOT]);
    let tracks: Vec<Vec<u8>> = (0..131).map(track).collect();
    let reading = open(&file(1, 480, &tracks.iter().map(Vec::as_slice).collect::<Vec<_>>()), NONE);
    for kind in [Kind::TempoTwice, Kind::TempoOutsideFirstTrack] {
        let entries: Vec<_> = reading.report.findings().iter().filter(|finding| finding.kind == kind).collect();
        let tracks: Vec<u32> = entries.iter().map(|finding| finding.track.unwrap().track).collect();
        assert_eq!(tracks, (1..131).collect::<Vec<_>>(), "{kind:?}");
        assert!(entries.iter().all(|finding| finding.places().len() == 2), "{kind:?}");
    }
}

#[test]
fn the_level_of_a_track() {
    // 2.1. The first track is Lost from its second event on, though that is no event of it; the other is not touched.
    let bytes = file(1, 480, &[&cat(&[&NOTE[..4], &[0, 0xF4], EOT]), &body()]);
    let Content::Standard(mut smf) = open(&bytes, NONE).content else { panic!() };
    assert_eq!((smf.tracks[0].level(), smf.tracks[1].level()), (Level::Lost, Level::Exact));
    let _ = smf.settle();
    assert_eq!(smf.tracks[0].level(), Level::Repaired);
}

#[test]
fn two_tempos_or_meters_at_one_tick_count_for_the_track() {
    // 2.1. The later of the two is Uncertain, and so is its track; that of the first one is not touched.
    let tempo = [files::meta(0x51, &[0x0F, 0x42, 0x40]), files::meta(0x51, &[7, 0xA1, 0x20])];
    let meter = [files::meta(0x58, &[4, 2, 24, 8]), files::meta(0x58, &[3, 2, 24, 8])];
    for (name, [first, second]) in [("tempo", tempo), ("meter", meter)] {
        let within = file(1, 480, &[&cat(&[&first, &second, EOT]), &body()]);
        let across = file(1, 480, &[&cat(&[&first, EOT]), &cat(&[&second, &body()])]);
        for (bytes, at) in [(within, 0), (across, 1)] {
            let reading = open(&bytes, NONE);
            expect_among(name, &reading, Kind::TempoTwice, Level::Uncertain);
            let Content::Standard(mut smf) = reading.content else { panic!() };
            let levels = |track: usize| (smf.tracks[track].found, smf.tracks[track].level());
            assert_eq!(levels(at), (Level::Uncertain, Level::Uncertain), "{name} in track {at}");
            assert_eq!(levels(1 - at), (Level::Exact, Level::Exact), "{name}: the other track than {at}");
            let _ = smf.settle();
            let track = &smf.tracks[at];
            assert_eq!((track.found, track.level()), (Level::Repaired, Level::Repaired), "{name} in track {at}, settled");
        }
    }
}

#[test]
fn a_copyright_belongs_into_the_first_track_in_each_format() {
    let with = cat(&[&files::meta(2, b"(C)"), &body()]);
    for (format, tracks, faults) in [
        (1, [&with, &body()], &[][..]),
        (1, [&body(), &with], &[(Kind::MetaMisplaced, Level::Repaired)]),
        (2, [&with, &body()], &[]),
        (2, [&body(), &with], &[(Kind::MetaMisplaced, Level::Repaired)]),
    ] {
        let reading = open(&file(format, 480, &tracks.map(Vec::as_slice)), NONE);
        expect_faults(&format!("format {format}"), &reading, faults);
        // The writer agrees: it moves what the reader calls misplaced, and nothing else.
        let changes = smf(&reading).write(&WriteOptions::new()).unwrap().changes;
        let moved = changes.iter().filter(|change| matches!(change.kind, ChangeKind::Moved { track: 0, tick: 0 })).count();
        assert_eq!(moved, faults.len(), "format {format}: {changes:?}");
    }
}

#[test]
fn steps_are_enough_for_every_file() {
    // 942 bytes: each of 66 tracks begins with a text that runs to the end of the file.
    let mut bytes = head(1, 66, 480);
    for left in (0..66).rev() {
        let length = 14 * left + 4;
        bytes.extend(cat(&[b"MTrk\0\0\0\x07", &[0, 0xFF, 1, 0x80, 0x80 | (length >> 7) as u8, length as u8 & 0x7F]]));
    }
    bytes.extend(EOT);
    assert_eq!(bytes.len(), 942);
    let reading = open(&bytes, NONE);
    assert_eq!(smf(&reading).tracks.len(), 66);
    assert!(noticed(&reading));
    expect_none_certain("looks ahead", &reading);
}

/// A copy has everything: all places of a finding, the account, and either kind of content.
#[test]
fn copies() {
    let twice = cat(&[&files::meta(1, b"la"), &[0, 0x3C, 0x40], &files::meta(1, b"la"), &[0, 0x3C, 0x40]]);
    let faulty = file(1, 480, &[&cat(&[NOTE, &twice]), &body()]);
    let clip = b"SMF2CLIP\x00\x40\x00\x00\x00\x30\x01\xE0\x00\x40\x00\x00\xF0\x20\x00\x00\0\0\0\0\0\0\0\0\0\0\0\0";
    for bytes in [&faulty[..], clip] {
        let reading = open(bytes, NONE);
        assert!(reading.report.faults().count() > 0);
        assert_eq!(reading.try_clone().unwrap(), reading);
        for finding in reading.report.findings() {
            assert_eq!(finding.try_clone().unwrap(), *finding);
        }
    }
    assert!(open(&faulty, NONE).report.findings().iter().any(|finding| finding.places().len() > 1));
}
